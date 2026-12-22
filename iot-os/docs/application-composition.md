# 面向应用需求的可组装 IoT 操作系统架构

**目标设计，尚未实现。** [P13 现状](architecture.md) · [M0–M7 实施与验收](M0-M7.md) · [开发追踪](../README.md)

开发者交付一个可以单独阅读的应用工程，声明业务需要的操作系统接口，并按部署需求选择实现。构建工具从构件库解析依赖、检查组合、生成静态配方，再把应用、内核和原版 OSTD 链接成一个镜像。开发者应能从配置追到具体代码，也能从镜像中的一个构件反查它为何被引入。

主场景为具有 MMU 的 IoT 网关和边缘设备。借鉴 Tinkertoy 的多粒度构件组合，以及 LibOS 按应用选择系统抽象的思路。当前设计单位是**一份部署配方生成一个定制内核**。多个任务共享这个内核，不承诺每个应用拥有独立内核、独立地址空间或自己的全局分配器。P14–P20 暂缓。

## 1. 先从一个已有应用读懂 P13

以 RV64 温度告警为例，按下表顺序阅读，无需先理解全部内核模块。

| 想知道什么 | 直接打开 | 核对点 |
| --- | --- | --- |
| 业务入口 | [温度应用入口](../applications/temperature/app/src/lib.rs) | Plugin 实现 EventApplication，init 初始化，handle 处理采样并发布结果 |
| 部署选择 | [原始 system.toml](../results/p13/developer/riscv64/temperature/system.toml) | my_app、事件、3 tick、传感器许可、Slab。注册包不代表一定被选中 |
| 组装算法 | [providers.py](../tools/providers.py) 与 [assembly.py](../tools/assembly.py) | connect 选提供者，bind 生成任务和类型，rust 输出配方 |
| 实际绑定 | [生成的 recipe.rs](../results/p13/developer/riscv64/temperature/recipe.rs) | Image::start 将 ext_app::Plugin 和输入交给事件执行器，Selector 使用 Highest |
| 运行路径 | [内核入口](../src/lib.rs) → [SystemRecipe](../runtime/image/system.rs) → [runtime](../runtime/adapters/runtime.rs) | OSTD 启动后 main 安装调度器，根任务 run 调用配方 start，worker 执行 events，最终调用应用 handle |
| 实际证据 | [客户端指纹](../results/p13/developer/riscv64/temperature/clients.json)和[串口](../results/p13/developer/riscv64/temperature/run.uart) | 外部只选中 ext-app，模拟输入 29、30、200、28 得到 29、1030、3200、2028 |

再看[多构件配置](../results/p13/developer/riscv64/extensions/system.toml)和[对应配方](../results/p13/developer/riscv64/extensions/recipe.rs)。selector、task、routine、map、pool 分别绑定外部类型。[选择器](../developer/p13/selector.rs)使三任务运行顺序从 321 变为 231。它没有自己的就绪队列，因此目前只能算策略替换。

P13 还有另一条路径。[内置 Monitor 配置](../examples/monitor.toml)通过 [workloads::launch](../runtime/adapters/workloads/mod.rs) 选择设备负载。[工业网关程序](../applications/industrial-gateway/app/src/lib.rs)则由 [UDP 适配器](../runtime/adapters/net/datagram.rs)调用 process。迁移时保留旧入口进行对照，新负载通过接口接入，组装器不再增加按应用名称匹配的分支。

## 2. 架构分工

```text
构建时
  应用工程                 构件目录              平台清单与部署策略
  入口、需求、配置          提供、依赖、约束       可用设备、权限上限、预算
       └─────────────────────┼─────────────────────┘
                         iot-build
               解析 → 校验 → 绑定 → 构建 → 核验
                          │
              生成静态配方、依赖图、预算和证据

运行时（单核、同一内核地址空间）
  应用入口 ──借用──→ 按需生成的应用上下文
                          │
                 受授权的服务与执行器
                          │
  可替换模块 ←─ 快照与事件 ── 框架核心 ──→ OSTD 适配层 ──→ 原版 OSTD
             ── 计划与结果 ─→    │
                         验证、提交、回收
```

