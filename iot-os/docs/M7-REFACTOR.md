# M7 后工程重构方案 · 按功能域组织构件，统一组装与验证

**状态**　[R0、R1](R0-R1.md)、[R2](R2.md)、[R3](R3.md)、[R4](R4.md)、[R5](R5.md) 与 [R6](R6.md) 已完成。基线为 [M7 · 6f163f3b9](https://github.com/le-monde-bleu/asterinas/commit/6f163f3b9b98a2081482fdcbf532d4dfe03a427b)。
范围限于 `iot-os/`，保留独立子项目、原版 OSTD、OSDK、上层 Safe Rust、内核态应用与三个现有目标平台。
本轮不推进 P14–P20，不增加新的内核功能。

**重构完成的判断**　开发者从一个应用配置可以追到需求、候选构件、选择理由、实际绑定和执行证据。
增加已有角色的实现只涉及实现包、对应测试以及必要的独立审核，不必编辑组装器分支、内核源码或其他应用。
增加全新角色仍需设计接口、适配及验证其安全不变量。

## 1. 先按实际代码划清问题

| 当前证据 | 造成的维护问题 | 重构决策 |
|---|---|---|
| [通用接口](../crates/api/src/lib.rs)、[任务与调度](../contracts/rt/src/lib.rs)、[内存](../contracts/memory/src/lib.rs)、[服务与执行](../contracts/flow/src/lib.rs)分属四个包。[catalog.py](../tools/catalog.py) 的 signatures 只扫描第一份 | 从通用 Trait 清单无法获知全部角色和实现 | 统一检索和角色描述，保留分开的最小依赖包 |
| [component.toml](../tools/component.toml)、[critical.py](../tools/critical.py) 的 DEFAULT、[flow.py](../tools/flow.py) 的 OPTIONS 和各包清单分开维护 | 名称、缺省值、允许组合可能不同步 | 用角色规范、实现清单和部署策略生成同一份只读目录索引 |
| [crates/apps](../applications/compat.rs) 用相对路径引用三个应用，[project.py](../tools/project.py) 的 inputs 枚举对应源文件 | 修改工程布局会影响兼容构建和证据采集 | 所有入口经应用包解析，按选中依赖收集输入 |
| [builtin.rs](../runtime/image/builtin.rs)、[system.rs](../runtime/image/system.rs)、[recipe.rs](../runtime/image/recipe.rs) 并存，部分算法和业务仍在 src | 相同业务经不同入口可能选到不同实现 | 旧配置在入口转换一次，构建阶段只消费一份规范化计划 |
| [thermal.rs](../runtime/adapters/samples.rs)、[workloads](../runtime/adapters/)、[meter.rs](../experiments/probes/meter.rs) 与产品代码共用源码树 | 场景名称、适配、观测代码混在一起，难以确认裁剪效果 | 分开业务、通用运行路径与实验探针，检查最终依赖和符号 |
| [M7 复现脚本](../tests/m7_replay.sh) 串接多代回归和历史快照 | 迁移目录容易破坏旧版证据，重复启动也可能重复计数 | 归档只读，测试按能力组织，阶段名仅用于复现入口与追溯 |

**分类纠正**　[bitmap 的清单](../components/scheduling/ready_queue/bitmap/component.toml) 声明 `ready_queue`。
[Window 位图配置](../applications/window/bitmap.toml) 选择 `rt.fifo` 和 `rt.bitmap`。
[EDF](../components/scheduling/scheduler/edf/component.toml) 声明 `queue = "internal"`。
按算法名称猜测角色会导致错误的组合判断。

## 2. 目标目录与依赖方向

下图为目标布局，路径相对 `iot-os/`。
缩进表示代码归属，只有需要独立编译、裁剪或限制依赖的单元才单设 crate。

```text
iot-os/
├── applications/                       业务工程，保留现有入口路径
│   └── window/{app/,app.toml,system.toml,vectors.json,...}
├── contracts/                          公开契约，只定义 Trait、值类型、错误
│   ├── app/                            应用上下文与回调
│   ├── policy/                         细粒度策略接口
│   ├── rt/                             任务和调度共享 Key、Job
│   ├── memory/                         Pool、Heap
│   └── flow/                           服务、执行器、值传递接口
├── components/                         标准实现，按功能域和角色定位
│   ├── task/{record/{fixed,split},controller/{ordered,tiered}}
│   ├── scheduling/{scheduler/{fifo,edf},ready_queue/{ring,bitmap}}
│   ├── memory/{pool/{bits,binary},global_heap/{pages,slabs}}
│   ├── service/{dispatcher/{dense,sparse},services/{basic,scaled}}
│   ├── execution/executor/{event,workers}
│   └── ...                             各域的 policies/ 放置局部策略
├── runtime/                            内核核心
│   ├── core/                           任务账本、权限、资源提交规则
│   ├── adapters/                       连接构件、账本与平台，管理回调时机
│   ├── platform/ostd/                  持有 OSTD 对象、注册调度和堆、驱动
│   └── image/                          启动入口、SystemRecipe、OSDK 构建模板
├── catalog/{roles/,profiles/,schema/}   角色规则、缺省选择、版本化格式
├── tools/
│   ├── iot-build                       稳定 CLI
│   └── assembler/                       解析、选择、核验、生成、证据
├── sdk/{templates/,examples/}          可复制到仓库外的开发材料
├── tests/{contracts/,assembly/,runtime/,integration/,compat/,fixtures/}
├── experiments/{probes/,workloads/,runners/,analysis/}
├── results/                            已有归档保留原路径，新结果按运行编号保存
├── docs/                               指南、架构决策、复现索引
└── target/                             生成工程、临时缓存和待归档证据
```

初期保留根 Cargo、OSDK 配置、工具链、链接脚本和锁文件。
先用 `src/lib.rs` 薄入口转发，等三端验证启动宏、链接布局和 OSDK 生成工程后再收拢到 image。
若 OSDK 对包根位置有约束，保留根入口并记录原因。
不引入 Asterinas 上层 kernel 依赖。

### 2.1 依赖规则

下图箭头表示允许的编译依赖。
逻辑调用通过契约传递，核心无需导入具体实现。

```text
生成的 image ──→ 选中应用、构件、adapters、platform/ostd
应用          ──→ contracts/app
构件          ──→ 对应域 contracts
adapters      ──→ core、contracts、platform/ostd 的受限接口
core          ──→ contracts
platform/ostd ──→ OSTD、contracts
```

- 只允许平台包以及启动宏所需的 image 直接依赖 OSTD。
  通过窄接口或回调注入启动函数和算法，避免平台反向依赖 image。
  平台包不得重新导出完整 OSTD 给应用或构件。
- 保留 `no_std` 和 `forbid(unsafe_code)`。
  公开上下文只提供获准操作，应用不能构造资源凭证。
  对生成后的 Cargo 依赖图验证直接和传递依赖、特性及包来源，核对源码输入与最终产物。
- 目录位置不授予权限。
  平台、核心、关键构件、构建与审核工具分别计入对应可信范围。
  编译期依赖约束不能提供地址空间隔离，也不能保证回调一定结束。

### 2.2 构件边界

| 功能域 | 配置角色 / Trait | 标准实现 | M7 外部对照 | 核心或平台保留的责任 |
|---|---|---|---|---|
| 任务 | task_record / TaskRecord | fixed、split | list | 身份、代次、任务对象寿命 |
| 任务 | controller / Controller | ordered、tiered | states | 状态迁移合法性及最终提交 |
| 调度 | scheduler / Scheduler | fifo、edf | rotate | OSTD 注册、任务引用、切换 |
| 调度 | ready_queue / ReadyQueue | ring、bitmap | line | 成员校验、去重、队列归属 |
| 内存 | pool / Pool | bits、binary | cells | 范围、所有权、归还检查 |
| 内存 | global_heap / Heap | pages、slabs | bytes | 分配器注册、页资源、布局及归还 |
| 服务 | dispatcher / Dispatcher | dense、sparse | scan | 调用身份、权限、进入退出检查 |
| 服务 | services / Services | basic、scaled | checked | 服务签名、授权、实际资源操作 |
| 执行 | executor / Executor | event、workers | direct | 线程创建、预算、阻塞与唤醒 |

完整角色、局部策略和应用扩展分开列出。
例如 `Placement` 控制局部放置行为，不能作为 `Heap` 注册。
`EventHandler` 处理事件，不能自行创建工作线程。
已由完整实现接管的策略槽如被再次指定，必须显式支持组合或报冲突，禁止静默忽略。

### 2.3 文件迁移与拆分原则

| 现有位置 | 目标与操作 |
|---|---|
| crates/api、crates/components | 先将通用接口按模块整理，再拆 app 和 policy。保留 iot-api 兼容导出，确保同一镜像中的 Trait 只有一个定义。策略实现按用途落到所属域 |
| critical/api、critical/memory/api、flow/api | 首次搬迁保持包名、版本、公开符号和接口语义。开发工具从契约源生成可独立使用的 SDK 副本并核对摘要 |
| critical、flow 实现 | 迁入上表角色目录。独立模型移入 tests/contracts。对关键包维持现有文件白名单，测试和 README 放到包外 |
| src/engine.rs、gate.rs、safety.rs、lifecycle.rs | 纯规则移入 core。依赖时钟、锁或设备的操作留在适配层，跨层只传值、受限句柄和结果 |
| src/modular.rs、flow.rs、arena.rs、platform/ostd | 拆分规则、回调编排、OSTD 对象操作。先保留同一 crate 的私有模块边界，再逐个拆包验证锁顺序和访问权限 |
| src/thermal.rs、workloads、crates/apps | 采样、发布与网络收发循环提取为通用适配。温度、窗口、帧处理规则归应用。兼容入口改为引用相同的应用包 |
| src/policies、buddy.rs、scheduler.rs、services.rs、dispatch.rs | 逐项标记为可选实现、固定机制或兼容项。保留有独立行为的算法。只有对照结果相同且所有调用点已迁移才删除副本 |
| developer/m7、src/meter.rs、tests/m*_*.py | 可复制示例进入 SDK，构建与执行验证进入 tests，计时与分析进入 experiments。已有记录使用原提交复现 |

## 3. 一个配置、一份计划、一个生成入口

### 3.1 每项信息只维护一次

| 信息 | 权威来源 | 谁来校验 |
|---|---|---|
| 方法签名、值类型、错误语义 | contracts 中的 Rust 定义和契约测试 | 编译期 Trait 约束、宿主模型 |
| 角色版本、基准权限、调用上下文、可组合条件 | catalog/roles | 组装器固定规则，包声明不得降低要求 |
| 实现 ID、角色、容量、队列归属、资源需求 | 每个实现的 component.toml | 规范化后核对契约、静态断言与目标平台 |
| 候选优先顺序、缺省实现 | catalog/profiles | 只在需求需要且未显式指定时使用 |
| 应用入口、业务需求、状态预算 | app.toml | 需求解析、接口版本匹配 |
| 平台、许可上限、资源预算、显式选择 | system.toml | 解析器和部署检查 |
| 关键实现的审批范围、摘要、平台与依赖 | 部署方独立提供的审核文件 | 构建前独立核对，拒绝应用自批 |

保留 `rt.*`、`mem.*`、`flow.*` 和 `client.*` 标识，目录变更不改变配置含义。
索引由工具从指定根目录的清单生成，拒绝重复 ID、未知角色和路径越界。
普通应用目录不能覆盖标准实现。
对当前三种包形态分别保留读取器，包括单文件客户构件、独立应用包和已审核关键包。
统一的是解析后的描述与验证流程，各自的输入限制继续生效。

例如现有 FIFO 清单在规范化后的逻辑描述可表示为下列形式。
这只是目标索引的示意，不能直接覆盖现有已审核清单。

```toml
[implementation]
id = "rt.fifo"
role = "scheduler"
contract = 1
queue = "external"
capacity = 8
state_bytes = 1024
context = "irq-locked"
```

角色 ID 与 Rust 实现的对应关系通过固定导出约定或受控映射生成。
禁止把清单中的任意 Rust 片段、Cargo 钩子或 Python 脚本拼到构建流程。
依赖审核覆盖契约包、实现源码、清单和目标平台。
路径变化影响审核摘要时由审核者复核并更新记录，不能在构建时自动批准新摘要。

### 3.2 组装器内部职责

| 目标模块 | 迁移来源与职责 | 产物 |
|---|---|---|
| compat | assembly.migrate、旧 feature 和历史配置入口 | 带来源位置的统一请求 |
| inventory | catalog、providers、各域硬编码选项 | 可检索的契约与实现索引 |
| resolve | demand、extensions、各域 select 的选择部分 | 需求闭包、显式覆盖、缺省值及理由 |
| validate | critical、memory、flow、assembly 的约束检查 | 角色、权限、容量、上下文、审核和冲突诊断 |
| plan | 集中规范化，按稳定键排序，记录输入版本 | 带 schema 版本的 plan.json |
| emit | Rust 绑定、Cargo 与 OSDK 工程生成 | recipe.rs、清单、锁文件、预算脚本 |
| evidence | project 的指纹、依赖与资源统计 | 输入摘要、依赖图、镜像及运行证据 |

保留 [tools/iot-build](../tools/iot-build) 的现有命令和参数。
`list` 和 `list --category` 读取同一索引，以兼容视图输出。
`check`、`graph`、`generate`、`build`、`run`、`size` 共用一次解析实现。
生成器只消费已验证的计划和内容匹配的输入，不能再次选择默认值。
计划记录每个角色的来源、依赖边、具体版本、所选实现、配置依据、审核引用、资源预算和排除理由。
绝对路径、时间戳、运行编号放入证据文件，避免干扰同配置的语义比较。
生成目录按平台、工具链、锁和计划摘要隔离，避免复用前一版本的 OSDK 启动清单。

选择顺序为显式且合法的配置、可满足依赖的配置档缺省值、唯一兼容候选。
不合法的显式选择直接报错，不能降级成缺省值。
闭包出现循环、候选歧义或未消费的字段时给出原文件、字段和依赖链。
安全检查在最终选择之后再执行一次，生成期间只使用已核验的不可变源码副本。

### 3.3 以 Window 作为贯穿迁移的样例

使用当前 [应用入口](../applications/window/app/src/lib.rs)、[需求](../applications/window/app.toml) 和 [测试向量](../applications/window/vectors.json)。
保留 `Plugin::init` 与 `Plugin::handle`。
对输入 3、9、12、6 应输出 3、6、8、9。
启用审核构件时，部署方经 `--review` 提供对应审批文件。

| 配置或改动 | 预期 |
|---|---|
| [product.toml](../applications/window/product.toml) | 满足采样、定时、发布需求，记录自动选择的来源 |
| [fifo.toml](../applications/window/fifo.toml) | 选择 fifo、ring、split、tiered，验证任务轨迹和业务输出 |
| [bitmap.toml](../applications/window/bitmap.toml) | 调度器保持 fifo，队列变为 bitmap，同时核对构建依赖 |
| [edf.toml](../applications/window/edf.toml) | EDF 使用内部队列，保留截止期参数 |
| EDF 额外指定 ring | 在生成前拒绝，并指出队列归属冲突 |
| 去掉 sensor.read 授权 | 拒绝未获许可的需求，不能隐式增加权限 |
| 修改已批准实现、沿用旧批准记录 | 审核失败，不生成镜像 |

再按 [M7 普通构件](m7/ordinary.md) 接入一个仓库外分发器，按[关键构件审核](m7/review.md)接入独立队列。
验证两次接入分别只改客户工程和必要的部署审核记录。
每次回切标准实现，比较应用结果、实际依赖、符号及运行轨迹。

## 4. 不随目录迁移改变的安全约束

以 [OSTD 安全不变量台账](../OSTD_INVARIANTS.md) 为验收依据。
每次迁移记录原入口、新入口、所用 OSTD 保证、上层前提、失败后果、正反例和剩余假设。
保留历史编号，新约束独立追加。

| 边界 | 核心必须保留的检查 | 反例或验证点 |
|---|---|---|
| 任务与调度 | 校验代次、成员、状态和队列唯一性，IRQ 受限区内禁止睡眠与无界分配 | 过期任务、重复入队、阻塞唤醒、退出重用 |
| 池与全局堆 | 核对布局、范围、重复归还、页资源所有权，分配路径不能递归分配 | 非法归还、耗尽、预期终止、回收后复用 |
| 服务 | Gate 复核调用身份、授权和签名，检查失败不得产生资源提交 | 重复服务号、签名不符、回调失败后再次合法调用 |
| 执行器与应用 | 普通回调在约定的锁外运行，线程创建与预算由核心控制 | 不允许的任务创建、超额事件、过载后恢复 |
| 构建 | 关键包不随目录移动获得额外依赖。普通包无法直接导入 OSTD | 符号链接、额外文件、错误平台、摘要漂移、传递依赖越界 |

## 5. 分阶段实施和回滚

阶段编号 R0–R6 仅用于此次重构，M0–M7 保留原义。
每阶段应可独立提交。
文件移动和行为修改分开提交，先让新旧路径对照，再切换默认入口。
每阶段执行受影响的模型、拒绝用例和三端代表配置，R5、R6 执行完整矩阵。
若行为、审批边界或资源预算出现无法解释的差异，暂停切换并使用上一阶段已验证的入口和相应锁文件。

| 阶段 | 实施内容 | 完成条件与回退点 |
|---|---|---|
| R0 固定基线 | 从 M7 提交创建只读基线，清点 CLI、包、特性、脚本、硬编码路径和台账入口。制作旧路径到新路径映射及去重用例表 | 用原脚本复算并在三端重建代表镜像。先解决基线漂移，不改产品路径 |
| R1 统一目录索引 | 新增角色规范、清单读取器、缺省配置和冲突诊断。旧选择器继续负责构建，新索引只做对照 | 九类角色与已有策略均可检索。比较所有历史输入的选择、拒绝阶段和原因。差异未清零前保持旧入口 |
| R2 统一计划与生成 | 引入版本化 plan，抽出兼容转换、验证、工程生成与证据模块。先复用原目录 | 两套生成路径在匹配配置下的类型、授权、依赖、预算和输出一致。切换以整个构建为单位，禁止混用不同版本产物 |
| R3 迁移契约与构件 | 先 flow，再任务调度，最后内存。每域依次迁接口、实现、模型与样例，复核包摘要和兼容导出 | 每域通过标准、外部、联合、回切以及拒绝用例。以域为单位回退读取器和对应包，禁止降低审批要求 |
| R4 拆分核心与应用 | 提取纯账本和适配层，收敛 OSTD 依赖，迁移通用采样与网络循环，去除跨目录源码引用 | 六个应用和独立统计应用运行。产品构建不依赖实验目录，OSTD 依赖仅出现在许可位置。按应用或适配层分别回退 |
| R5 整理工程与实验 | SDK、测试、探针、复现脚本各归其位，整理 image 和 OSDK 工程模板。运行三平台完整对照 | 无观测特性时无计时探针。历史提交可重放，新入口保留旧命令与关键输出格式。出现启动差异时保留根工程壳 |
| R6 清理与冻结 | 删除无调用且已有等价证明的实现，保留旧配置转换。只读框架外重做 M7 接入并重新完整回归 | 所有差异归因、记录可复算、台账链接可追溯，实际构建不再需要旧选择器。清理提交单独可撤回 |

优先用 R1、R2 和 Window 跑通纵向流程，再按域搬迁。
直接移动全部目录会同时改变包路径、审核内容、锁和测试输入，难以定位差异。

## 6. 验收、资源对照与停止条件

下表保留 [M7 验收报告](M7.md)定义的原始验收口径。执行结果、限制与重放步骤见 [R6 报告](R6.md)。

| 验收维度 | 对照方法 | 通过条件 |
|---|---|---|
| 历史兼容 | 用例 ID 包含平台、业务、规范配置和预期结果，建立旧脚本到新测试映射 | 保留 M7 去重后的 682 次正常启动与 3 次预期终止所覆盖的行为。历史版本启动单列，不能冒充新内核启动 |
| 替换与裁剪 | 对照 [27 对替换](../results/m7/substitutions.csv)、[每端 40 项](../results/m7/matrix.csv)及[覆盖表](../results/m7/coverage.csv) | 逐项核对实际生效的构件、依赖和行为。每端保留 140 个可共同执行的取值对。缺少共同负载的 4 对单列 |
| 资源 | 用同平台、同工具链、锁定依赖、同输入、预算和计时开关重建 M7 与候选版本。沿用[每端 23 项](../results/m7/baseline.csv)的配对方法 | 比较 text、data、bss、链接跨度、预算余量、受管堆峰值页数和构建时间。每项不超预算，非零变化记录原因。栈预留与动态水位分开 |
| 性能 | 保留五种组合、两个负载、三平台、每组十轮的 300 次串行启动，轮换顺序。按平台分别报告[操作计时](../results/m7/performance.csv)与[网络时延](../results/m7/network.csv) | 核对 11,700 次请求的正常、忙、协议拒绝与超时分类。分别报告中位数、P95、P99 和样本量。x86-64 尾延迟差异需复测，不能由单次波动归因 |
| 开发和审核 | 独立目录创建应用、接入普通构件与审核构件，复查冻结前后源码和文件集合，统计改动位置与审核代码量 | 接入阶段框架源码改动为零。新冻结摘要以重构后目录计算，不能要求与 M7 的 1,043 个文件逐字节一致 |
| 文档与复现 | 新运行保存源码版本、工具链、命令、计划、审核引用、失败与复测日志。历史记录保留原路径与原始摘要 | 从干净副本可构建并离线复算。旧文档中的路径由迁移索引或基线提交定位，不改写实验原件 |

同配置比较时保留外部依赖版本，记录本地包路径或包名导致的锁差异。
缓存冷启动和增量构建分别测量。
若镜像发生变化，先检查启动清单、编译特性和依赖，再比较符号、段布局与对齐。
将重构带来的差异和算法替换的差异分两张表报告。
QEMU 结果仅说明对应虚拟平台上的行为，自动化接入不等于真人试用。

**最终交付**　提供按角色检索的构件目录、应用开发指南、普通与关键构件接入指南、迁移映射、单一构建入口、三平台对照报告和更新后的安全不变量台账。
开发者应能只读框架，通过公开接口完成应用开发与既有角色的替换。
到达以上条件即可结束此次重构。
新平台、新隔离机制、更多算法和实板实验另行立项。
