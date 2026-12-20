# OSTD IoT 原型开发追踪

后续开发见 [P11–P13 工程实现方案](docs/P11-P13.md)，涵盖统一组装、外部构件与应用扩展，以及开发者视角的最终验收。

## 当前路线 · 优先复用现有 OSTD

目标是运行在现有 OSTD 支持平台上的 **IoT 网关和边缘计算设备**。主线不再安排 Cortex-M、无 MMU 后端或无堆内核移植。沿用独立的 `iot-os/` 工作区。Monitor 和 Actuator 继续提供端到端联动负载，可由独立镜像或宿主模拟，设备端固件不属于本项目的交付范围。

- **平台顺序**。当前目标为 x86-64 QEMU/KVM、ARM64 与 RV64 QEMU/TCG，均为单核。LoongArch64 尚未验证。其他架构要重新检查启动配置、UART、时钟、网络设备、预算链接脚本和工具链，具体板卡另需实机验证。
- **复用原则**。优先用原版 OSTD 的任务、同步、内存、时钟和设备接口。调度策略、协议处理、资源账本和验证逻辑优先在上层 Safe Rust 实现。通过历史提交保留 P2 的 `assembly` 扩展作为对照，不把新增底层机制作为默认路线。对每项差异分别记录功能、依赖和安全保证，尤其不能把上层串口句柄约定等同于禁止访问原始串口。
- **P3 网关数据路径**。已接通单核虚拟网卡与宿主 UDP 端点。通过带序号的传感数据、控制请求和应答验证双向联动。默认 [OSDK 配置](OSDK.toml) 和[串口基线](board.py)保持关网，只有[网络回放](tests/udp.py)启用网卡。
- **P4 边缘混合负载**。已在同一网关运行周期采样、控制请求和批量上报，比较 FIFO、优先级、不同工作线程数与背压策略。下文分列未过载与过载结果。
- **P5 跨平台验证**。ARM64 已复用原版 OSTD 与同一上层内核，回放全部测试输入。两端均为虚拟平台，尚无实机结论。

- **P6 与 P7**。在独立 IoT 内核中装配任务生命周期与内核服务，RV64 使用原版 OSTD 的公开 MMIO 接口。

- **P8–P10**。按调度事件、执行模型和内存算法装配，完成三平台功能验收，详见[组合实验](results/p810/accept.txt)和[安全台账](OSTD_INVARIANTS.md)。

以下按时间保留既有实验。旧路线中的 MCU、共享栈抢占计划不再作为后续验收条件。

## 2026-12-20 · P12 外部应用与自定义构件