API 是编译时契约，构建工具在宿主机运行。上述运行路径不要求每次请求查动态注册表。静态绑定仍可能包含借用式 trait 对象调用，具体开销以生成代码和实验为准。

| 目标目录 | 从 P13 迁入或复用 | 对外承诺 |
| --- | --- | --- |
| applications/ | developer/p13 的业务及 crates/apps，逐步抽离 src/workloads 的业务 | 每个应用含源码、清单、配置、输入和预期，可复制到仓库外 |
| api/ | crates/api 与经审查的 contract 接口 | 分 app、module、platform 契约。普通应用及构件只看到获准的公共子集 |
| components/ | crates/components、src/policies、部分 heap、registry 和 workloads 的算法 | 按功能浏览。每个实现具备描述、源码、测试和接入示例，独立 crate 仅在需要隔离依赖或独立裁剪时拆分 |
| framework/ | system、recipe、assembly、dispatch、lifecycle、runtime 的共用机制 | 身份、票据、生命周期、权限校验、资源提交和恢复。不得按算法名分支 |
| platform/ostd/ | src/lib.rs 启动、scheduler 的 OSTD 接口、heap 注册和 drivers 硬件部分 | 持有硬件权限，封装任务、时钟、页、堆和设备操作。可先作为内核 crate 私有模块 |
| tools/ | 保留 iot-build、配置解析、项目生成与审计 | 从同一份规范化配方派生 CLI 输出、Rust 绑定与证明材料 |
| tests/、results/ | 原 P13 回归、探针和实验数据 | 新增独立预期、负例、资源及消融对照。产品配置不默认运行实验探针 |

目录是目标布局，迁移单位是一个已通过测试的功能。先固定依赖方向和公开接口，逐步移动文件并修复路径、锁、审计和教程。避免一次搬动所有代码使旧实验失去可比性。

### 三种替换粒度

| 粒度 | 调度示例 | 选择权和验证标准 |
| --- | --- | --- |
| 参数 | 时间片 1 或 3 tick | 同一实现改变受检参数 |
| 策略 | Highest 换为最近秩选择器 | 更换一个算法，队列与状态仍归原模块 |
| 完整功能模块 | FIFO 队列调度器换为自带最小堆和截止期状态的 EDF | 提供者实现内部数据结构、事件处理和决策全流程。任务句柄、身份和合法状态提交留在核心 |

全局堆和 IRQ 快路径需额外审核。审核范围包括依赖、再入、分配、锁顺序和执行上界，不能只靠一项配置赋权。完整的内核模块仍可能属于可信计算基。具体条件见[实施方案](M0-M7.md)。

## 3. 开发者从哪里开始

目标工程如下。业务入口显式命名，应用不再需要从实验脚本中找出需要复制的文件。Rust 库入口由生成的启动适配器调用；裸机 main 仍由框架持有。

```text
applications/temperature/
├── Cargo.toml              应用包，依赖获准的应用 API
├── Cargo.lock
├── src/lib.rs              Temperature::init 和 Temperature::handle
├── app.toml                声明入口、执行模型和必需接口
├── system.toml             选择目标、实现、允许权限与预算
├── fixtures/samples.json   模拟输入，独立于业务实现
├── tests/expected.json     预期业务结果
└── README.md               从新建到复测的命令
```

以下是拟议格式。沿用 v2 兼容入口，增加显式 application.manifest 字段，与旧 application.package 互斥。app.toml 是随代码发布的需求契约，system.toml 是开发者唯一编辑的系统组装配置。部署者可另外限制授权上限。三个示例中的接口名和版本仅用于说明。

**应用声明 app.toml**

```toml
[app]
package = "temperature"
entry = "Temperature"
model = "event"
requires = ["sensor.read@1", "timer.periodic@1", "output.publish@1"]
```

**系统配置 system.toml**

