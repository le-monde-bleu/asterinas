# OSTD IoT 原型开发追踪

## 当前路线 · 优先复用现有 OSTD

目标是运行在现有 OSTD 支持平台上的 **IoT 网关和边缘计算设备**。主线不再安排 Cortex-M、无 MMU 后端或无堆内核移植。沿用独立的 `iot-os/` 工作区。Monitor 和 Actuator 继续提供端到端联动负载，可由独立镜像或宿主模拟，设备端固件不属于本项目的交付范围。

- **平台顺序**。先完成 x86-64 QEMU/KVM 网关，再按实际设备需求选择 ARM64 或 RV64 的虚拟平台。LoongArch64 作为候选。当前仅 x86-64 通过本项目的回归。其他架构要重新检查启动配置、UART、时钟、网络设备、预算链接脚本和工具链，具体板卡另需实机验证。
- **复用原则**。优先用原版 OSTD 的任务、同步、内存、时钟和设备接口。调度策略、协议处理、资源账本和验证逻辑优先在上层 Safe Rust 实现。通过历史提交保留 P2 的 `assembly` 扩展作为对照，不把新增底层机制作为默认路线。对每项差异分别记录功能、依赖和安全保证，尤其不能把上层串口句柄约定等同于禁止访问原始串口。
- **P3 网关数据路径**。已完成原版 OSTD 对照与串口回归，下一步连接虚拟网卡与宿主 UDP 端点。以带序号的传感数据、控制请求和应答完成双向联动。检查突发、畸形、重复、超时和队列饱和后的恢复。当前 [OSDK 配置](OSDK.toml) 和 [测试脚本](board.py) 都关闭网卡，固定报文翻译仅作回归基线。
- **P4 边缘混合负载**。让周期采样、控制请求和批量上报竞争同一网关的 CPU 和缓冲区。比较 FIFO、优先级、不同工作线程数与背压策略，测量吞吐、控制请求尾延迟、超时、丢弃和内存峰值。
- **P5 跨平台验证**。在选定的第二个现有 OSTD 后端回放相同输入，分开报告模拟器和实机结果，比较资源、平台适配量及可信依赖变化。

以下按时间保留既有实验。旧路线中的 MCU、共享栈抢占计划不再作为后续验收条件。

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