基线 [P11 fcf6ae665](https://github.com/le-monde-bleu/asterinas/commit/fcf6ae665314f9048ba3b89fb753afd140e33971)。P12 检验独立开发者是否能只改自己的工作区，接入应用和策略并生成可启动的系统。用法见[外部开发指南](docs/P12.md)，信任假设和资源边界见[安全台账 S23](OSTD_INVARIANTS.md)。

### 实现与取舍

- [新建、审核和组装](tools/extensions.py)使用版本 2 配置。开发者项目包含单独的 Cargo 工作区、锁文件、API 快照、应用和五个策略 crate。支持独立修改任意一个实现，保留其他模板。框架没有接受任意 Cargo 工程或动态加载二进制插件。
- [公共契约](tools/sdk/api.rs)通过借用授予运行上下文。事件处理函数无法调用线程让出接口。模拟传感器按授权返回样本，未提供原始 UART、网卡或网络发送句柄。每个外部应用使用有限输入，输出队列容量固定为 4。
- [内核适配](tools/sdk/runtime.rs)把外部选择器的作用范围限制为三个真实工作任务。锁外选择器逐个给出索引，内核验证后生成秩顺序。锁内只查询该顺序和关联常量。外部初始化器接入现有生命周期链，属性随任务元数据保存，外部终结器先于内部资源回收。服务仍由 Dispatcher 检查请求类型和路由。256 B 服务池的放置建议由 Pool 复核，通用堆的分类和回收绑定为同一类型。
- 开发者命令在私有临时目录生成启动工程，编译受信任的清单和复制后的客户端源文件。复用 P11 的内核入口、生命周期和调度器。接入点在生成副本中按唯一匹配替换，框架源文件发生变化导致匹配失败时终止构建。代价是需要跟踪上游源码结构，且默认不共享开发者的构建缓存。
- 本轮未修改 `iot-os/src`、`iot-os/crates`、OSTD、OSDK。新增的主机生成器与生成到镜像内的适配器仍需审查。受控构建和 Safe Rust 无法保证外部实现一定返回、按时执行或遵守业务语义。

### 验证与纠错

- 内置路径沿用 P11 矩阵。每平台 73 个配置、79 次正常启动。主回归和 36 个扩展组合在两个目录并行执行，使用相同启动锁。独立组合验收成功后停止原串行脚本重复启动的那一轮。对照[串口与网络 x86-64](results/p12/x86_64/behavior.txt)、[ARM64](results/p12/aarch64/behavior.txt)、[RV64](results/p12/riscv64/behavior.txt)和[36 组验收](results/p12/accept.txt)。版本 1 的配置回归见[配置记录](results/p12/config.txt)。
- [外部项目矩阵](tests/external.py)在每个平台运行 control、event、thread、alternate、invalid、hooks 和 cleanup。共 21 次启动，含 3 次无扩展对照。独立 RV64 开发者命令另测一次从新建到启动的完整流程，故意设置错误编译器包装器和降级 lint 环境变量，验证工具清除覆盖项。见[命令行记录](results/p12/extensions/cli.txt)。
- 标准事件应用读取任务标签 257，服务池偏移为 240，结果为 `[20, 34]`。线程应用结果为 `[10, 14]`。替换策略后调度顺序由 123 变为 321，任务标签为 513，服务池偏移为 16，事件结果为 `[28, 52]`。仅实现选择器并复用内置事件钩子的组合也通过。
- 故障注入验证非法索引回退、初始化失败后的两次终结、已占用区域拒绝、传感器拒绝和输出容量复核。服务返回错误后成功复用同一缓冲块，再次进入服务时前一调用已清理。
- [构建前拒绝 23 项](results/p12/extensions/host.txt)。每平台另拒绝 unsafe 声明、事件中让出 CPU、调用未授权网络、直连 OSTD、访问内核、缺少选择器、堆参数不一致和不可跨线程传递的属性。详见 [x86-64](results/p12/extensions/x86_64/negative.txt)、[ARM64](results/p12/extensions/aarch64/negative.txt) 和 [RV64](results/p12/extensions/riscv64/negative.txt)。最后一项初次按 Send 匹配错误标题未命中，改为单独注入带指针的属性并核对线程传递诊断。三平台用 `--reject-only` 重新执行全部 8 项编译拒绝，保留之前已通过的 7 项启动记录。

定位并修复了服务池故障注入中的偏移类型错误、命令行启动 QEMU 时缺失的 Python 导入，以及缺失 Select 实现时错误匹配的诊断关键词。全局堆策略和配置常量新增编译期一致性检查，避免按错误的尺寸档位执行自检。最终验收只采用修复后完整跑通的记录。

### 资源对照

[历史对照表](results/p12/delta.csv)按平台配对全部 73 组内置镜像，详见[统计摘要](results/p12/delta.txt)。每平台 62 组有链接跨度的记录，相对 P11 的变化范围分别为 x86-64 −112 至 +4,112 B、ARM64 −776 至 +1,680 B、RV64 −304 至 +64 B。每平台 54 次分配探针的峰值页数逐一相同。内置镜像没有链接外部构件。尽管内核源码未改，换构建目录重新生成仍观察到尺寸变化，不能把历史差值直接归为扩展代价。参见[本轮输入摘要](results/p12/inputs.sha256)。

下表按字节列出[同路径扩展实验](results/p12/extensions/summary.txt)实测值。

| 平台 | 无扩展跨度 B | 事件应用增量 B | 线程应用增量 B | 事件与线程的 bss 增量 B |
| --- | ---: | ---: | ---: | ---: |
| x86-64 | 2,983,584 | +36,912 | +32,816 | +48 |
| ARM64 | 1,552,504 | +38,352 | +34,624 | +48 |
| RV64 | 1,381,224 | +29,072 | +25,312 | +48 |

两类默认扩展的 data 均无增量，启动堆探针的峰值页数与各自对照相同。

[扩展资源原表](results/p12/extensions/resources.csv)以同平台、同构建目录、相同基础后端的 control 为参照。外部应用的增量包括新增任务、服务、示例业务、适配器及验证输出。不能将它们全部解释为抽象开销。alternate 还改变了分配和保留策略，单列为功能实验。三平台均为单核 QEMU，x86-64 使用 KVM，ARM64 与 RV64 使用 TCG，ARM64 开启指令时钟。不从这些记录推断实机性能、活动栈或业务全程峰值。

P12 的边界为模板内的静态扩展。P13 再验证公开文档能否支持从空项目开发两种新业务，以及开发者使用成本。

## 2026-12-20 · P11 统一构件组装机制

本轮以 `e102b779c` 为起点。验证目标是开发者只改一份配置即可生成已有系统，不要求开发者编辑内核源码。见[使用指南](docs/P11.md)、[构件描述](tools/component.toml)和[安全台账](OSTD_INVARIANTS.md)。OSTD 和 OSDK 没有改动。

### 实现与取舍

- 以 [system.toml 示例](examples/gateway.toml)为入口。构件声明、板级设备、功能传递、参数和静态预算先在主机解析。Rust 类型、链接预算、运行时票据与设备探测仍各自独立检查。主机工具使用 Python 标准库，复用现有测试环境。
- [内核配方](src/recipe.rs)保留任务元数据及其扩展契约。[SystemRecipe](src/system.rs)在编译期绑定两个可迁移调度策略、时间片策略、具体队列、记录扩展、事件服务、内存放置和全局堆策略。单一 OSTD 启动入口及静态全局堆注册留在工作区根。执行分支、业务角色和驱动由生成的功能集合裁剪。无需为每个构件增加独立 crate。
- 为防止回归向量迁移时漏掉隐式能力，测试入口先将旧向量转为 TOML，再由统一入口求闭包，与旧功能闭包核对。按平台共享 OSDK 编译缓存并为每个配置单独保存生成物。开发者命令则按平台和配置目录隔离，额外测试三平台独立工程启动。旧入口暂存于 [builtin.rs](src/builtin.rs)，供历史对照和独立编译拒绝测试使用。
- 同一目录内切换功能时继续先解除 OSDK 的暂存硬链接。开发者工具先建立启动工程，按内核锁解析启动依赖，复核依赖锁、解析后的功能集合与链接符号。TOML 无法填写任意 Rust 类型、路径或代码。构建工具和生成目录仍需信任。

### 回归与证据

在 comp-research 开发容器的临时内存文件系统执行。使用单 CPU、开发构建、关闭增量与调试信息，栈参数 128 页。x86-64 使用 KVM，ARM64 使用 TCG 与指令时钟，RV64 使用 TCG。复测命令在[指南](docs/P11.md)末尾。归档[输入摘要](results/p11/inputs.sha256)按 LF 规范化，覆盖构建、源码、测试和工具。每个平台分别保留 `profiles.jsonl`、`symbols.txt`、`standalone.txt`、`size.json`、串口、抓包、请求记录和编译拒绝日志摘要。

- 每平台 73 个有效镜像，含 26 个基础向量、2 个 UDP、9 个混合和 36 个扩展组合。按 28 + 2 + 13 + 36 共 79 次正常启动，三平台合计 237 次。三平台的独立生成工程各另做一次基础启动，不计入矩阵。ARM64 和 RV64 还复测了无网卡与错误设备拒绝。
- [配置测试](results/p11/config.txt)覆盖六个示例在三种架构上的解析与往返、临时外部配置目录、28 项拒绝，包括两项 rustc 反例。另保留原有非法功能组合、客户端依赖、越权访问和超预算拒绝用例。每平台验证 73 组配置与实际编译指纹，核查 26 个基础镜像的模块符号。边界结果、类型布局、启动依赖锁均与 P10 一致。
- 对照 [x86-64](results/p11/x86_64/behavior.txt)、[ARM64](results/p11/aarch64/behavior.txt)、[RV64](results/p11/riscv64/behavior.txt) 的串口行为标记、两种 UDP 配置各 145 个请求的响应、每平台 13 × 648 个混合请求的状态，未发现差异。突发阶段每平台仍有 624 个忙响应，恢复阶段全部成功。另见[扩展组合](results/p11/accept.txt)及[跨平台](results/p11/compare.txt)[复核](results/p11/riscv64.txt)。比较按行为标记和响应进行，不要求时间戳完全一致。
- 扩展组合在独立目录复用相同启动锁，与基础回归并行执行。三份独立验收均完整退出后，停止了原串行脚本自动发起的重复验收。归档使用独立验收结果。x86-64 独立启动的串口在 `IOT DONE` 后还留下 `ERR` 前缀，QEMU 返回预期的 33。原版 OSTD 的 x86 关机路径会尝试 ISA debug-exit，若调用返回，上层会输出关机失败日志。仅凭截断前缀无法确认完整内容，未修改 OSTD 或过滤串口。

### 资源开销

[逐项对照](results/p11/delta.csv)和[统计摘要](results/p11/delta.txt)以字节为单位，差值均为 P11 减 P10。历史归档覆盖 73 组 ELF 段尺寸，其中基础和扩展组合的 62 组还记录链接跨度。缺项留空。启动文件包含封装及对齐，不能代替链接跨度。

| 平台 | text 增量 | data 增量 | bss 增量 | 链接跨度增量 | 62 组最小剩余预算 |
| --- | ---: | ---: | ---: | ---: | ---: |
| x86-64 | −24 至 +576 | −8 | −176 至 +176 | −4,112 至 +4,096 | 62,096 |
| ARM64 | −2,612 至 −92 | −8 | −208 至 +64 | −2,392 至 −104 | 1,495,048 |
| RV64 | −142 至 +298 | 0 | −48 至 +112 | −304 至 +624 | 1,684,328 |

每个平台 54 次带堆探针的回放均与对应 P10 峰值页数相同。x86-64 的剩余空间最小，应继续保留逐镜像链接检查。

为分离源码目录等构建差异，另用[同路径脚本](tests/paired.sh)在每个独立目录内先构建原始 P10，再切换为 P11。使用同一份启动锁。四个向量为基线、混合网关、分级环形队列与最佳适配网关、3 tick 工作线程 Actuator。原始记录见 [x86-64](results/p11/x86_64/paired.txt)、[ARM64](results/p11/aarch64/paired.txt) 和 [RV64](results/p11/riscv64/paired.txt)。

| 同路径增量范围 | text | data | bss | 链接跨度 |
| --- | ---: | ---: | ---: | ---: |
| x86-64 | −88 至 +80 | 0 | 0 至 +64 | 0 至 +64 |
| ARM64 | −200 至 +48 | 0 | −8 至 0 | −216 至 +48 |
| RV64 | −16 至 +16 | 0 | 0 | −16 至 +16 |

例如 x86-64 基础镜像与历史归档相比 text 增加 304 B，同路径只增加 8 B，链接跨度不变。12 组同路径数据只支持对这些配置的判断。段大小受链接布局及代码生成影响，不能将所有差值归因于某个抽象。固定预留为 4 MiB 任务栈与 1 MiB 堆，链接预算为 8 MiB。实验没有测量活动栈或硬件实时性。

### 阶段边界

P11 只开放内置构件和已支持的参数组合。任务数与队列容量固定为 8，两个可选时间片为 1 和 3 tick。普通应用仍处于同一内核地址空间。P12 才开放外部应用和自定义构件，P13 验证完全基于公开文档的外部开发流程。

## 2026-12-20 · P8–P10 调度事件、执行模型与分配算法

沿用 P6–P7 工作树和 6e325485b 的原版 OSTD、OSDK。按用户给出的 P8–P10 定义验收。参考本地 Tinkertoy C++ 检出版本 [Scheduler 48a2c5c](https://github.com/0xTinkertoy/Scheduler/tree/48a2c5c9d7328bba79aa104183d5db4115b0ddd4)、[Execution 2dc5bc9](https://github.com/0xTinkertoy/Execution/tree/2dc5bc9237c0d7d604a450102aecb17145abca49) 和 [MemoryAllocator 2664a7b](https://github.com/0xTinkertoy/MemoryAllocator/tree/2664a7b570438a4bdbeeccda1c68a44a30f7681f)。本轮检验同一上层内核能否替换策略、执行方式和内存算法，并维持可观测行为。未把新增功能归为原版 OSTD 的安全保证。

### P8 调度事件构件、多优先级队列、动态优先级与时间片

- 原版 Scheduler 的 PolicyMaker 按优先级创建层内策略，PrioritizedMultiQueue 管理各层队列，EventHandler 分别参与调度。IoT 内核沿用已有 Spawn、Wake、Tick 请求接口，新增 [Routes](src/levels.rs) 对 Yield、Wait、Exit、Tick 的后继选择。wait-oldest 将阻塞交接改为选择最早就绪任务，其他交接保留分级选择。时间片由 [Quantum](src/quantum.rs) 处理。宿主测试分别置换处理函数。
- [levels](src/scheduler.rs) 支持 0–255 级。8 个任务最多使用 8 个活跃层。每层一个 u8 成员掩码，位号指向同一份就绪票据快照。保留非空层策略、丢弃空层，重建成本至多 O(N²)，以小规模有界扫描换取锁内无堆分配。levels 在同级采用 FIFO，parity 在奇数级选择最后就绪者。后者用来检验层内顺序可替换，持续到达时可能导致旧任务饥饿。
- 当前任务可调整自身优先级，其他任务需提交有效就绪票据。更改后在下一次调度时体现，未提供任意外部任务句柄。探针创建三个任务，优先级分别为 3、3、2，将第三个提高到 255，根任务从 0 改到 1 再恢复。两种层内顺序分别得到 312 和 321，退出后用旧票据修改必须失败。仍保留原迁移容量不足回滚验证。
- slice 与 quantum3 分别使用 1、3 个有竞争的 tick。竞争消失及任务派发重置计数器。内核验证发生抢占请求，精确到期序列由宿主测试核对。时间片目前与 FIFO 配套，仍拒绝与优先级抢占同时启用。

### P9 事件和线程执行模型

参考 TableBasedEventController、SyscallSendEvent 和 EventHandlerReturn。[Registry](src/registry.rs) 对注册、替换、撤销和调用分别检查，替换可拿回旧函数且不重置设备状态。每次启动在发布 READY 前安装临时处理函数、调用并检查返回值、撤销、恢复原函数，随后回放实际业务。

[Monitor 和 Actuator](src/events.rs)可以选择内联事件循环或 thread-events。后者将相同表与状态移入独立 OSTD 线程，根任务负责读串口、通知排序与结果回送，工作线程通过单槽信箱执行处理函数。处理函数不跨锁运行，处理完当前请求后才取下一个请求。两种执行方式共用同一协议和设备状态机。处理函数替换只能在所有者控制的事件边界进行。没有开放来自网络的处理函数安装接口，也未复刻共享用户栈跳板。

### P10 内存分配算法构件化

| 范围 | 构件和接口 | 取舍 |
| --- | --- | --- |
| 网关帧池 | [Scan、Fit](crates/components/src/lib.rs)在 256 B 池中按 16 B 粒度选择正向首次适配、反向首次适配、最佳适配或最差适配 | 仅提供地址建议。内核复核布局、代次和占用位。相同长度的空闲区优先低地址。 |
| 网关伙伴池 | [buddy](src/buddy.rs) 按 16–256 B 五阶分裂和合并，以 31 个节点的位图表示最大空闲子树 | 先选最小可行阶，再选同阶低地址。实际保留大小按长度与对齐向上取二次幂。只向调用者借出请求范围，底层池负责所有权与清零。 |
| 全局堆 | [heap-pages、heap-slab、dense](src/heap.rs) 复用 OSTD 槽位和帧接口。dense 在 16、64、256、1024、2048 B 间补入 32、128、512 B | 更细分级可减少单次舍入，但不同尺寸的半满页也可能使峰值上升。未改变 OSTD 的物理帧分配器。 |

网关主业务始终使用 32 B 帧，单凭协议通过不能说明哪种放置策略更适合碎片化负载。因此[专项测试](tests/policies.rs)将全部 65,536 种占用位图和 6 种布局逐一配对，独立枚举可行偏移并比较四种放置算法。伙伴池另测交错释放产生的碎片、跨池回收、合并后整池申请与清零，并覆盖 1–256 B 的每种长度及 6 个对齐值。分级索引按四个边界优先级枚举长度 0–8 的全部 87,381 个有序输入，分别与正向和反向选择参考结果核对。

### 联合验收与测量

[36 组逐架构核验](results/p810/accept.txt)对照了预期功能集合、实际运行标记、堆平衡、链接跨度及拒绝原因。每端 24 个 Actuator、10 个 Gateway 和 2 个 Monitor 正例通过，另有 6 组编译拒绝，覆盖缺失事件角色、重复退出选择、重复放置方案和全局堆冲突。详细清单见 [x86-64](results/p810/x86_64/composed/sizes.txt)、[ARM64](results/p810/aarch64/composed/sizes.txt)、[RV64](results/p810/riscv64/composed/sizes.txt)。安全前提见[台账 S19–S21](OSTD_INVARIANTS.md)。

| 同一测量口径 | x86-64 | ARM64 | RV64 |
| --- | ---: | ---: | ---: |
| 36 组最大链接跨度，B | 3,075,616 | 1,645,488 | 1,457,272 |
| 36 组最小预算余量，B | 70,112 | 1,500,240 | 1,688,456 |
| 五档 Slab 内联改为工作线程的跨度增量，B | 12,320 | 6,200 | 5,152 |
| 五档改八档 Slab 的跨度增量，B | 49,392 | 42,160 | 32,160 |
| 逐页 / 五档 / 八档的堆探针峰值，页 | 74 / 11 / 14 | 68 / 9 / 11 | 72 / 9 / 11 |

每端联合镜像中跨度最大的都是 gateway-buddy-dense。预算为 8 MiB 减去链接跨度、8 个 128 页栈与 1 MiB 堆。后三行固定 Actuator 与 levels，替换堆时固定内联执行。链接跨度包含填充，工作线程额外的 128 页栈已在预算中统一预留，不能把表中代码与数据跨度增量当作线程的全部内存成本。

堆峰值来自启动后相同的分配与回收探针，发生在业务工作线程创建之前。八档在本负载下的峰值高于五档。尺寸更细可以少浪费单个槽的空间，却可能同时占用更多尺寸类的页。当前数据未分解到每个尺寸类，不能判定升高的唯一原因。保留 heap-slab 的五档配方，dense 显式选用。未启用自定义堆时仍沿用 OSDK 默认堆。

原有回归每端 43 次正例启动，叠加新矩阵共 79 次，三端合计 237 次，未计入排错复跑。六份 UDP 抓包独立核对通过。按既有规则核对并合并首包重发后，两种策略各 145 条应答一致。每端 13 轮混合回放各有 8,424 条记录，其中 7,800 条成功、624 条仅在突发阶段返回忙。按阶段、轮次、序号和类型逐项比较，三平台的状态没有差异。参见[ARM64 对照](results/p810/compare.txt)和 [RV64 对照](results/p810/riscv64.txt)。原有 26 个基础配置中最小预算余量分别为 62,144、1,494,792、1,684,328 B。

### 故障定位与证据边界

- 伙伴池的初版 bytes 接口没有把借用期与 Block 绑定，rustc 报 E0621。修正为同时借用池和凭证。调度事件配置开发期间，重复构建的源码发生变化，校验检测到镜像摘要不同。固定内核源码后，各端重新执行构建和哈希校验，未放宽检查。
- 共享虚拟机高负载下，ARM64 的 [工作线程逐页堆](results/p810/timeout.txt)及[内联逐页堆](results/p810/timeout2.txt)在 90 秒内未到达 READY，[基础网关](results/p810/arm-initial.txt)也出现同类超时。前一镜像在[原时钟复跑](results/p810/retryarm.txt)和[指令计时对照](results/p810/sim.txt)均通过。日志中等待者开始执行的 tick 与到达 tick 有时相差很大，但不足以证明唯一根因。
- ARM64 的正式组合回放与基础运行阶段均从首组重跑，启用 QEMU `-icount shift=2,sleep=off`，保留原超时和业务断言。设置 IOT_ARM_ICOUNT=1 可复测，组合验收脚本对 ARM64 默认启用，设置为 0 可使用原时钟。该模式改变虚拟时间推进方式，只支持功能、协议与状态验证。不能据此比较各架构的实时性能，也不能宣称高负载原时钟超时已根治。
- 第二次复核时宿主一分钟平均负载为 3.35。在相同虚拟机关闭指令计时，用已构建的三个 ARM64 镜像分别重放两组 Actuator 和 1,000 条有序网关请求，[全部通过](results/p810/arm-retest.txt)。这次复核没有替代正式矩阵。ARM64 的 regression.txt 保留首轮失败与随后复测的连续记录，pre 目录保留正式指令计时回放。

### 组合实验设计与验收入口

主矩阵固定 Actuator 的输入，做 4 × 2 × 3 全因子实验。调度取 levels、parity、slice、quantum3，执行取内联或单独工作线程，堆取逐页、五档 Slab、八档 Slab。每组检查未知事件、超限、重复干湿通知和 65 次事件处理的栈地址稳定性。分开测量 Gateway 的 5 种网关池算法 × 2 种 Slab 堆，另有 2 个 Monitor 配置，覆盖采样通知和工作线程组合。Monitor 的两组同时改变等待交接策略，不用于估算单个构件成本。每端共 36 个联合镜像。全因子范围限定在上述子矩阵，并不声称穷举全部 Cargo 功能开关。

[完整回归](cross.sh)先跑 P1–P7 的镜像、拒绝测试、依赖审计、链路与混合负载。再用对应启动锁执行[组合验收](acceptance.sh)，使用[相同业务回放](tests/replay.py)检查输入与结果。三个平台各用独立构建目录，以下命令在各自的 iot-os 中运行。

```bash
arch=riscv64   # 或 aarch64、x86_64
bash cross.sh "$arch"
bash acceptance.sh "$arch"
```

本轮为并行执行，每端给组合实验单独准备同源目录，用已有 OSDK 和同版本启动锁构建。核对 [LF 输入摘要](results/p810/inputs.sha256)、每端的依赖锁、镜像链接预算和 UART 原始记录。宿主测试在 x86-64 开发容器内运行。目标平台均为 QEMU 单核、512 MiB，任务栈配置 128 页。未上实板，未验证多核、截止期、用户态隔离或外部强制终止。

```bash
r=results/p810
python3 tests/accept.py "$r"
python3 tests/cross.py "$r/x86_64" "$r/aarch64"
python3 tests/cross.py "$r/x86_64" "$r/riscv64"
for arch in x86_64 aarch64 riscv64; do
    python3 tests/capture.py "$r/$arch/net"
    for group in matrix matrix/whole matrix/second matrix/third; do
        python3 tests/summarize.py "$r/$arch/$group" | diff - "$r/$arch/$group/summary.txt"
    done
done
```

## 2026-12-20 · P6 任务生命周期、P7 服务派发与 RV64

基于 P5 的 6e325485b。目标是把创建任务与派发服务时的共同行为从调用点提取出来，在保持 OSTD、OSDK 和应用依赖边界不变的条件下，检验不同构件组合能否共享同一执行路径。新增 RV64 作为第三个验证目标。

### P6 任务控制块与生命周期

| 装配点 | 实现与取舍 |
| --- | --- |
| 任务控制块 | [Record<A, X>](src/recipe.rs) 持有槽号、类型化属性与可选扩展。当前属性为 Ranked，扩展可为空或派发计数器。通过 TaskOptions::data 附着在 Task 上。[调度器](src/scheduler.rs)读取属性。寄存器、栈和切换仍归 OSTD，队列继续用 Ticket 识别有效候选。 |
| 控制器 | [Controller](src/lifecycle.rs) 将初始化产生的守卫与一次性入口绑定。[创建服务](src/services.rs)为根任务、顺序探针、IRQ 等待者、时间片探针、串口网关和混合负载创建任务。Slots 与队列共用 8 个任务的容量上限。 |
| 初始化器与终结器 | Chain 从左到右初始化，元组按相反顺序保存守卫。缺少属性时退还槽位，保留全部 u8 优先级。未启动即丢弃入口以及任务正常返回均触发 Drop。槽号可以重用，不授权跨代操作。未实现外部强制销毁或 panic 后清理。 |

根任务启动后，依次创建三名调度探针、两名迁移探针和一名等待者。等待者受定时器唤醒后返回。检查仅根任务仍活跃、六个守卫已终结，再注入缺少属性的创建请求，活跃数和终结数必须保持不变。这里统计的是上层入口生命周期。底层栈的实际释放时刻取决于 OSTD 退出路径与剩余引用。

### P7 通用派发与服务依赖

[Dispatcher](src/dispatch.rs) 将执行上下文、请求类型与服务号共同作为路由条件。Route 依赖 Routine 的实现，类型不满足时不能装配。服务号不匹配返回 Unmapped，不调用钩子。多个 Injector 按装配顺序进入，逆序退出。例程返回错误也执行后置注入器。

| 号 | 入口 | 上下文与验证 |
| --- | --- | --- |
| 1 | Create | Thread，要求 MayBlock。计数注入器记录创建尝试，含一次缺属性请求。错误地使用让出号请求创建时，计数保持 8。 |
| 2 | Yield | Thread，要求 MayBlock。所有主动让出点经此调用 OSTD。 |
| 3 | Decode | 仅串口 Gateway 装配。工作线程将已从共享池取出的帧交给应用解析，返回类型由例程约束。 |
| 256 | Tick | OSTD 定时器回调转入 Interrupt，更新 tick、发布到达时间并按条件唤醒等待者。 |

这是内核内部调用与时钟通知的映射。未增加用户态 syscall ABI、原始陷入向量或可动态装载代码。已有事件处理、UDP 协议及混合负载的采样回调仍保留专用路径。类型检查约束已装配的调用，受信任内核仍需正确选取上下文。具体边界见[安全台账 S16–S18](OSTD_INVARIANTS.md)。

### RV64 移植

- [riscv 方案](OSDK.toml)选用 riscv64imac-unknown-none-elf、QEMU 10.2.1 virt、rv64、TCG、单核、512 MiB、OpenSBI 和 vmm-direct。直接加载未剥离的 ELF，使用同一文件检查符号和链接预算。用 OSTD 原有定时器、任务、内存接口和 SBI 关机。
- 原版 RISC-V 串口对象只在 OSTD 内可见。[上层驱动](src/serial.rs)通过公开 IoMem 申请 0x10000000 起的 8 字节 NS16550A 窗口，轮询状态寄存器，保留固件初始化配置。未改变 OSTD 的早期日志输出。
- 从 QEMU 内存映射核对 [PCI 网卡](src/net/nic.rs) 的 00:01.0 配置页 0x30008000 和 I/O 窗口 0x03000300。与 ARM64 共用设备检查和 NE2000 收发代码。移除设备时要求[明确拒绝](results/p67/riscv64/net/absent.txt)，不能进入网关服务。

### 验证与资源

[专项测试](tests/services.rs)覆盖三级初始化链逐级失败、逆序终结、未发布即丢弃、槽位耗尽与复用、映射替换和例程返回错误。遍历 8 槽的 256 种占用状态，分别为两个映射遍历全部 65,536 个服务号。另有 4 项新增编译拒绝用例，覆盖重复消费入口、错误属性、缺少映射与事件上下文使用可阻塞例程。宿主测试运行于 x86-64 容器，目标内核验证由 QEMU 回放承担。

| 指标 | x86-64 | ARM64 | RV64 |
| --- | ---: | ---: | ---: |
| FIFO 基础镜像链接跨度，B | 3,049,544 | 1,617,584 | 1,430,592 |
| 26 种基础配置最大链接跨度，B | 3,083,640 | 1,650,680 | 1,461,408 |
| 8 MiB 预算最小余量，B | 62,088 | 1,495,048 | 1,684,320 |
| 逐页堆起始 / 峰值 / 结束，页 | 22 / 74 / 22 | 16 / 68 / 16 | 20 / 72 / 20 |
| Slab 起始 / 峰值 / 结束，页 | 6 / 11 / 6 | 4 / 9 / 4 | 4 / 9 / 4 |

相比 P5，FIFO 基础镜像链接跨度在 x86-64 增加 20,520 B，在 ARM64 增加 19,752 B。包含生命周期、服务、检查代码与链接填充，不能归因于单一构件。宿主布局测量中，空扩展控制块从 1 B 增至 2 B，计数扩展仍为 16 B。x86-64 最紧配置为 priority-gateway-combined，继续增加功能需要注意预算余量。该预算预留 8 个 128 页栈与 1 MiB 堆，未测量活动栈深度或实机驻留内存。

### 三平台回放结论

每端 37 种正例配置、43 次启动，合计 129 次。每份串口记录均包含一次 LIFE、ROUTE 和 DONE 标记。两个 PCI 平台还分别验证了无设备和误接 E1000 两种情况，均在进入服务前拒绝。参见 [ARM64 负例](results/p67/aarch64/net/rejection.txt)与 [RV64 错误设备记录](results/p67/riscv64/net/wrong-device.txt)。

- [x86-64 与 ARM64](results/p67/compare.txt)、[x86-64 与 RV64](results/p67/riscv64.txt)各比较了 28 次基础启动的归一化记录。六份网络抓包通过 ARP、IPv4 校验和与 UDP 载荷核查。x86-64 在地址解析期间多发了一次首包，校验重复答复后按相同序号合并。每种调度策略的 145 条请求和应答在三端逐条一致。
- 每端 13 轮混合负载，共 8,424 条计入 CSV 的请求。其中 7,800 条成功，624 条在突发阶段明确返回忙。空闲、常规混合和恢复阶段均无忙或超时。主矩阵每组突发中，共享队列接纳 0/24 条控制请求，预留队列接纳 24/24 条，代价是成功上报从 96/120 降到 72/120。总接纳量保持不变。
- 在 [x86-64](results/p67/x86_64/matrix/summary.txt)、[ARM64](results/p67/aarch64/matrix/summary.txt) 和 [RV64](results/p67/riscv64/matrix/summary.txt) 的主矩阵中，常规混合阶段 12 组配对的控制排队与往返 p99 本轮均下降。以 RV64 单工作线程 FIFO 为例，排队从 32 降至 5 tick，宿主 RTT 从 94.572 降至 31.968 ms。P5 曾出现 RTT 反向变化，不能用单次并行回放推断普遍收益或实板实时性。
- 启动依赖审查清单按目标平台分别为 75、50、58 项，含构建期依赖。未修改 OSTD 或 OSDK。清单规模不能直接换算成运行时 TCB。

### 复测与证据

使用与 P5 相同的开发容器、rustc 1.102.0-nightly（5f4effd57）、OSDK_LOCAL_DEV=1、128 页任务栈与离线依赖。准备三份同源子项目，各自在独立目录下执行对应的 [cross.sh](cross.sh)。本轮复用了预跑时的编译缓存，三端并行运行。x86-64 使用 KVM，另两端使用 TCG，未隔离宿主负载。各端运行记录保留首次专项测试，增加全量遍历后重新执行 tests/verify.py，最终记录以各端 pre/verification.txt 为准。两种 PCI 负例另行复测，见 net/rejection.txt。

```bash
# 分别在对应架构的 iot-os 目录下执行
bash cross.sh x86_64
bash cross.sh aarch64
bash cross.sh riscv64
```

[输入摘要](results/p67/inputs.sha256)按仓库根目录相对路径、LF 计算。保留[三平台原始记录](results/p67)，包含 UART、UDP 帧与抓包、请求级 CSV、启动依赖锁和预算表。下列命令在 iot-os 目录中复核已归档数据。

```bash
r=results/p67
python3 tests/cross.py "$r/x86_64" "$r/aarch64"
python3 tests/cross.py "$r/x86_64" "$r/riscv64"
for arch in x86_64 aarch64 riscv64; do
    python3 tests/capture.py "$r/$arch/net"
    for group in matrix matrix/whole matrix/second matrix/third; do
        python3 tests/summarize.py "$r/$arch/$group" | diff - "$r/$arch/$group/summary.txt"
    done
done
```

## 2026-12-20 · P5 ARM64 跨平台验证

### 目标与选择

基于 P4 提交 e74ff6e24。方案要求第二个已有 OSTD 后端复用上层内核，并回放相同业务输入。选择 ARM64，原因是原版 [PL011](../ostd/src/arch/arm/serial.rs) 与 COM1 都通过公开串口对象提供 send 和 recv，且 QEMU virt 能挂接 PCI 版 NE2000。当前 [RISC-V 早期串口](../ostd/src/arch/riscv/serial.rs) 为 crate 内部的 SBI 控制台，不能直接沿用该路径。本轮没有验证 RV64。

| 项目 | x86-64 | ARM64 |
| --- | --- | --- |
| 运行环境 | QEMU 10.2.1 Q35，KVM，host | QEMU 10.2.1 virt，TCG，Cortex-A72，GICv3，highmem=off |
| OSDK 目标 | x86_64-unknown-none | aarch64-unknown-none-softfloat |
| 启动与退出 | OVMF、GRUB、Multiboot2、ISO，退出码 33 | vmm-direct、原始内核镜像、设备树、PSCI，退出码 0 |
| 串口 | COM1 | PL011 |
| 网卡 | ISA NE2000，I/O 端口 0x300 | PCI RTL8029，00:01.0，通过 PCI I/O 窗口访问 |
| 物理设备验证 | 未进行 | 未进行 |

两端使用同一开发容器，rustc 1.102.0-nightly（5f4effd57），单 CPU，512 MiB，关闭增量构建与开发调试符号，每个任务栈配置 128 页。[平台选择](platform.sh)统一传递构建参数，[启动器](board.py)选择镜像格式、网卡和退出协议。独立构建目录避免 OSDK 复用同一暂存文件。平台对照允许不同启动镜像格式，使用 ELF 段和链接跨度比较资源。不能通过 KVM 与 TCG 的宿主耗时推断硬件性能。

### 适配和问题定位

- [OSDK 配置](OSDK.toml)增加 arm 方案，默认仍为 x86-64。ARM64 用未剥离 ELF 进行尺寸、符号和预算检查，用 qemu_bin 启动。保留相同 8 MiB 预算与少一字节的链接拒绝测试。宿主 Rust 单元测试与 ld 负例都在 x86-64 容器运行，目标 ELF 链接和 QEMU 回放覆盖各自架构。
- 相对 P4，IoT 内核 Rust 改动只在[网卡绑定](src/net/nic.rs)，按 Git 行统计增加 45 行、删除 2 行，包含注释和格式变化。两端共用 NE2000 控制逻辑、串口调用方、调度、堆、队列、应用、网络协议与混合负载。未引入 kernel/libos 和新的 Rust 依赖，原版 OSTD、OSDK 保持不变。
- 根据 QEMU 板级映射，ARM64 配置页为 0x3f008000，I/O 窗口从 0x3eff0300 开始。通过 OSTD IoMem 和 VmIoOnce 访问，检查标识 10ec:8029、BAR 类型和写回值，只启用 I/O 解码。无网卡时原先会因标识不匹配而[触发断言](results/p5/aarch64/net/before.txt)。现于写配置前报告错误并关机。[负例](tests/no_nic.py)要求[拒绝记录](results/p5/aarch64/net/absent.txt)、无 panic、未进入服务。PSCI 关机没有业务成功码，所有正常回放还须核对结束标记及业务结果。
- [安全台账](OSTD_INVARIANTS.md)新增 S15、IoT-Inv.16。ARM64 原版 PL011 初始化仍有地址预留的 FIXME，应用依赖限制和设备凭证不构成对其他内核代码的物理地址隔离。PCI 绑定依赖固定拓扑，没有验证替换硬件、设备热插拔、DMA 或多核。

### 完整回归与功能差异

每端共构建 37 种正例镜像，执行 43 次启动。26 种基础镜像启动 28 次，覆盖调度迁移、应用联动、队列存储、全局堆、锁定依赖、链接预算和错误配置。P3 两种 UDP 镜像各启动一次。P4 主矩阵 8 次，关闭分段让出的对照 1 次，额外配对复测 4 次。另有 ARM64 缺网卡负例 1 次。两端共 86 次正例和 1 次负例。修复缺网卡行为后重新运行了受影响的全部 ARM64 网络与混合负载用例。探索性试跑未计入。

- [跨平台核对表](results/p5/compare.txt)匹配 28 组串口功能标记，比较顺序、策略切换、IRQ 是否早于显式让出、池回收、工作计数和测量段堆操作。事件、采样、时间片请求仅匹配标记，时钟读数与启动存量单独保留。基础回归详见 [x86-64](results/p5/x86_64/check.txt) 和 [ARM64](results/p5/aarch64/check.txt)。
- P3 两种配置分别核验 ARP、IP/UDP 校验和和逐帧载荷。每组 x86-64 收发 146/138 条 UDP 数据报，ARM64 为 145/137。x86-64 首包额外重试一次，去除这条相同请求与相同应答后，两种配置各 145 项均一致。各端保留了[串口与抓包验证记录](results/p5/aarch64/net.txt)和[对应的 x86-64 记录](results/p5/x86_64/net.txt)。
- P4 每端 13 × 648 = 8,424 条测量请求。发送端按相同阶段、波次、序号和类别生成值。每次启动在本端核对成功应答值、拒绝和任务计数。跨端逐条比对状态，差异为 0。突发阶段两端均复现共享队列拒绝 24 条控制、分队列接纳全部 24 条控制并额外拒绝 24 条上报。

### 资源与可信依赖

| 同配置指标 | x86-64 | ARM64 |
| --- | ---: | ---: |
| FIFO 基础镜像链接跨度，B | 3,029,024 | 1,597,832 |
| 26 个基础镜像最大链接跨度，B | 3,063,104 | 1,630,168 |
| 8 MiB 预算下最小余量，B | 82,624 | 1,515,560 |
| 逐页堆起始 / 峰值 / 结束，页 | 21 / 73 / 21 | 15 / 67 / 15 |
| Slab 起始 / 峰值 / 结束，页 | 6 / 11 / 6 | 4 / 9 / 4 |
| 启动包装层依赖审查清单，包版本数 | 75 | 50 |

预算包含 4 MiB 栈和 1 MiB 堆预留。见 [x86-64 链接预算](results/p5/x86_64/pre/budget.txt)、[ARM64 链接预算](results/p5/aarch64/pre/budget.txt)。堆测量前分别有 25 和 17 次分配，测量段都是 154 次分配、154 次释放。按 4 KiB 页扣除各自启动存量，逐页配置峰值增量均为 52 页，Slab 均为 5 页。不能把 ARM64 较低的启动存量归因于分配策略。

[依赖清单 x86-64](results/p5/x86_64/pre/trusted.tsv)和[依赖清单 ARM64](results/p5/aarch64/pre/trusted.tsv)按目标平台过滤启动包装层图，去除通往 aster-iot 的边，保留构建工具与过程宏。按包名与版本有 49 项相同。ARM64 独有 fdt，x86-64 独有 26 项，包括 ACPI、Multiboot2、CPUID 和 x86 架构库。清单用于确定审查范围，不能折算为运行时 TCB 代码量或证明哪一端更安全。

### 混合负载与 H3 复核

[本轮 x86-64](results/p5/x86_64/matrix/summary.txt)与[本轮 ARM64](results/p5/aarch64/matrix/summary.txt)分别取主矩阵的 mixed 阶段。每个单元格由共享 FIFO 指向分队列。每组完成 100 条控制与 300 条上报，无 busy 和超时。

| 调度及工作线程 | x86-64 排队 p99，tick | x86-64 控制 RTT p99，ms | ARM64 排队 p99，tick | ARM64 控制 RTT p99，ms |
| --- | ---: | ---: | ---: | ---: |
| FIFO 1 | 34 → 6 | 108.635 → 72.845 | 73 → 17 | 92.675 → 35.241 |
| FIFO 2 | 31 → 6 | 99.911 → 124.484 | 91 → 12 | 125.785 → 31.898 |
| 优先级 1 | 34 → 13 | 92.809 → 147.372 | 90 → 9 | 104.149 → 31.326 |
| 优先级 2 | 34 → 5 | 113.465 → 49.132 | 73 → 14 | 97.254 → 34.317 |

**收窄 P4 结论。** 两端八组配对的客体排队 p99 均下降。宿主控制 RTT p99 有六组下降，x86-64 两组反而上升。H3 的端到端改善在本轮没有普遍复现。排队统计从客体解析后开始、取出工作项时停止，宿主 RTT 还覆盖入队前等待、执行、回包和宿主调度。测试期间两个平台和部分回归任务并行，未隔离这些耗时，不能把反转单独归因于架构、调度器或网卡。仍需在固定宿主负载下分别测量各段。

### 复测与归档

在匹配的容器中准备两份相同源码，分别进入各自的 iot-os 目录。每次只在对应目录运行一条命令。构建前应确保 OSDK 能找到匹配的本地 OSTD 和已缓存依赖。

```bash
# x86-64
bash cross.sh x86_64
# ARM64
bash cross.sh aarch64
```

[完整入口](cross.sh)按序调用基础回归、网络与混合负载测试。本轮为缩短等待时间，基础镜像构建和配置拒绝检查完成后，使用已复制的基础镜像运行 QEMU，同时构建后续网络配置。宿主脚本仍用同一单 CPU 和内存设置。表中数据限于本轮环境。

仅复核现有归档时，在 iot-os 运行以下命令。可对照[输入摘要](results/p5/inputs.sha256)，其中路径相对仓库根目录，按 LF 计算。ARM64 构建临时目录名 rv-os 来自初始候选名称，实际构建目标以 aarch64-unknown-none-softfloat、AArch64 ELF 和 QEMU 参数为准。

```bash
python3 tests/cross.py results/p5/x86_64 results/p5/aarch64
for arch in x86_64 aarch64; do
    python3 tests/capture.py "results/p5/$arch/net"
    for variant in matrix matrix/whole matrix/second matrix/third; do
        python3 tests/summarize.py "results/p5/$arch/$variant"
    done
done
```

## 2026-12-20 · P4 边缘混合负载

### 问题和设计

P3 验证了报文收发，但串口翻译与 UDP 网关采用不同的工作模型，无法据此推断慢上报对控制的影响。P4 检验方案中的 H3，在同一网络路径、总容量、工作线程数和输入下，分队列能否降低控制 p99，改善是否依赖丢弃更多上报。

[混合网关](src/net/mixed.rs)复用 P3 的 NE2000、ARP 和 IPv4 UDP 接口。Cargo 特性 mixed 选择版本 2 协议、Slab 堆和计数探针。未开启 mixed 时原 P3 版本 1 保持原有语义。按需叠加 priority、dual、reserved、segmented。未修改 OSTD 和 OSDK。

- **周期采样**　每 5 个 1 kHz tick 发布一次采样。独立任务按 20、60 交替模拟干湿读数，运行原 Monitor 和 Actuator。存在未处理触发时保留最早的时间戳，其余触发合并计数。采样任务等级 9，工作线程等级 1，接收任务等级 0。FIFO 不使用等级排序。
- **控制与批量上报**　请求仍为 12 B，版本改为 2。操作 4 写入水源状态 0 或 1。操作 3 携带 4 个 0–100 的读数，返回总和，按两段各等待一个 tick 边界模拟同步慢上报。segmented 在每段结束显式让出。该模型模拟处理占用，没有连接云服务，等待 tick 边界不等于执行固定数量的指令。宿主收到的实际应答走 UDP。
- **顺序与结果**　两类分别维护最后准入的非零 u32 序号。已准入的序号不可重复使用，过旧或重复返回 1，满队列返回 2，不推进水位。成功返回 0。16 B 应答的第 10–11 字节存放从解析后到出队的 tick 数，第 12–15 字节存放计算结果，偏移从零起算。支持多工作线程乱序完成。此版本没有 P3 的末条应答缓存。
- **背压**　[准入构件](src/net/admission.rs)共用一个 8 槽数组。共享 FIFO 按到达次序接收和派发。分队列让上报最多占 6 槽，控制可以使用任一空槽，派发时先取最早的控制，再取上报。两类各自保持 FIFO。此对照同时改变了准入与派发，不能把全部效果归因于保留容量。
- **执行**　接收任务从首项入队起合并 4 个 tick，每轮最多读 16 帧。一次发布一个批次，1 或 2 个真实 OSTD 工作线程竞争取走工作项并直接发送应答。接收任务在整个批次排空后继续轮询。控制优先只作用于已接收的队列，不能抢占已经开始的慢请求或处理仍滞留在网卡中的报文。

### 实验方法

x86-64 QEMU/KVM，单核，512 MiB，每次启动独立运行。主矩阵为 FIFO / 优先级 × 1 / 2 个工作线程 × 共享 / 分队列，统一开启分段让出。另测 FIFO 单线程共享队列关闭让出，并用同一对 FIFO 单线程镜像再跑两轮，第二轮逆序。原有 P3 另跑两种网络镜像，不将其不同协议的 RTT 混入比较。

[宿主脚本](tests/mixed.py)先完成地址解析和重复请求检查。每波发完后收齐应答再发下一波。周期采样始终运行，空载仅指没有慢上报。各阶段输入次序如下。

| 阶段 | 波数 | 每波请求顺序 | 每镜像请求数 |
| --- | ---: | --- | ---: |
| idle | 50 | 2 控制 | 100 |
| mixed | 50 | 6 上报、2 控制 | 400 |
| burst | 12 | 10 上报、2 控制 | 144 |
| recover | 2 | 2 控制 | 4 |

[统计程序](tests/summarize.py)按阶段和类别分开统计。使用宿主 monotonic_ns 从发送前到收到对应应答计算 RTT。成功请求按最近秩取 p50、p99 与最大值，样本为空记为缺失。吞吐为该类成功数除以阶段首发到末收的总秒数。超时阈值为单次接收等待 3 秒，超时直接判本次测试失败。busy 计入拒绝，不计入成功或网络丢包。每个混合阶段只有 100 个控制样本，p99 是第 99 个顺序统计量。客体排队时间不包含解析前等待和发送开销。采样滞后按客体 tick 计，直方图末桶包含所有至少 64 tick 的值，最大值单独记录。

### 主矩阵结果

[完整统计](results/mixed/summary.txt)列出每个阶段的样本数、吞吐、超时、p50、p99、最大值和排队时间。[运行记录](results/mixed/matrix.txt)保留客体计数。下表每行依次为共享 FIFO → 分队列，时延单位为 ms，排队时间单位为客体 tick。

| 任务调度与线程 | 空载控制 p99 | 混合控制 p99 | 混合控制排队 p99 | 混合上报 p99 | 混合上报成功数/秒 |
| --- | ---: | ---: | ---: | ---: | ---: |
| FIFO 1 | 55.31 → 19.98 | 201.87 → 54.81 | 37 → 5 | 159.17 → 91.14 | 54.45 → 75.49 |
| FIFO 2 | 57.80 → 79.02 | 222.87 → 146.83 | 36 → 6 | 221.80 → 255.00 | 32.22 → 30.02 |
| 优先级 1 | 66.22 → 52.47 | 216.69 → 130.19 | 35 → 5 | 183.47 → 199.47 | 46.21 → 57.30 |
| 优先级 2 | 55.19 → 76.07 | 220.11 → 78.81 | 32 → 5 | 214.70 → 169.22 | 37.51 → 60.95 |

**H3 在当前混合阶段得到支持。** 每组均完成 100 个控制请求与 300 个上报请求，零拒绝、零超时。每波恰好能容纳全部请求，此时预留槽位不改变准入结果。控制请求无需在 6 条慢上报之后等待，客体排队 p99 从 32–37 tick 降到 5–6 tick。两组上报 p99 变差，增加线程也没有稳定提高吞吐。空载基线波动明显，不能把宿主毫秒差值全部归因于策略，也不能推出一般工作负载下的最优线程数。

**过载时有明确的取舍。** 主矩阵每组有 120 个上报和 24 个控制。共享队列完成 96 个上报，24 个控制全部收到 busy。分队列完成 72 个上报和全部 24 个控制。两组均返回 48 个 busy，成功总量相同。共享队列没有成功控制样本，因此没有可比的过载控制 p99。最后 4 个恢复请求均完成。结论依赖先上报、后控制的到达次序及当前合并窗口。

**资源口径。** 每个工作项为 64 B，队列对象含元数据共 592 B，峰值均为 8 项。Slab 计数从创建采样任务前重置，主矩阵起始、结束、峰值均为 7 个 4 KiB 页。28 KiB 是全局堆持有页量，包含启动存量，不含任务栈、网卡 RAM、静态队列及其他帧用户。第二个工作线程会额外配置一个 128 页的内核栈，不能由堆计数推断总内存不变。[开发镜像](results/mixed/sizes.txt)含探针，同调度和线程数下使用分队列增加 1,288–1,376 B text，data、bss 不变。

### 复测、采样进度和安全约束

FIFO 单线程前三轮的混合控制 p99 依次为 201.874 → 54.811 ms、[289.105 → 226.665 ms](results/mixed/second/summary.txt)、[277.625 → 150.581 ms](results/mixed/third/summary.txt)。对应的客体排队 p99 为 37 → 5、35 → 5、33 → 5 tick。调换顺序后效果方向一致，绝对值随宿主负载明显变化。其余组合仅运行一轮。当前证据支持有界批次内的优先派发，尚不足以给出硬实时承诺。

[整段执行对照](results/mixed/whole/summary.txt)中，FIFO 单线程共享队列完成 261 次周期采样，506 个触发被合并，占已统计触发的 66.0%。分段让出后三轮分别合并 254/812、230/778、217/749，约 29%–31%。采样滞后中位数从 5 降到 1 tick，p99 从 34 变为 38、32、33 tick。分段让出缓解采样任务长期得不到执行的问题，仍会合并触发，p99 也没有稳定下降。计数覆盖整个测试窗口，包括预热和波间空隙。若要求每次采样都保留，需要另行验证负载上限和采样缓冲策略。

[准入测试](tests/admission.rs)分别枚举两种策略的 4,096 种十二项输入，与独立模型比较准入、派发、排空和复用。另复跑[调度组合](results/mixed/comb.txt)、[依赖边界](results/mixed/bounds.txt)和 [P3 双镜像及抓包](results/mixed/p3.txt)。本轮归档 13 次混合负载启动、8,424 个测量请求和 2 次 P3 回归启动，未重跑全部历史串口矩阵。安全台账沿用 S1–S7、S11–S13，新增 [S14、IoT-Inv.14 与 IoT-Inv.15](OSTD_INVARIANTS.md)，明确每类准入顺序、工作项所有权、批次结束条件和时钟触发合并。

### P4 复测命令

在 Asterinas 容器内进入 iot-os。此次使用 check.sh 中的 OSDK 构建、引导锁初始化和依赖审计步骤。以下命令第一步会额外执行完整历史矩阵。已有同一源码和工具链生成的 target/pre/boot.lock 时可从第二步开始。

```bash
bash check.sh target/pre
bash mixed.sh target/matrix target/pre
bash net.sh target/udp target/pre
python3 tests/capture.py target/udp
bash mixed_extra.sh target/matrix target/pre
```

仅复核[归档输入](results/mixed/inputs.sha256)对应的结果时，可在 iot-os 运行以下命令，无需启动 QEMU。原始 CSV 记录发送和接收时间戳、操作类别、应答状态与排队 tick。UART 文件记录采样直方图、队列与堆页峰值。

```bash
for d in results/mixed results/mixed/second results/mixed/third results/mixed/whole; do
    python3 tests/summarize.py "$d"
done
python3 tests/capture.py results/mixed
```

## 2026-12-20 · P3 虚拟网卡与 UDP 网关

### 目标和实现取舍

要验证网关在报文边界、重复请求和有限队列的约束下能否保持控制状态一致。串口能提供可靠的字节流测试，却无法检验网络层地址、校验和、乱序及应答丢失。本轮保留全部串口配方，新增独立 `udp` 网关角色。它和串口 gateway、monitor、actuator 角色互斥。

宿主在 Docker 内运行 Python UDP 套接字，向 QEMU 回环端口发包。QEMU user 网络转发到 10.0.2.15 的 UDP 10086 端口。网关经 NE2000、ARP、IPv4、UDP 收到请求，将采样或控制事件交给已有 [Monitor 和 Actuator](crates/apps/src/lib.rs)，按源端口发回应答。串口只提供诊断和本地退出，不承载业务。当前路径模拟传感器和执行器在网关上的业务状态，未连接物理阀门。

- [设备](src/net/nic.rs)使用 x86-64 QEMU 的 ISA NE2000 和原版 OSTD 安全端口接口。轮询收发，关闭网卡中断，无需为设备映射客体内存。选择这条路径是为了独立验证网络语义，代价是逐字节 I/O 和空闲轮询开销。它不代表现代网卡的吞吐率。
- [协议](src/net/wire.rs)只处理本机 ARP 请求和静态 IPv4 单播 UDP，限定宿主 10.0.2.2。拒绝 IP 选项、分片、长度不一致、错误 IPv4 校验和及非零但错误的 UDP 校验和。允许 IPv4 UDP 不附校验和，发出应答时计算校验和。无 DHCP、路由、分片重组或通用套接字层。
- [队列](src/net/mod.rs)每轮最多读取 16 帧。使用 1,514 B 接收缓冲区和 4 个固定槽，每槽仅保留 42 B 报头和 12 B 请求，合计 216 B。首项入队后等待 10 个 tick 再按序处理，给突发测试留下明确的合并窗口。窗口并非时延上界。满队列直接回复 busy，避免覆盖已经接收的控制请求。队列在任务栈内，与串口网关的 256 B 报文池分开。
- [会话](src/net/service.rs)每次启动维护一个有序控制端。只接受大于最后执行序号的新请求。最后一个请求逐字节重发时返回原应答，同号异值或更旧请求拒绝，busy 不推进序号。允许跳号，不支持回绕、重启后去重、多端隔离或身份认证。若要重试 busy 或超时的旧命令，应先重试再提交更大的序号。
- 沿用 S1、S2、S7、S8，新增 [S13、IoT-Inv.12 和 IoT-Inv.13](OSTD_INVARIANTS.md)。设备位占用、端口取得、协议检查和业务状态分别核对。无需在 OSTD 增加网络授权机制。安全边界仍依赖可信的内核配方和依赖审计。

### 线格式

多字节整数均为网络字节序。12 B 请求依次包含 ASCII IO、版本 1、操作码、非零 u32 序号、u32 值。操作 3 表示湿度 0–100，操作 4 表示水源状态 0 或 1。16 B 应答复制前 8 B，随后为 u8 状态、u8 事件、u16 执行结果、u32 累计执行数。状态 0 表示已处理或重放，1 表示过旧或冲突，2 表示队满。事件 5 和 6 表示干、湿。结果 7 表示关闭已激活阀门，8 表示缺水。格式不合法时不回复。

### 复测

在匹配的容器内进入 iot-os，先运行原有回归，随后使用相同 OSDK、引导依赖锁和链接预算测试网络镜像。

```bash
bash check.sh target/pre
bash net.sh target/net target/pre
python3 tests/capture.py target/net
```

[网络脚本](net.sh)先运行[帧测试](tests/wire.rs)与[会话测试](tests/session.rs)，再分别构建 FIFO 默认堆镜像、优先级调度 + Ring + 缓存轮转 Slab 镜像。两组均为单核、512 MiB、相同虚拟网卡、相同合并窗口和输入序列。默认 OSDK.toml 保持网卡关闭，网卡参数由[回放脚本](tests/udp.py)显式传入。

### 首包超时定位

最初只发送一次序号 1，等待 5 秒后超时。网关报告 rx=1、应用执行数为零。[冷启动抓包](results/udp/cold-start.pcap)只有 ARP 查询与应答，网卡未收到 IPv4。再次发送后，[复测](results/udp/retry.txt)观察到首包与重试副本都到达。问题发生在 QEMU 用户网络首次解析地址的阶段。现有证据无法定位到转发库内部的具体函数。

宿主首包以 0.5 秒为等待窗口，最多尝试三次。保留相同序号和内容，另外模拟丢失一次有效应答，验证延迟副本和重试都重放相同结果。无效输入的超时测试独立进行，8 条错误报文不应收到回复。网络实验只适用于隔离测试网段，未实现跨重启的可靠传输。

### P3 验收结果

[两组网络回放](results/udp/run.txt)均通过。单独用 [capture.py](tests/capture.py) 核对 [FIFO 抓包](results/udp/fifo-udp.pcap)和[优先级抓包](results/udp/priority-udp.pcap)，检查 ARP、IPv4 与 UDP 校验和、端口、双向载荷及出现次数。[FIFO 逐帧记录](results/udp/fifo-udp.frames)与[优先级逐帧记录](results/udp/priority-udp.frames)按发送请求配对后完全一致，文件中每行为请求与应答的十六进制内容或超时标记，线上的实际到达顺序以抓包为准。

| 每个镜像的检查项 | 结果 |
| --- | --- |
| 正常联动 | 低湿触发干燥事件，高湿关闭已启动的阀门，缺水控制后再次低湿返回 8 |
| 超时与重复 | 首次等待超时一次，接收两个重复副本，首次业务操作仅执行一次 |
| 乱序与冲突 | 拒绝 2 次，后续序号正常处理 |
| 畸形输入 | 8 个无应答，随后序号 5 成功 |
| 突发和恢复 | 8 批各 16 个采样，32 个进入处理，96 个明确返回 busy。队列峰值 4，随后序号 134 成功 |
| 收发总数 | 146 个 UDP 请求，138 个 UDP 应答，另有一对 ARP。应用执行 38 次，发送失败计数 0 |

两组均满足 38 次执行 + 2 次重放 + 2 次拒绝 + 96 次 busy = 138 次应答。busy 是过载反馈，不能计作业务成功。此处人为设置了批处理窗口，队满比例受宿主节奏影响，不作为吞吐率或生产配置建议。

[同批串口镜像](results/udp/sizes.txt)与 UDP 镜像的静态对照如下，单位为字节。

| 镜像 | text | data | bss | 相对同配置串口网关的 text 差值 |
| --- | ---: | ---: | ---: | ---: |
| fifo-gateway | 2,744,114 | 15,321 | 283,984 | 基线 |
| fifo-udp | 2,752,902 | 14,841 | 282,880 | +8,788 |
| priority-gateway-heap | 2,650,274 | 15,337 | 283,632 | 基线 |
| priority-udp | 2,658,422 | 14,857 | 282,416 | +8,148 |

串口使用工作线程、报文池及固定报文翻译。UDP 使用单任务轮询和本地状态机。差值包含工作模型和协议变化，不能解释为驱动自身大小。当前数据没有覆盖空闲功耗、持续吞吐、尾时延和物理网卡。P4 需在同一网络路径上加入慢上报和控制请求竞争，分别记录控制与遥测时延。

### P3 与 P2 回归对照

从已推送的 c4b68bd8b 源码归档构建本地 OSDK，加入本轮 IoT 子项目改动，保持 OSTD、OSDK 源码不变。网络配置与原有配置使用相同引导依赖锁，复核 75 个解析后的包标识。网络角色和串口网关同时启用时构建被拒绝。另见[依赖边界负例](results/udp/boundary.txt)、[策略组合](results/udp/combinations.txt)、[安全检查](results/udp/verification.txt)、[构建输入](results/udp/inputs.sha256)。

[原有回归](results/udp/regression.txt)共 26 个镜像、28 次 QEMU 启动。逐个比对[上轮串口归档](results/heap/serial.tar.gz)与[本轮串口归档](results/udp/serial.tar.gz)，提取 IOT 行，IRQ 保留 before_yield，EVENT、SAMPLE 和 SLICE requests 只核对标记与出现次序，其余逐行比较。[28 组功能标记一致](results/udp/match.txt)，不表示时序一致。加上两次网络启动，共 28 个镜像、30 次启动。

## 2026-12-19 · P2 安全边界复核

[安全不变量与接口约束台账](OSTD_INVARIANTS.md) 分三部分维护。论文 Inv.1–10 记录继承条件，IoT-Inv.1–10 记录上层组件组合需要维持的约束，S1–S10 保留接口前提与实验缺口。三组编号分别引用，不按序号配对。

**应用为什么在内核态运行？** 当前每个镜像选择一个角色。[启动入口](src/lib.rs)用 `TaskOptions::new(run)` 创建内核任务。[Gateway](src/gateway.rs) 直接调用 `iot_apps::parse` 和 `response`，Monitor 和 Actuator 通过[处理器配方](src/recipe.rs)接入。同一镜像内用 Rust 函数调用传值，便于先比较组件组合与调度行为，省去用户程序加载、地址空间管理和系统调用 ABI。独立 crate 限制编译期可见性，应用仍共享内核地址空间。应用死循环或 panic 可能影响整机，不能把组件编译拒绝测试当作用户态隔离证据。若要运行不可信二进制或独立恢复应用，需重新评估用户态方案和 Inv.5。

**本次核对结果。** 直接依赖 Inv.2、4、7、8，经任务栈和堆间接依赖 Inv.1、9、10。Inv.3、6 的设备保护取决于平台和设备配置，P3 接入虚拟网卡时应检查中断路由、DMA 映射及撤销。资源授权仍依赖上层适配器和构建约束，回调有界性依赖审查。此次只复核源码和既有[组件边界](results/assembly/boundary.txt)、[组合测试](results/assembly/combinations.txt)与[调度记录](results/assembly/delta.txt)，未新增运行时实验。

## 2026-12-19 · P2 通用堆分配器构件组装

### 装配边界

上一轮用临时镜像证明能覆盖全局入口。本轮把入口接到[内核配方](src/recipe.rs)，替换范围包括启动期和运行期的全局分配，例如 Box、Arc 和 Vec。Gateway 的固定报文池、OSTD 帧分配器和任务栈仍走各自路径。上层维持 forbid(unsafe_code)，OSTD 与 OSDK 源码不变。

[接口](crates/api/src/lib.rs)给出 SlabLimit、PartialOrder 和 Reclaim 三种独立约束。[策略构件](crates/components/src/lib.rs)只提供常量，无需获得帧或槽的访问权。IoT 内核组装 `Heap<Classes, Order, Retention>`，在[分配器](src/heap.rs)中成对注册对象与 const 槽映射。对象释放时仍需按原布局还原槽，因此一个镜像只选一套全局配方，运行中不切换。

| Cargo 特性 | 配方与作用 |
| --- | --- |
| 不指定堆特性 | 保留 OSDK 默认全局堆 |
| heap-pages | SlabThrough<0>，逐页分配对照 |
| heap-slab | SlabThrough<2048>、RecentFirst、ReleaseEmpty，优先最近入队的部分占用页，空页立即释放 |
| heap-small | Slab 上限降到 256 B |
| heap-spread | Rotate，从队首选择部分占用页，操作后仍有余量的非空页进入队尾 |
| heap-cache | KeepOne，每个大小类最多保留一个空页 |
| heap-check | 仅用于自定义堆的测试计数与启动检查 |

small、spread、cache 三个选项可叠加，均启用 heap-slab，与 heap-pages 互斥。按大小与对齐的较大值选择 16、64、256、1024、2048 B 槽。超出上限时整页向上取整。拒绝零尺寸映射及超过 4 KiB 的对齐，OSTD 对无映射的实际请求会终止执行。测试只调用映射函数验证超页对齐拒绝。

每类使用 OSTD 帧链表持有已满页和部分占用页，另有独立备用页。按返回的物理地址找回所属页。此结构无需在分配路径递归申请元数据。KeepOne 至多保留 20 KiB 空页，配合 heap-small 时为 12 KiB。采用一把关本地中断的自旋锁，便于检查生命周期，尚未评价多核竞争和最坏中断延迟。台账沿用 S4、S11，新增 [S12 和 IoT-Inv.11](OSTD_INVARIANTS.md)。

### 实验与取舍

x86-64 QEMU/KVM 单核，开发构建关闭调试信息。[探针](tests/heap_probe.rs)检查 91 种大小和对齐组合。另在独立大小类上构造两个部分占用页，按实际返回地址区分两种选择顺序。随后记录基线，重复两轮对齐 Box、Arc 共享、Vec 跨页扩容和 48 个小对象交错释放与重填。五组在探针前均记录 25 次全局分配，测量段各有 154 次成功分配和 154 次释放。

| [配方](results/heap/heap.txt) | 小槽分配次数 | 起始 / 峰值 / 结束页数 | 两轮分别新申请的页数 |
| --- | ---: | ---: | ---: |
| pages | 0 | 21 / 73 / 21 | 78 / 78 |
| slab | 152 | 6 / 11 / 6 | 5 / 5 |
| small | 150 | 8 / 13 / 8 | 6 / 6 |
| spread | 152 | 6 / 11 / 6 | 5 / 5 |
| cache | 152 | 6 / 11 / 7 | 5 / 4 |

页数计入启动后仍由该全局堆持有的页和备用页，不含其他帧用户。Slab 相比逐页对照将峰值从 292 KiB 降到 44 KiB。缓存用结束时多驻留的 4 KiB 换取第二轮少申请一页。轮转在此负载下没有改变页数。未测 OSDK 默认堆的动态峰值，也没有测分配延迟。

[同轮静态比较](results/heap/delta.txt)关闭探针，均相对使用 OSDK 默认堆的对应镜像，单位为字节。

| 镜像 | 对照 | text 差值 | data 差值 | bss 差值 |
| --- | --- | ---: | ---: | ---: |
| fifo-base-plain | fifo-base | −96,168 | 0 | −464 |
| priority-gateway-heap | priority-gateway-ring | −96,656 | 0 | −352 |

第二组同时打开缓存与轮转，保留优先级调度和 Ring。镜像差值包含链接后保留的实现及依赖，不能单独归因于某个策略。[链接预算](results/heap/budget.txt)中的 1 MiB 堆预留不强制限制运行时申请量。

### 回归与复测

在匹配的 Asterinas 容器内进入 iot-os。以下命令分别用于完整回归、对照历史基线、复核归档、单独构建组合网关。上一轮的临时注入脚本已由正式配方替代，旧结果仍保留。

```bash
bash check.sh target/accepted
python3 tests/measure.py results/queues target/accepted
python3 tests/measure.py results/queues results/heap
PATH="$PWD/../osdk/target/debug:$PATH" OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128 CARGO_PROFILE_DEV_DEBUG=0 cargo osdk build --features gateway,priority,ring,heap-cache,heap-spread
```

[回归记录](results/heap/run.txt)覆盖 26 个镜像和 28 次启动，原有 21 次启动按 [measure.py](tests/measure.py) 的功能标记口径对齐。新增 5 个测量镜像、无探针 Slab 基础镜像和组合网关。网关执行 1,000 次请求及异常输入回放。[组合测试](results/heap/combinations.txt)拒绝两类堆策略错配。构建脚本分别核对双堆冲突和缺少自定义堆的诊断，避免把任意编译错误计为通过。另见[宿主验证](results/heap/verification.txt)、[依赖边界](results/heap/boundary.txt)、[符号](results/heap/symbols.txt)、[串口原始记录](results/heap/serial.tar.gz)和[输入摘要](results/heap/inputs.sha256)。

## 2026-12-19 · 就绪队列存储构件与全局堆接口验证

本轮沿用 IoT-Inv.4–6 和 IoT-Inv.10，新增 S11 接口记录。论文 Inv.1、Inv.9 和 Inv.10 对两种堆的适用范围见台账。

### 队列可以独立更换哪些部分

过去 [Tasks](src/assembly.rs) 同时负责状态迁移和连续数组搬移。现在 `Tasks<T, N, S>` 只通过 [QueueStore](src/ready.rs) 的 EMPTY、snapshot、push、remove 和 replace 操作就绪票据。应用与策略的权限保持不变。[recipe.rs](src/recipe.rs) 指定 ReadyStore，实际 [OSTD 适配器](src/scheduler.rs) 只有一个注入点。更换存储不需要修改调度策略。

- 默认 Packed 将票据连续存放，删除时前移后缀。Ring 用头下标定位环形数组，删除中间票据时移动较短的一侧。删除队首无须整体搬移，生成有序快照仍需线性扫描。两者都不向堆申请内存。没有据此声称调度耗时变短。
- 快照只暴露按入队顺序排列的有效票据。状态、任务对象、票据签发与迁移合法性由 Tasks 负责。迁移先验证容量和集合，验证通过后重建存储再替换。切换 FIFO 和优先级不改变后端类型。更换存储通过编译期选择完成。
- QueueStore 位于可信 IoT 内核内部，由上层 Safe Rust 实现。它的接口只传票据，后端需遵守顺序、容量及删除失败无副作用的约定。它与 Tasks 共处内核 crate，未建立对恶意后端的权限隔离。S1、S2、S4、S9、S10 继续适用。

### 队列实验

[宿主测试](tests/host.rs) 以独立的逻辑任务序列作为参照，覆盖容量 0、1、5、8。每个非零容量、每种后端各执行 1,024 轮，包含环绕、队首和中间位置派发、换票、阻塞唤醒、退出复用、拒绝旧票和逆序迁移。容量 0 单独测试满队列拒绝。原先的编译拒绝和状态检查继续保留。

[镜像尺寸](results/queues/sizes.txt) 与[链接预算](results/queues/budget.txt) 为 x86-64 单核、dev 配置下同轮比较。下表以同一调度和应用配置的 Packed 为基准，单位均为 B。

| 配置 | Packed text | Ring text | Δtext | Δdata | Δbss | Δ链接跨度 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| FIFO 基线 | 2,717,786 | 2,720,450 | +2,664 | +16 | 0 | +8,192 |
| 优先级基线 | 2,717,786 | 2,720,386 | +2,600 | +16 | 0 | +4,096 |
| 优先级 Gateway | 2,744,518 | 2,747,254 | +2,736 | +16 | 0 | +4,096 |

[宿主布局](results/queues/layout.txt) 最后一列为容量 8 的存储对象大小，前两行 Packed 为 72 B，末行 Ring 为 80 B。对象大小差异与整个 ELF 数据段差异口径不同。[符号记录](results/queues/symbols.txt) 核对 8 槽运行队列实际链接的后端。启动自检另有 2 槽 Packed 表。原有镜像与[上一轮归档](results/assembly/sizes.txt)的差值受构建目录、编译缓存和路径常量等影响，单独评估存储时采用上表同轮对照。

### 全局堆能否完全在上层替换

可以。保留原版 [OSTD 分发入口](../ostd/src/mm/heap/mod.rs) 及其 GlobalAlloc 实现，IoT 内核实现安全的 `GlobalHeapAllocator: Sync`，并用 [OSTD 的两个属性宏](../ostd/libs/ostd-macros/src/lib.rs) 同时注册分配器静态对象和 Layout → SlotInfo 的 const 映射。它们在链接时覆盖 [OSDK 启动模板](../osdk/src/base_crate/main.rs.template) 的默认弱符号。OSDK 仍会构建默认堆依赖，符号覆盖不会自动移除 Cargo 依赖。底层物理页分配器为另一独立入口。

当时的实验脚本在同级临时工作区构建 ring 基线，注入 PageHeap，保持 forbid(unsafe_code) 并使用 [HeapSlot](../ostd/src/mm/heap/slot.rs) 的安全页接口。正常构建不加载该模块。默认镜像的分配器引用和槽映射符号分别为 V 和 W，实验镜像分别为 R 和 T。通过 [QEMU 实测](results/queues/heap.txt)，进入任务探针前已有 25 次分配。`Box<u64>` 和长度 4,097 B 的 Vec 经过真实全局入口，检查数据、页对齐及销毁后，计数增加两次分配和两次释放。

该实现为可行性验证。每个小对象至少占用一页，两个测试对象合计占用三个 4 KiB 页。不支持超过页大小的对齐。对不支持的映射，当前 OSTD 分发器会终止执行。正式系统保留 OSDK 默认堆。若后续开发通用堆，可用 [Slab](../ostd/src/mm/heap/slab.rs) 和 [SlabSlotList](../ostd/src/mm/heap/slot_list.rs) 管理小对象，大对象仍走页路径。此次只验证了构建时替换，不能据此推断可在有存量对象时热切换。新增 [S11 全局堆契约](OSTD_INVARIANTS.md)。

### 复测

以下为历史命令。当前代码请使用上方通用堆回归命令。此轮完整回归构建 19 个镜像，运行 21 次 QEMU，另有一个临时全局堆镜像。单独开发时可用 `cargo osdk build --features gateway,priority,ring` 选择环形存储。

```bash
bash check.sh target/queues
python3 tests/heap_probe.py
python3 tests/measure.py results/assembly target/queues
python3 tests/measure.py results/assembly results/queues
```

[回归记录](results/queues/run.txt) · [宿主测试](results/queues/verification.txt) · [串口归档](results/queues/serial.tar.gz) · [逐项对照](results/queues/delta.txt) · [输入哈希](results/queues/inputs.sha256)

## 2026-12-19 · P2 细粒度构件组装

### 从原版构件到 Rust 类型

[上一轮重构 26ea7e0fa](https://github.com/le-monde-bleu/asterinas/commit/26ea7e0faaff80af555836626a46a45a5f1b9171) 已隔离组件依赖，但 FIFO 和优先级共用一个布尔分支，退出行为、消息路由和缓冲区搜索顺序仍写在各自的机制代码中。本轮验证能否保持同一个 OSTD 适配器和资源账本，独立替换这些行为，观察替换后的可见结果和静态成本。

参考 [Tinkertoy 论文](https://doi.org/10.1109/TCAD.2022.3198907) 第 3 页图 3–4、第 4 页表 II、第 8 页图 11–12、第 10 页表 V。对照固定版本的 C++ 源码，采用由开发者显式指定构件、编译器检查接口、内核维持状态和执行副作用的分工。

| 原版实现 | 本轮对应设计 | 保留的差异 |
| --- | --- | --- |
| [Monitor 调度器](https://github.com/0xTinkertoy/Kernel-Moisture/blob/74094b9b6563e9ecf1314f5107fd6a575af22367/Sources/EventScheduler.hpp) 与 [Actuator 调度器](https://github.com/0xTinkertoy/Kernel-Actuator/blob/e1cfe22e68e9c7d54e6a49e8f83f5c69641f318d/Sources/EventScheduler.hpp) 分别组合优先级抢占和 FIFO 协作 | [Schedule](crates/components/src/lib.rs) 将常规选择、创建请求、唤醒请求、时钟请求、退出后选择分成五个类型参数 | 保留单一受检查的 Tasks 存储和 OSTD 切换路径。替换的是选取和请求规则，未开放链表结构或跨核迁移 |
| [EventControlBlock](https://github.com/0xTinkertoy/Kernel-Moisture/blob/74094b9b6563e9ecf1314f5107fd6a575af22367/Sources/EventControlBlock.hpp) 通过继承组合多个属性 | [Record 属性与扩展](src/recipe.rs) 通过 TaskOptions::data 附着到任务，派发后运行可选计数构件 | 真实 OSTD Task 和内核栈不变。镜像保留 Ranked 以支持运行时切换，纯 FIFO 无优先级属性另做宿主测试 |
| [EventDispatcher](https://github.com/0xTinkertoy/Kernel-Moisture/blob/74094b9b6563e9ecf1314f5107fd6a575af22367/Sources/EventDispatcher.hpp) 组合映射、切换和上下文处理 | [Stage](crates/api/src/lib.rs) 的输入和输出类型限制相邻构件，Then 可递归嵌套。[事件路径](src/events.rs) 在入队前解码，出队后通过 Route 和 Handler 处理 | 实现的是应用消息路由，不重写 x86 中断分发或 Cortex-M 的 SVC。Monitor 只接受编号 3，Actuator 接受 4、5、6。未知编号归为无效消息 |
| [Main.cpp](https://github.com/0xTinkertoy/Kernel-Moisture/blob/74094b9b6563e9ecf1314f5107fd6a575af22367/Sources/Main.cpp) 选择分配器并完成启动绑定 | [Gateway](src/gateway.rs) 使用 Scan 的容量、步长和方向参数提出偏移，Pool 复核原始请求 | 仅作用于 256 B 帧池，未替换 OSTD 通用堆。反向首次适配与正向搜索共享同一份占用、代次和清零检查 |

### 如何组装

开发者在 [recipe.rs](src/recipe.rs) 里声明类型组合，在 [Cargo.toml](Cargo.toml) 中选择要暴露的镜像开关。增加内置选择规则时实现 Select，增加重调度请求规则时实现 Request，改变服务处理步骤时实现 Stage。下例表示常规调度选最高优先级，创建时继续运行，唤醒和时钟事件遇到更高优先级时请求调度，退出后选择最早等待的任务。

```rust
type Mixed = Schedule<Highest, Defer, Higher, Higher, Oldest>;
```

`Policy<A>` 的实现要求两个选择构件都满足 `Select<A>`，其余三个构件都满足 `Request<A>`。Highest 和 Higher 额外要求 Rank。旧的镜像配置仍可用，新增 `exit-fifo`、`passive`、`counted` 和 `reverse`。其中 passive 同时关闭唤醒和时钟触发的优先级抢占请求，五个槽在泛型接口上仍可分别指定。设备镜像中创建钩子沿用 Defer，Higher 创建钩子在宿主矩阵验证。

[调度适配器](src/scheduler.rs) 仍只注入一次，启动后可以在已编译的 FIFO 和优先级组合间迁移。队列只向策略提供优先级值和事件类别，错误下标回退到队首。任务退出标记在选择后继时消费，等待和退出分别走 block 与 exit。选择结果须经 [Tasks](src/assembly.rs) 检查后才能提交。迁移失败保持原等待集合、当前任务和策略。策略函数在关中断锁内运行，接口无法证明其执行时间有界，因此保持内置实现及人工审查，不接受任意外部插件。

### 组合实验与故障处理

对照和实验使用同一台 comp-research 虚拟机的 Asterinas 容器，在等长路径的独立内存盘目录中构建。对照从上述提交归档，实验复用该版本预热的底层依赖。两边均使用原版 OSTD、独立 iot-os、rustc 1.102.0-nightly（5f4effd57）、QEMU 10.2.1 和 dev 配置，禁用增量编译和调试信息，QEMU/KVM 单核 x86-64、512 MiB、UART、无网卡。OSDK 入口的 boot.lock 与可信依赖清单逐项一致。并发运行时的时间戳不适合测量实时性。

| 问题 | 实验设计 | 观察 |
| --- | --- | --- |
| 钩子能否独立替换 | [测试生成器](tests/combinations.py) 为五个槽各选两种实现，32 种类型分别枚举三个 0–3 优先级，校验常规与退出选取、创建、唤醒和时钟决策 | 32 × 64 × 5 = 10,240 项与独立判定逻辑一致，含优先级相同取最早者。该矩阵在宿主运行 |
| 类型约束能否阻止错误接线 | 实际编译无 Rank 的优先级、将选择器放到请求槽、串联两个解码器和步长为零的扫描器 | 分别拒绝为 E0277、E0599、E0599、E0080，见[组合记录](results/assembly/combinations.txt) |
| 更换搜索顺序是否破坏所有权 | [宿主用例](tests/combinations.rs) 以两个方向各填满 8 个 32 B 块，逐块填值、重放、释放、检查完整可用区 | 初测错误地期待占用区返回 Stale。复核发现先查占用再查代次，分别验证在用时 Busy、释放后 Stale，两次拒绝都不修改池状态 |
| 组合是否进入真实执行路径 | 在 QEMU 中以优先级 1、3、2 创建任务 1、2、3，单独替换退出后继规则。另测计数、反向分配、被动重调度与四项开关联合的 Gateway | 标准顺序 231，替换退出钩子后 213。Gateway 首个偏移从 0 变为 224，最终回收 256 B。组合版根任务派发计数见[串口标记](results/assembly/trace.txt) |
| 消息路由是否维持应用语义 | 宿主遍历所有 65,536 个 u16 编号，注入错误魔数。QEMU 复跑 Monitor、Actuator 和 Gateway 联动、分片、坏帧、忙拒绝与恢复 | 旧 11 个镜像的 13 次启动与[对照](results/assembly/control/trace.txt)核对，测试脚本逐次验证应答字节。比较标记时保留 before_yield，剔除具体时间戳、轮转请求次数和新增分配位置标记 |

[完整运行](results/assembly/run.txt) 包括 16 个有效镜像、18 次启动、9 项非法配置拒绝、7 项原有宿主测试和 7 项原有类型拒绝。另有 3 项组合单测、上述矩阵和 4 项新增编译拒绝、[18 项依赖边界检查](results/assembly/boundary.txt)。每个镜像均通过预算检查，另以少 1 B 的限制确认链接器拒绝。反向分配和联合 Gateway 各处理 1,000 个顺序编号请求，另含坏帧及分片请求。这两次独立 Gateway 测试的工作线程分别处理 336、333、333 次请求，共 1,002 次。原版配置另包含三角色联动请求。

被动组合关闭唤醒和时钟抢占请求，宿主测试验证了请求规则。单核 IRQ 探针的 18 次记录均为 before_yield=false，开启和关闭请求时均未观察到显式 yield 前启动等待任务。不能由此推断新的抢占延迟保证。测试生成器初版输出了字面反斜线，已改为实际换行并重新编译全部组合。移除计数镜像多余的 size_of 限定后复跑全套。工具链保留既有 core 未来兼容性提示。

### 资源成本

[对照尺寸](results/assembly/control/sizes.txt)、[本轮尺寸](results/assembly/sizes.txt) 与 [逐项差值](results/assembly/delta.txt) 均为字节。前 11 行以同配置的上一轮代码为对照，后 5 行以本轮关闭相应开关的镜像为参照，避免混淆框架成本与可选构件成本。

| 比较对象 | 参照 | Δtext | Δdata | Δbss | Δ链接跨度 |
| --- | --- | ---: | ---: | ---: | ---: |
| FIFO 基线 | 上一轮 FIFO 基线 | +348 | +8 | 0 | +16 |
| FIFO Monitor | 上一轮同配置 | +820 | +8 | 0 | +16 |
| FIFO Actuator | 上一轮同配置 | +756 | +8 | 0 | +16 |
| FIFO 三线程 Gateway | 上一轮同配置 | +1,272 | +8 | 0 | 0 |
| 优先级三线程 Gateway | 上一轮同配置 | +1,216 | +8 | 0 | 0 |
| exit-fifo | 本轮优先级基线 | 0 | 0 | 0 | 0 |
| passive | 本轮优先级基线 | −96 | 0 | 0 | 0 |
| counted | 本轮 FIFO 基线 | +836 | 0 | 0 | 0 |
| reverse | 本轮 FIFO 三线程 Gateway | +712 | 0 | 0 | 0 |
| 四开关联用 | 本轮优先级三线程 Gateway | +1,340 | 0 | 0 | +4,096 |

11 个同配置镜像的 text 增加 348–1,272 B，均低于 0.05%。差值包含分配位置观测代码等变化，不能全部归因于泛型。退出策略镜像字节数相同，实际执行顺序不同。链接跨度还受节对齐影响。[本轮预算](results/assembly/budget.txt) 沿用 8 MiB 上限、4 MiB 栈和 1 MiB 堆预留，最小余量 82,616 B。

[布局测量](results/assembly/layout.txt) 直接编译 x86-64 宿主上的 recipe 类型。FIFO、优先级和 Scan 类型本身均为 0 B。任务附加数据从 1 B 增至 16 B，其中包含原子计数器和对齐填充，增量为每任务 15 B。目标镜像对 counted 同样打印 16 B。此处未测堆分配器取整后的实际占用、栈高水位、延迟或吞吐量。

### 复测入口及安全边界

在匹配容器的 iot-os 目录运行。可将对照参数替换为在独立检出的 26ea7e0fa 中用 check.sh 生成的输出目录。目录名 releasecheck 仅为输出路径，构建配置仍是 dev。

```bash
bash check.sh target/releasecheck
python3 tests/layout.py
python3 tests/measure.py results/assembly/control target/releasecheck
python3 tests/measure.py results/assembly/control results/assembly
```

[输入哈希](results/assembly/inputs.sha256) 按仓库根目录相对路径和 LF 换行计算。[对照原始串口](results/assembly/control/serial.tar.gz)、[本轮原始串口](results/assembly/serial.tar.gz)、[链接符号](results/assembly/symbols.txt)及[可信依赖清单](results/assembly/trusted.tsv)一并归档。

[安全不变量台账](OSTD_INVARIANTS.md) 沿用 S1–S8，新增 S9 任务数据所有权、S10 调度回调顺序。此次未更改 OSTD，也未扩大应用和策略 crate 的依赖权限。构件合法性仍需 IoT 内核复核，类型正确不能排除饥饿、无界计算、错误业务逻辑或内核直接调用公开底层接口。

## 2026-12-19 · P2 重构，原版 OSTD 与 IoT 内核装配

[已推送的 P2](https://github.com/le-monde-bleu/asterinas/commit/6a3ac03679bb5e4c4661c7c266593d601055afe3) 作为扩展版对照。本轮在同一工作树上撤销 OSTD 的 4 处文件差异，`git diff --exit-code 5b86e0fe3 -- ostd` 通过。保留独立子项目，运行面仍只用 OSTD、OSDK 启动与分配器，不链接 Asterinas 的 kernel 或 LibOS。

**研究问题。** P2 依赖修改 OSTD 隐藏原始串口。直接撤回补丁会使和内核处在同一 crate 的策略及应用也能通过安全 Rust 访问全局串口，绕过资源掩码。此次将这些调用者拆到没有 OSTD 依赖的 crate，检查能否在原版 OSTD 上维持任务、设备和缓冲池的授权规则，并测量代价。

### 组件能拿到什么

| crate | 直接依赖 | 责任和权限 |
| --- | --- | --- |
| [iot-api](crates/api/src/lib.rs) | 无 Cargo 依赖 | 只定义消息、帧、设备状态机接口、就绪优先级切片和空闲区查询 |
| [iot-apps](crates/apps/src/lib.rs) | iot-api | Monitor、Actuator 状态转换和 Gateway 报文编解码。处理值，不持有串口、任务或池凭证 |
| [iot-components](crates/components/src/lib.rs) | iot-api | 在有界输入中选 FIFO 或最高优先级下标，按首次适配提出偏移。没有修改账本的接口 |
| [aster-iot](src/lib.rs) | 上述三者和原版 OSTD | 持有真实任务和串口，执行 [契约](src/contract.rs)、[任务表、凭证与缓冲池](src/assembly.rs) 检查，负责事件与线程上下文、唤醒和 I/O |

[调度器](src/scheduler.rs) 在关中断锁下把最多 8 个候选的优先级复制到局部数组。组件只返回下标，空建议或越界回退至队首，提交时检查 Ticket。[Gateway](src/gateway.rs) 在锁外查询快照，回到锁内按原始 Layout、来源、代次和占用复核。无效提案无法写入池，但当前封闭负载下 `expect/unwrap` 仍可能令系统停止。任务饥饿、策略死循环、内存耗尽和错误业务结果均在此边界之外。

### 安全保证和可信计算基

| 要保护的性质 | P2 扩展 OSTD | 当前实现 |
| --- | --- | --- |
| 内存安全 | OSTD 及底层代码承担 unsafe 契约。新增装配模块为安全 Rust | 回到上游 OSTD。四个上层 crate 均禁止 unsafe。仍依赖编译器、底层分配器、启动代码及其依赖的健全性 |
| 任务、资源和池状态合法 | OSTD 装配模块检查，调用方遵守接入协议 | 同一检查移至内核私有模块，内核适配器和账本必须可信。策略选错候选不应直接破坏状态 |
| 直接访问 UART | 开启 assembly 后 OSTD 隐藏 SERIAL_PORT，连持有 OSTD 依赖的旧驱动都报 [E0603](results/p2/compat.txt) | 三个组件 crate 未获 OSTD 依赖，直接导入报 E0433。[串口适配器](src/serial.rs) 仍能访问公开对象，内核其他模块在技术上也能访问，独占依赖内核遵守约定 |
| 授权边界 | 应用与内核同一 crate，可以调用其他公开 OSTD 接口 | 受审计的组件不能直接调用 OSTD 或内核。依赖白名单、API 不转交特权对象、受控构建流程和代码审查属于授权保证的前提 |

原 OSTD 补丁共 384 个新增物理行，包含 346 行装配模块、35 行串口改动及 3 行入口与功能声明。移动代码减轻了上游合并维护负担。**不能把它按 384 行计为内存安全 TCB 的净缩减**，安全 Rust 逻辑仍参与授权，且原版公开串口使需要信任的上层调用者增加。

[旧依赖图](results/refactor/baseline/dependencies.txt) 和 [新依赖图](results/refactor/dependencies.txt) 的 x86-64 子项目可达包由 72 增至 75，新增三个本地 crate。独立从 OSDK 启动入口排除整个 IoT 子树后，[旧清单](results/refactor/baseline/trusted.tsv) 与 [新清单](results/refactor/trusted.tsv) 均为 75 包，逐行比较只有 OSTD 移除了 assembly 功能。这两个统计起点不同。后者包含构建依赖与过程宏，不能直接当成运行时 TCB 大小。

**本轮记录 S1–S8。** [OSTD 安全不变量台账](OSTD_INVARIANTS.md) 对应注册、任务交接、栈映射、锁和中断、抢占、等待唤醒、时钟、串口。后续每阶段在这里引用沿用和变化的编号，新增依赖须同时更新台账，明确 OSTD 保证、调用前提、IoT 责任和验证缺口。

### 同机回归与资源差值

将 P2 提交和当前实现分别放入 comp-research 容器的两个内存盘目录。都只提供父 Cargo 清单、工具链、OSTD、OSDK 和 iot-os。采用同一份 [board.py](board.py)、rustc 1.102.0-nightly (5f4effd57)、本地 OSDK、dev 无调试信息、禁用增量编译、每栈 128 页。QEMU 10.2.1，KVM，q35，单 CPU，512 MiB，关闭网卡。两个目录分别构建，重构版先试编 Gateway，再完整回归。时间数据受虚拟化与并发实验影响，不据此比较延迟。

- [P2 重跑](results/refactor/baseline/run.txt) 和 [重构版](results/refactor/run.txt) 各完成 11 个镜像、13 次启动、7 项宿主测试、7 项编译期拒绝、6 项非法功能组合拒绝和 11 项少 1 B 的链接预算拒绝。切换配置后重建基线，哈希一致。每种调度策略分别验证单工作线程、三工作线程各 1,000 个顺序编号请求，以及分片、坏帧、忙拒绝、三角色联动与恢复。
- [依赖审计](audit.py) 在工作区和 OSDK 启动工程核对声明与解析边，限制路径、依赖类型和目标类型。[新增边界测试](tests/boundary.py) 先独立编译三个 crate，再分别注入直接访问串口、引用内核和声明 unsafe 函数的源码，9 次都被编译器拒绝。另对 Cargo 元数据注入可选别名依赖、构建脚本、构建依赖，9 次均被审计拒绝，见[记录](results/refactor/boundary.txt)。后 9 次属于审计器单元测试。可修改审计脚本、编译参数或可信依赖的人仍可绕过约束，不能据此宣称有恶意代码沙箱。
- 初次测试脚本预期的 unsafe 错误文本漏掉 rustc 的反引号，修正后复核。非 Gateway 镜像的空闲区查询未使用，改为只在 Gateway 或测试时编译。有效配置中该警告已消失。工具链仍报告标准库 core 的未来兼容性提示。
- [逐镜像差值及启动标记](results/refactor/delta.txt) 由 [compare.py](tests/compare.py) 生成，方向为重构版减 P2。比较串口的 IOT 标记时忽略事件和采样的时间值、IRQ 的时间值与轮转请求次数，保留事件数量、before_yield、任务顺序、池与工作线程计数。实际业务字节由每次运行的 board.py 独立核对。

| 配置 | P2 text (B) | 当前 text (B) | Δtext (B) | Δdata (B) | Δbss (B) | Δ链接跨度 (B) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| FIFO 基线 | 2,713,478 | 2,719,326 | +5,848 | +1 | +8 | +8,216 |
| FIFO Monitor | 2,737,262 | 2,743,042 | +5,780 | +1 | +8 | +4,120 |
| FIFO Actuator | 2,735,750 | 2,741,354 | +5,604 | +1 | +8 | +4,120 |
| FIFO Gateway 三线程 | 2,738,870 | 2,745,134 | +6,264 | +1 | −8 | +8,184 |
| 优先级 Gateway 三线程 | 2,738,870 | 2,745,142 | +6,272 | +1 | −8 | +8,184 |

[旧尺寸](results/refactor/baseline/sizes.txt) 与 [新尺寸](results/refactor/sizes.txt) 显示，11 个镜像的 text 增加 5,604–6,288 B，约 0.20%–0.23%。改动同时涉及跨 crate 调用、优先级快照、串口入口及构建路径，尚未用消融实验分离各项贡献。链接跨度受段对齐影响。[旧预算](results/refactor/baseline/budget.txt) 和 [新预算](results/refactor/budget.txt) 均按 8 MiB 上限、4 MiB 任务栈及 1 MiB 堆预留，当前最小余量 82,616 B。静态预算没有测量峰值 RAM、动态栈高水位或吞吐损耗。

在匹配的 OSDK 容器内从当前子项目目录运行下列命令。重新生成对照时，在独立的 P2 检出目录同样运行 check.sh，将第一项比较参数替换为该次输出目录。

```bash
bash check.sh target/recheck
python3 tests/compare.py results/refactor/baseline target/recheck
# 只复核已归档的两份数据
python3 tests/compare.py results/refactor/baseline results/refactor
```

[输入哈希](results/refactor/inputs.sha256) 按仓库根目录相对路径、LF 换行计算。[P2 原始串口](results/refactor/baseline/serial.tar.gz)、[当前原始串口](results/refactor/serial.tar.gz)、[当前标记](results/refactor/trace.txt)、[链接符号](results/refactor/symbols.txt) 和 [启动锁文件](results/refactor/boot.lock) 供复核。

## 2026-12-19 · P2 安全组件装配（历史扩展版）

基线是 [574f7f707](https://github.com/le-monde-bleu/asterinas/commit/574f7f7074aff9e4fd7e2dc44ff40920b15febc4)。本轮保留独立子项目和三种工作负载，首次在 OSTD 新增可选的 `assembly` 功能。没有引入 Asterinas 上层内核或第三方直接依赖。历史章节里的默认 FIFO、公开串口及未修改 OSTD 等描述仅适用于 P1。

### 研究问题与实现边界

一个安全 Rust 策略仍能选错任务、重放旧决定、把同一缓冲块交给两个请求，或在迁移队列时遗漏等待者。只看应用输出很难区分这些情况。P2 先记录状态，再注入能破坏约束的决策，最后验证拒绝后的内容、顺序和可继续执行性。目标是让策略只负责选择，让状态变更经过同一个检查入口。

| 机制 | 实际接入 | 错误处理与取舍 |
| --- | --- | --- |
| [类型约束](src/contract.rs) | 优先级绑定 Ranked，轮转绑定已观察到 tick 的 Timer，Gateway 以 Thread 上下文进入阻塞工作路径 | 无优先级属性、无时钟源及 Event 传给阻塞接口均在编译期拒绝。约束适用于这些接口，不能禁止上层自行调用其他 OSTD API |
| [任务表与队列](https://github.com/le-monde-bleu/asterinas/blob/6a3ac03679bb5e4c4661c7c266593d601055afe3/ostd/src/assembly.rs) | [调度器](src/scheduler.rs) 持有最多 8 个 OSTD 任务。表中每个任务仅有一个当前状态，就绪队列只存 Ticket。入队、重新入队、唤醒均换发编号 | 旧编号、已运行及已阻塞任务不能再次派发。编号用原子计数分发，耗尽时报错，不回绕。表满不会覆盖槽位。现有 OSTD enqueue 返回的是抢占请求，接入层限定为最多 4 个活跃任务的封闭负载，超出约定会触发断言 |
| 策略切换 | 同一个 OSTD 适配器在 FIFO 与优先级之间切换。启动时先让 3 个任务等待，故意给出容量 2，再正常切换 | 容量、集合和重复项在提交前验证。失败保留原策略、运行任务和等待顺序。容量是迁移时的检查参数，实际存储上限为 8。内置排序在单核关中断锁下做有界扫描，没有在锁内调用可插拔回调 |
| [静态缓冲池](src/gateway.rs) | 256 B 数据区分为 16 个单位。Gateway 在锁外按只读快照做首次适配，锁内按原始 Layout 复核候选。工作线程接收不可复制的 Block，复制请求后释放并清零 | 复核来源与代次、占用、对齐、长度和越界。撤回跨池释放时归还原凭证。快照在任何一次提交或释放后失效。保守策略可能使互不重叠的并发请求重试。数据区大小不含元数据和对齐开销，未替换 OSTD 通用堆 |
| [设备绑定](src/serial.rs) | OSTD 一次取得完整资源掩码。串口与模拟传感器、采样计时源或阀门按角色组合，持有到角色退出。[x86 串口](../ostd/src/arch/x86/serial.rs) 在此模式下隐藏原始全局入口 | 已占资源冲突时整组失败，不会占走空闲部分。实机接口只覆盖 QEMU UART，传感器和阀门为模型，计时位表示应用采样用途。早期诊断仍共享 TX，未实现 DMA 隔离 |
| [预算](budget.ld) | 链接时按内核首尾符号的跨度，计入 8 个 128 页任务栈和 1 MiB 堆预留，检查 8 MiB 上限 | 这些值是验证用的 x86-64 工程假设。堆预留没有变成运行时硬限额。预算不包括全部平台页表、固件和设备内存，不能据此选择 MCU 容量 |

### 兼容性与可信依赖

保留同级 OSTD 路径依赖，子项目开启 `assembly`。未启用该功能时，P1 的 Monitor 可在本轮 OSTD 上直接编译。开启后，未迁移的 P1 串口访问产生 E0603，见[兼容性记录](results/p2/compat.txt)。Cargo 会合并同一依赖的功能，若把旧 UART 驱动和本项目放进同一依赖图，需要先迁移该驱动。当前独立 workspace 避开了这个冲突。

[依赖记录](results/p2/dependencies.txt)核对直接依赖、来源和版本。[审查清单](results/p2/trusted.tsv)从 OSDK 启动包沿 x86-64 Cargo 图遍历，排除安全客户端边，保守包含 OSTD、两个分配器、构建依赖和过程宏。清单的单位是包，供人工审查，不等于二进制中实际执行的可信代码行数。未对所有传递依赖做健全性证明。新 OSTD 装配模块和 IoT 根模块都禁止 unsafe，x86 既有底层访问仍在可信边界内。

### 测试设计和复测

在匹配的 Asterinas 容器内，从工作树根目录执行以下命令。完整回归入口为 [check.sh](check.sh)，构建结果默认位于 `iot-os/target/regression/`。本次运行使用内存盘上的源码副本，只带父 Cargo 清单、工具链、OSTD、OSDK 和 IoT，未带 Asterinas 的 kernel/、根 Cargo.lock 或 LibOS。

```bash
cd iot-os
bash check.sh
# 已有该目录下的镜像、符号表和入口工程时，可以单独复查
python3 tests/verify.py target/regression
python3 board.py target/regression
```

- [主机测试](tests/host.rs)直接编译同一份 OSTD 装配实现和 IoT 的契约、启动探针。OSDK 在识别内核时要求包只有一个 Cargo target，新增 tests/host.rs 后一度找不到内核。已设置 `autotests = false` 并由 [验证脚本](tests/verify.py) 显式执行 `rustc --test`。仅执行 cargo test 不覆盖这些检查。
- [故障注入](src/safety.rs)在每次启动中运行。先分配两块 128 B，分别填充 0x55 和 0xaa，强制再次提交偏移 128 的候选，检查失败后视图和两块内容，释放后检查旧候选失效以及重新申请的 256 B 已清零。另测任务重复派发、阻塞、唤醒、退出后复用和资源掩码冲突。监控是否能继续运行正常应用。
- 队列迁移负例包含少一个、重复、伪造集合和容量不足。成功路径在两个真实任务已就绪时切换策略，FIFO 切到优先级应执行 54，优先级切到 FIFO 应执行 45。验证后切回初始配置。与 P1 不同，FIFO 现在也走同一个受检查的任务表。
- 额外的 `slice` 镜像在观察到时钟后开启轮转请求，验证有就绪任务时确实产生请求。关闭该功能的基线通过 nm 核对开关、计数器、启用函数均被移除。常规 OSTD 时钟和测量探针仍保留。切换时机以 IRQ 探针为准，不能把请求数当成抢占次数。
- 每个镜像由 rust-lld 应用 [budget.ld](budget.ld) 的断言，另在主机用同一断言、实际链接跨度和少 1 B 的限额调用 GNU ld，要求明确拒绝。脚本固定每个栈 128 页。若修改任务上限、页大小、工具链目录结构或栈配置，需同步审查预算参数和 OSDK 相对链接路径。

### 结果及其适用范围

[完整回归](results/p2/run.txt) · [主机断言与负例](results/p2/verification.txt) · [串口轨迹](results/p2/trace.txt) · [原始串口归档](results/p2/serial.tar.gz) · [符号](results/p2/symbols.txt) · [预算](results/p2/budget.txt) · [分段大小](results/p2/sizes.txt) · [输入指纹](results/p2/inputs.sha256) · [启动锁文件](results/p2/boot.lock)

| 检查 | 观测 |
| --- | --- |
| 主机状态和压力测试 | 7 项通过，覆盖 136 个按单位对齐的重叠区间、碎片、跨池凭证、10,000 次任务槽复用、8 线程争用同一资源和迁移失败 |
| 非法配置 | 4 种角色冲突、single 未配 Gateway、priority 与 slice 冲突均被拒绝。另有 7 个 Rust 编译负例按预期错误码拒绝，覆盖无优先级、无计时源、阻塞事件、重复交接或克隆设备、伪造任务凭证及重复释放 |
| 构建与运行 | 10 个常规镜像加 1 个时间片基线。常规基线各重复启动一次，共 13 次 QEMU/KVM 启动。切回首个配置后 [基线 ELF 哈希](results/p2/base.sha256) 一致 |
| 请求与状态恢复 | 两种策略各检查 1,015 次 Actuator 派发。单工作者和三工作者分别处理 1,002、1,008 帧，包括各 1,000 次编号请求，完成后均能重新申请完整 256 B |
| 调度 | 初始顺序分别为 123、231，实际切换后分别为 54、45。定时器探针均未在显式让出前运行被唤醒任务。P2 没有解决中断返回时立即抢占的问题 |
| 资源和裁剪 | 11 份预算正例和 11 份少 1 B 的负例均符合预期。Gateway 的预算余量最小，为 90,792 B。开启 slice 的基线比 FIFO 基线多 1,556 B text 和 16 B bss |

与[独立子项目迁移后的 P1](results/workspace/sizes.txt)相比，10 个同名镜像的 text 多 58,200–82,620 B。三工作者 FIFO Gateway 的 data 增加 335 B，bss 增加 1,128 B。256 B 指可用数据容量，池自身需要对齐、权限状态和同步对象。新增检查、策略切换以及故障注入都链接在这些 dev 镜像中，不能将整个增量归因于内存保护，也不能把增加的代码全部计入 TCB。

**研究判断**。结果支持在同一任务表上复用两种排序规则，且错误候选不必改变已提交状态。为实现这个边界，本轮确实改动了 OSTD。能否用相同接口支持更复杂的分配与调度策略仍需验证。当前只有固定池和首次适配，尚未比较双表、单表、静态切分的最坏时延和元数据成本。后续验收采用文首修订路线。

---

## 2026-12-19 · 独立子项目迁移（P1 历史记录）

`research/iot-ostd` 仍是 Asterinas 的工作树分支。原 `kernel/iot/` 整体迁入 `iot-os/`，保留包名 `aster-iot`，原有应用、调度器、联动协议和 P1 记录随目录迁移。Asterinas 根清单只在 `exclude` 增加本目录，根锁文件恢复到分支基线。未改动 OSTD、OSDK 和 Asterinas 上层内核。

### 可以独立到什么程度

| 层次 | 依赖和验证方式 |
| --- | --- |
| IoT 源码 | 本目录同时是单包 workspace 和内核 crate。[Cargo.toml](Cargo.toml) 只直接依赖 `../ostd` 0.19.0。编译特性、lint、profile、[锁文件](Cargo.lock)、[工具链](rust-toolchain.toml)、[启动配置](OSDK.toml) 和 target 均由子项目管理 |
| 镜像入口 | OSDK 生成 `aster-iot-osdk-bin`，引用 IoT、同一份 OSTD、`osdk-frame-allocator`、`osdk-heap-allocator`。后两者会链接进镜像，安全审计时必须纳入考察 |
| 同仓库约束 | OSTD 的清单仍从父 [Cargo.toml](../Cargo.toml) 继承版本和依赖声明。需要保留该文件以及同级 `ostd/`、`osdk/`。单独复制 `iot-os/` 到任意位置不能直接构建 |
| 上层隔离 | 测试副本先确认父 workspace 的 59 个成员不含 IoT，再移开整个 `kernel/` 和根 `Cargo.lock`。在此条件下从新目录编译 IoT 并跑回归。父项目的常规构建也不会自动测试本目录 |

另用两个副本核对依赖边界。完整目录下，父、子分别执行 `cargo metadata --locked`，解析成功，两份锁文件保持不变。仅保留父 Cargo.toml、ostd/、osdk/、iot-os/ 的副本也通过了依赖检查。最小副本只做解析验证，实际镜像和 QEMU 测试用的是移开上层内核和根锁文件的副本。

### 迁移中处理的问题

1. 本地开发模式的 OSDK 会把构建时的源码位置写入工具。脚本从同级 `osdk/` 构建它，防止预装版本混用另一工作树。移除 OSDK 配置中不适用的上层组件参数。锁定 x86-64 工具链，保持 P1 的 dev 构建口径。
2. OSDK 为启动程序生成第二个 workspace。最初沿用父锁文件时，IoT 和启动程序解析出的部分第三方包版本不同。以实际链接版本为基准生成独立锁文件。脚本先生成启动工程，再用子项目锁文件为它提供版本，离线补入启动包和两个分配器。正式矩阵逐镜像比对启动锁文件。首次生成工程仍需要相应依赖可获取。
3. [依赖检查](audit.py) 核对 workspace 根目录、直接依赖、可达本地包路径和 OSTD 来源。子项目锁文件含所有平台 86 个包，x86-64 图中 72 个包的 Cargo ID 都出现在启动图中。这里检查包版本和来源，未验证所有 feature 组合或第三方包内部的安全性。
4. 原先同时启用 Monitor 和 Actuator 会伴随同名函数重复定义。现在只有单一事件角色才编译事件模块，四种冲突组合均检查预期的编译诊断。额外在一次性副本中把传递依赖 `align_ext` 改成直接依赖，确认审计拒绝。
5. 首轮全量测试通过后，复用同一 target 再构建，发现 FIFO 基线输出了 [优先级 Gateway 的启动标记](results/workspace/cache-failure.txt)。OSDK 的 [ELF 暂存逻辑](../osdk/src/commands/build/bin.rs) 调用 [hard_link_or_copy](../osdk/src/util.rs)，已有目标会回退到复制，可能经同一个 inode 改写先前配置的缓存文件。旧基线 text 从 2,636,390 变成了 2,674,054 字节，恰好等于优先级单工作者 Gateway。修复限定在 [check.sh](check.sh)，切换前解除暂存 ELF 的硬链接，首次生成后刷新入口时间使旧缓存失效。十个配置构建完再切回 FIFO 基线，校验两次 ELF 的 SHA-256 一致。未改上游工具，直接反复切换 `cargo osdk build` 仍有风险。

### 本次验收

[运行记录](results/workspace/run.txt) · [依赖清单](results/workspace/dependencies.txt) · [启动锁文件](results/workspace/boot.lock) · [基线哈希](results/workspace/base.sha256) · [串口摘要](results/workspace/trace.txt) · [原始记录](results/workspace/serial.tar.gz) · [镜像大小](results/workspace/sizes.txt) · [符号地址](results/workspace/symbols.txt) · [输入指纹](results/workspace/inputs.sha256)

| 项目 | 隔离构建的结果 |
| --- | --- |
| 构建和启动 | 2 种策略 × 5 个配置，基线各启动两次，12 次均正常退出。4 种非法组合均拒绝 |
| 调度与事件 | FIFO 入口顺序 123，优先级版 231。定时器探针均在显式让出后才执行高优先级任务 |
| Monitor 与 Actuator | 阈值、重复开关、缺水、补水及联动确认通过。每种策略 1,015 次派发的栈位置一致 |
| Gateway | 每种策略的单工作者和三工作者各运行 1,000 个编号请求。含坏帧、分片和联动后分别记录 1,002、1,008 次唤醒 |

对比下方 P1 历史数据，10 个镜像的 data、bss 均保持不变，text 增加 1,208 或 1,224 字节。代码路径、编译目录和构建配置均有变动，现有实验不足以归因。修复缓存后，十个镜像各段大小及 ISO 字节数与本轮首次隔离构建一致。相同段大小无法证明逐字节相同，单独做哈希检查的是基线 ELF。

**设计取舍**。同仓库保留了联合调试 OSTD 的便利，独立 workspace 把依赖审查和版本更新范围缩到 IoT 客户端。代价是需要单独执行本目录回归，还需要同时核对生成的入口工程。按 P1 的 SHA-256 记录核对，事件、Gateway、调度器、串口模块及宿主联动脚本均未改变。此次迁移没有引入新的运行时隔离机制。

## P1 复测步骤（在提交 574f7f707 上）

在与仓库匹配的 Asterinas 开发容器内，从**当前工作树根目录**运行。需要 Rust nightly-2026-11-16、OSDK、本地依赖缓存或可下载依赖、GRUB、xorriso、QEMU、OVMF、binutils 和 Python 3。实测 Ubuntu 24.04.5、rustc 1.102.0-nightly (5f4effd57)、OSDK 0.19.0、QEMU 10.2.1、KVM、q35、1 CPU、512 MiB，关闭网络。无 KVM 时脚本回退 TCG，完整矩阵只在 KVM 验证。

```bash
cd iot-os
bash check.sh
# 只复跑现成镜像
python3 board.py target/regression
# 只检查依赖，已有启动工程时可追加 --boot
python3 audit.py
```

- 入口脚本准备本地 OSDK 和启动工程，再构建两种策略各五个镜像，保留 ISO、GNU size 输出、按地址排列的压缩符号表、构建日志，然后检查非法组合，最后运行联动。可传输出目录，默认相对 iot-os，确保有约 150 MiB 用于镜像，另需 Rust 构建缓存。不要并发构建同一目标目录。切换镜像请使用脚本，避免反复手动执行 OSDK 时复用错误缓存。
- 测试使用原始字节流。启动读到 READY 后才发送输入。结束要求 DONE 和 QEMU 退出值 33 同时成立。x86 的 `isa-debug-exit` 把成功值 0x10 编码为 33。部分日志在 DONE 后出现 `Failed to power off` 的前缀，对应 [OSTD 的后备关机路径](../ostd/src/power.rs)，QEMU 随后已按成功码退出。该测试未验证实机电源管理。
- 调试记录：预装的本地开发版 cargo-osdk 引用了另一工作树，导致 align_ext 来源冲突。改用当前源码编译同版本 OSDK。精简 PATH 后一度找不到 QEMU，恢复容器自带路径。Windows 生成的 shell 脚本末尾有 CR，导致最后一行路径多出字符，修正为 LF 并在本目录固定换行。磁盘较紧，虚拟机中把 ISO 放入内存盘。

---

## 2026-12-19 · P0 与 P1 历史记录

在 Asterinas `main` 的 `5b86e0fe3` 上建立 `research/iot-ostd`。本轮目标是验证单 CPU 下，IoT 客户端能否直接使用 OSTD 的任务、同步、时钟和串口接口，分别支持事件应用和阻塞式工作线程，并在同一应用上替换调度策略。

### 来源和边界

- Asterinas 提供 [启动路径](../ostd/src/lib.rs)、[调度器接口](../ostd/src/task/scheduler/mod.rs)、[FIFO 参考](../ostd/src/task/scheduler/fifo_scheduler.rs)和 [WaitQueue](../ostd/src/sync/wait.rs)。保留原有内核，当时在父 workspace 新增成员 `aster-iot`，直接依赖只有 `ostd`。不依赖 Linux ABI、进程、VFS 或 LibOS。
- Tinkertoy 论文的灌溉场景和[原项目](https://github.com/0xTinkertoy)提供应用划分。具体测试依据为本地 Rust Tinkertoy `5e664cc` 的 `src/wire.rs`、`ia32/app_events.rs` 和 `tools/board.py`。本轮沿用阈值、状态转换和固定请求向量，没有在原版 C++ 上重跑实验。
- 本轮的信任目标是将底层内存安全责任留在 OSTD 及其可信依赖内。新 crate 根设有 `#![forbid(unsafe_code)]`。没有修改 OSTD，未添加 unsafe 块。调度策略仍有能力造成饥饿或死锁，串口仍是全局可访问资源。没有证明整个依赖闭包的健全性或外设隔离。

### 从启动到任务切换

1. OSTD 在 BSP 开启 CPU 特性，初始化早期分配器、串口、日志、物理页管理、内核页表和同步，再完成平台初始化并打开中断。串口日志只能看到其中部分步骤，其余顺序由源码核对。
2. [入口](src/lib.rs)限制为一个 CPU。优先级版在创建首个任务之前调用 `inject_scheduler`。若单例已被访问，注入会触发断言。默认版由 `TaskOptions::spawn` 经 `run_new_task` 首次取得默认 FIFO。两版都在根任务运行后才注册 tick 调度回调。
3. OSTD 从运行队列选择任务，经 [processor::switch_to_task](../ostd/src/task/processor.rs) 切换。探针记录任务入口执行顺序，避免把入队顺序当成执行顺序。
4. [优先级策略](src/scheduler.rs)在单 CPU 关中断锁内维护任务归属。新任务批量入队，显式让出时选择就绪队列中最高优先级者，同级保持先入先出。当前任务在选择之后重新排队，主动让出也可交给低优先级任务。阻塞和退出清除归属，高优先级唤醒可请求重调度。没有实现 SMP 或运行时热替换。

### 三个角色与协议

[宿主脚本](board.py)通过三个 QEMU 实例的 COM1 转发告警并校验回复。同批输入先发一个数量字节，随后紧接定长帧。0 表示结束，超容量时只发送数量并等待 `busy`，不附带帧体。逐帧回复为长度字节和内容，长度 0 表示处理完成且无业务输出，非法帧返回 `bad`。这是测试封装，原控制器需要适配。串口按字节轮询，等待中不持有锁。断流后不自动重同步，宿主设置超时。

| 角色 | 执行方式 | 验证内容 |
| --- | --- | --- |
| [Monitor](src/events.rs) | 单任务，普通 FIFO 容量 4，加一个优先通知槽。每个输入样本在下一个 100 tick 边界处理 | 初始等待干燥，低于 30 产生 DRY，高于 50 产生 WET。30、50 不翻转。记录入队、开始和完成 tick |
| [Actuator](src/events.rs) | 单任务 FIFO，事件处理到完成，共用任务栈 | 初始有水，DRY 开阀，WET 关闭已打开的阀门时确认一次。水量为零时收到 DRY 报 EMPTY，补水后可以重新打开 |
| [Gateway](src/gateway.rs) | 1 或 3 个独立 OSTD 工作任务，各有输入槽、结果槽及等待队列。接收完整批次后短暂禁止抢占，一次唤醒各工作者，按请求顺序回收 | 拒绝超容量、坏帧，校验分片和突发、二进制负载。只支持原实验固定 32 字节请求和 localhost:10086 的 POST 模板，没有通用 CoAP/HTTP 协议栈 |

灌溉帧是小端 `<HHI>`，魔数 0x4657，类型 3–8 依次为湿度、水量、干燥、湿润、确认、缺水。周期采样由输入驱动，没有新输入时不生成样本。阀门和水量为软件状态。Gateway 同批可有多个在途任务，单 CPU 上依次执行。

## 迁移前实验记录

[运行结果](results/p1/run.txt) · [串口摘要](results/p1/trace.txt) · [原始串口归档](results/p1/serial.tar.gz) · [关键符号地址](results/p1/symbols.txt) · [大小记录](results/p1/sizes.txt) · [输入指纹](results/p1/inputs.sha256)

基线包含相同的任务入口和定时器探针。每个策略构建基线、Actuator、Monitor、单工作线程和三工作线程 Gateway。每种基线重复启动两次。禁用增量编译和 debug 信息，保留 dev 级别的断言。本节保留迁移前的原始输入指纹，包含当时的 kernel/iot 路径及父清单，不能直接在新布局下校验。输入指纹在仓库根目录计算，换行统一为 LF。符号地址由最终 ELF 的 `nm -n -C` 提取，未生成链接器逐节 map 文件。

| 镜像 | FIFO text | 优先级 text | 增量 | FIFO data | 优先级 data | 两版 bss |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 基线 | 2,635,182 | 2,653,918 | 18,736 | 14,561 | 14,609 | 282,864 |
| Actuator | 2,657,826 | 2,675,018 | 17,192 | 14,561 | 14,609 | 282,864 |
| Monitor | 2,659,370 | 2,676,578 | 17,208 | 14,561 | 14,609 | 282,880 |
| Gateway × 1 | 2,655,098 | 2,672,862 | 17,764 | 14,705 | 14,753 | 282,864 |
| Gateway × 3 | 2,654,922 | 2,672,670 | 17,748 | 14,993 | 15,041 | 282,864 |

单位为字节，按 GNU size 的 ELF 分组。优先级配置的 data 均多 48 字节。Gateway 从 1 扩到 3 个工作者时 data 多 288 字节，包含两个额外的静态工作槽。工作任务栈和堆分配不计入这个差值。text 包含 OSTD、运行时和探针，受泛型实例化及链接裁剪影响。不能用表中差值推算 MCU 的 Flash 或 RAM，也不能据此估计 TCB 行数。

## 结果与研究点

- 两种策略共 10 个镜像、12 次启动。三个任务按 1、2、3 的顺序创建，优先级依次为 1、3、2。默认 FIFO 实际执行 123，优先级版 231。相同应用无需修改 OSTD 或复制执行帧。混选 monitor 和 actuator 触发显式编译错误，另伴随同名处理函数重复定义的诊断。该负例只覆盖角色互斥。
- IRQ 探针先让高优先级任务阻塞，再由定时器在相对第 2 tick 唤醒它。根任务持续计算至相对第 8 tick，期间只访问原子变量，随后显式让出。检查 `before_yield` 可分辨是否提前运行。实测所有启动均为 false。优先级影响派发顺序，但本实验不能据此承诺中断返回时立即切换，也不能给出一般的最坏响应界。
- Monitor 在一个模拟耗时采样段内由定时器发布优先事件。已有另一个普通样本等待，当前采样结束后优先事件先执行。例如 FIFO 记录开始 10、到达 12、结束 16、派发 16。这里测到的 4 tick 等待来自测试设置，不能当作固定调度开销。普通事件只保留前 16 条时间记录，时间单位是本地 1 kHz 回调计数，未校准为宿主墙钟。
- Actuator 每种策略检查 1,015 次事件派发，包含连续 250 组开、开、关、关。相同派发点的局部变量地址保持一致，未观察到逐轮积累的栈帧。该方法无法揭示处理函数内部的峰值或中断栈深度。
- Gateway 每个策略各跑两种工作线程数量。单工作者接收 1,002 帧，其中包含一个坏帧、一个逐字节发送的二进制样例及 1,000 个顺序编号请求。三工作者另有 6 帧联动数据，任务分布为 342、333、333。两种宽度都检查唤醒数等于总帧数、拒绝一次超容量请求后可继续处理，逐字节核对输出及顺序。联动结束后先停掉 Monitor 和 Actuator，再保留 Gateway 做压力测试，减少串口空轮询对虚拟机的影响。

### 下一步的检验条件

当前证据支持单核、静态选择的事件和线程组合。若目标场景要求高优先级事件的等待时间短于最长采样处理段，应固定输入、逐渐拉长低优先级处理段，比较显式派发、分段让出和受控抢占的延迟及栈峰值。若分段让出已满足期限，就没有足够依据为此扩大 OSTD 可信接口。

按方案，下一阶段 P2 可以围绕外设独占句柄、任务生命周期和静态内存池设计非法组合实验，观察失败后状态是否仍可核对。此处为 P1 时的判断，后续范围见文首。