```toml
[system]
version = 2
name = "temperature-demo"
platform = "riscv64"

[application]
manifest = "app.toml"

[bindings]
"sensor.read@1" = "simulated-sensor"
"timer.periodic@1" = "tick-timer"
"output.publish@1" = "serial-sink"

[modules]
scheduler = "fifo"
executor = "event-loop"
global_heap = "slab"

[parameters]
period_ticks = 3

[permissions]
allow = ["sensor.read", "output.publish", "timer.periodic"]

[resources]
memory_budget = "8MiB"
```

**构件描述示意 component.toml**

```toml
[component]
name = "tick-timer"
kind = "timer"
provides = ["timer.periodic@1"]
requires = ["platform.clock@1"]
contexts = ["task"]
```

描述文件由构件作者维护。接口版本按主版本精确匹配，符号名必须通过标识符与包元数据校验，不能把任意字符串拼进 Rust。构件清单声明需求，不构成权限证明。模拟传感器仅用于实验，改用真实设备还需相应驱动和板级验证。

### 组装器如何工作

1. 识别 v1 设备、v2 旧托管或新声明式入口，分别转换成同一种内部表示。保留原字段来源，明确区分默认值和显式选择。只有兼容适配器能识别历史负载名称。
2. 从应用入口和必需平台服务出发，递归展开 provides/requires。解析顺序为显式绑定、已声明的唯一默认项、唯一合法候选；显式错误直接拒绝。缺失、歧义、版本错配均给出完整需求链。运行时的双向交互可以成环，初始化依赖必须能够排序。
3. 核对上下文、接口组合、资源独占、容量和预算。应用可用权限由声明需求、部署授权和平台能力共同限定，缺少必需授权即失败。串口输出构件可以持有独占设备，应用只能调用 publish，不继承原始设备权限。
4. 生成最小所需的接口视图、模块关联类型、任务入口和初始化顺序。使用 trait 与编译期检查验证签名，构建后复核 Cargo 闭包、实际特性、包指纹、链接符号和内存预算。配置可达性不等于最终二进制可达性。
5. 为每次构建导出解析结果 plan.json、配方 recipe.rs、选中理由、授权矩阵、资源账本和输入指纹。相同输入应产生规范化后相同的绑定，排除时间戳和临时目录；不得承诺未经验证的逐字节镜像复现。

例如 `temperature → timer.periodic@1 → tick-timer → platform.clock@1 → OSTD`。若板级时钟缺失，诊断需展示这条链。温度应用不要求网络，网络栈、UDP 工作线程和网卡适配器不应进入应用构建图。对共享平台代码无法裁剪的部分单列说明。

### 开发体验的验收路径

从仓库外运行现有的 new、list、check、graph、generate、build、run、size 命令并扩展其输出。new 生成可直接构建的项目；list 能按类别查看实现、限制和样例；graph 能追踪每条选择理由。目标是只更换配置即可在两种合法实现之间切换。新增第三种同契约实现只需增加外部包与声明。当前可执行的 P13 命令见[上手指南](getting-started.md)。

## 4. OSTD 适配边界

保留 OSTD 为唯一实际后端。平台适配层按具体操作提供小接口，不镜像整个 OSTD。第一轮覆盖任务启动和唤醒、时钟、同步守卫、页与槽位操作、串口及网卡。普通 API 不暴露 Task、VmSpace、HeapSlot、原始地址或允许延长设备借用的能力。调度器、堆和中断的可信适配器保留必要的 OSTD 类型和上下文前提。不要用一个通用句柄抹掉所有权或 IRQ 限制。

[OSTD 初始化](../../ostd/src/lib.rs)包括页元数据、物理页分配器和内核页表。应用没有用户页表也不能据此认为这些开销消失。用 M0 的最小启动实验评估固定成本，用 M3 的依赖审计评估解耦。宿主测试替身只用于验证契约，不算第二个可启动后端。若目标变为无 MMU 的 Cortex-M，须用独立可行性试验重新评价底座，不把当前三端数据外推到 MCU。
