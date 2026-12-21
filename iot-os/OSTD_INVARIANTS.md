# IoT 内核安全不变量与接口约束台账

适用范围为 Asterinas `5b86e0fe3` 的 OSTD 0.19.0，单 CPU QEMU 下的 x86-64 COM1 和 ARM64 virt PL011。P5 补充 ARM64 条件和差异。下表根据源码和接口建立，回归只覆盖调用路径。没有形式化证明、SMP 压测、越界故障注入或硬件验证。

三组编号独立维护。Inv. 沿用论文编号，IoT-Inv. 是本项目提出的约束，S 是接口使用记录。相同数字没有对应含义。

## 一、Asterinas 原始安全不变量与继承关系

依据 Peng 等人的《ASTERINAS: A Linux ABI-Compatible, Rust-Based Framekernel OS with a Small and Sound TCB》（USENIX ATC 2025，PDF 第 7–9 页）。下表按当前调用路径分类。直接依赖指内核直接使用受该性质保护的执行、任务或设备接口，间接依赖指经栈或堆分配路径使用。继承以当前 OSTD、底层分配器和平台满足相应契约为前提。论文的论证不能代替对本版本和硬件配置的验证。

| 论文编号与原始保证 | 当前关系 | 使用路径、证据与边界 |
| --- | --- | --- |
| Inv.1 新分配的 Frame 或 Segment 来自当前未使用的内存 | 间接 | S3 的[内核栈](../ostd/src/task/kernel_stack.rs)通过 FrameAllocOptions 申请 Segment。S11、S12 通过大槽和 Slab 依赖帧分配路径，未独立验证所有物理区间互斥 |
| Inv.2 OSTD 客户端不能篡改内核态 CPU 状态 | 直接 | S2、S4、S5、S7 通过任务切换、IRQ 与抢占守卫操作 CPU。策略只能提出调度决策，实际切换由 OSTD 执行 |
| Inv.3 外设不能篡改内核态 CPU 状态 | 有条件 | S7、S8 与 S13 的时钟、串口和轮询网卡测试未覆盖恶意设备注入中断。引入外设时需核对中断路由与重映射 |
| Inv.4 OSTD 客户端不能篡改敏感内存 | 直接 | S2、S3、S9 通过任务和栈抽象使用内核对象。合法 API 仍可修改业务状态，组件间没有独立地址空间 |
| Inv.5 用户程序不能篡改敏感内存 | 当前不涉及 | [入口](src/lib.rs)创建内核任务，[Gateway](src/workloads/gateway.rs)直接调用 iot_apps。引入用户态后需重查地址空间、用户缓冲区访问与陷入返回路径 |
| Inv.6 外设不能篡改敏感内存，包括 I/O 内存 | 有条件 | S8 覆盖串口，S13、S15 通过端口或 PCI I/O 窗口读写网卡片上 RAM。接入 DMA 设备前需核对实际 IOMMU 配置、可访问区间和映射撤销，当前无恶意 DMA 验证 |
| Inv.7 OSTD 客户端不能篡改敏感 I/O 内存或端口 | 直接 | S8 使用[串口接口](../ostd/src/arch/x86/serial.rs)。OSTD 允许调用公开的 SERIAL_PORT，S13 依赖 OSTD 排除敏感端口。S15 记录 ARM64 MMIO 和串口例外，角色授权另见 IoT-Inv.2、3 |
| Inv.8 同一 Task 在任意时刻最多在一个 CPU 上运行 | 直接 | S2 的[切换路径](../ostd/src/task/processor.rs)原子占用任务。单核回归不能验证跨核互斥，S10 的队列一致性另由上层维护 |
| Inv.9 HeapSlot 及其派生对象不能比所属 Slab 活得更久 | 按配置 | 未开启自定义堆时，S2、S9 的 Arc、Box 经[默认分配器](../osdk/src/base_crate/main.rs.template)分配。此条适用于来自 Slab 的槽，默认堆未独立验证回收路径。S11 的逐页配置只分配 LargeSlot。S12 的 Slab 配置直接依赖此条，需维持 IoT-Inv.11 |
| Inv.10 只有 HeapSlot 满足大小和对齐要求才能创建对象 | 按配置 | 默认配置下 S2、S9 依赖[堆分配器](../osdk/deps/heap-allocator/src/allocator.rs)和 [HeapSlot](../ostd/src/mm/heap/slot.rs) 的布局契约。S11 自定义堆直接依赖 OSTD 的槽检查与 Inv.1 的页分配前提。Gateway 固定字节池另见 IoT-Inv.7、8 |

## 二、IoT 新增安全约束

上层四个 crate 禁止 unsafe。内存安全仍依赖 Rust 工具链、OSTD 与底层实现。若要保证角色授权和任务状态完整性，还需信任上层适配器、资源账本和构建时的依赖限制。下表区分类型、授权、状态完整性与活性要求，列出的测试仅覆盖已有样例。

| 项目编号与要求 | 实施机制和相关接口 | 现有证据及限制 |
| --- | --- | --- |
| IoT-Inv.1 组件输入输出类型与所需能力相容 | [配方](src/recipe.rs)通过 Rank、Stage 和 Trait 约束组合，S9 的运行时元数据另行检查 | [组合测试](results/assembly/combinations.txt)拒绝错误类型。类型相容无法保证业务语义正确 |
| IoT-Inv.2 组件只使用授权资源 | S8 通过 API 传值，限制应用和策略的直接依赖 | [编译拒绝记录](results/assembly/boundary.txt)覆盖当前依赖图。内核仍能直接访问 SERIAL_PORT，需审查依赖变化和句柄转交 |
| IoT-Inv.3 同一独占资源不得重复授予 | S8 由 [Lease](src/assembly.rs) 检查设备位冲突，Port 持有凭证 | [冲突拒绝](results/refactor/trace.txt)仅覆盖受管入口。早期日志共享 TX，未保证整帧独占 |
| IoT-Inv.4 每个任务只有一个合法状态，退出后不得重新派发 | S1、S2、S10 由 Tasks 管理就绪、运行、等待和退出 | [退出记录](results/assembly/delta.txt)覆盖单核回调顺序，新增任务入口须重新检查 |
| IoT-Inv.5 调度结果必须属于当前就绪集合 | S2、S10 由[调度器](src/scheduler.rs)复核下标和 Ticket 后提交 | [组合测试](results/assembly/combinations.txt)覆盖选择规则，不能推出公平性 |
| IoT-Inv.6 切换策略保持任务集合和状态，失败保留原状态 | S1、S4、S10 在锁内检查迁移顺序是就绪集合的合法排列及容量足够 | [迁移与回滚记录](results/refactor/trace.txt)未覆盖多核并发迁移 |
| IoT-Inv.7 活跃缓冲区满足范围、对齐和互斥要求 | S4 下 Pool::commit 复核布局、位图和代次 | [放置策略测试](results/assembly/combinations.txt)仅针对 256 字节池，未替换通用堆 |
| IoT-Inv.8 过期方案和异池凭证不得生效，回收后不得复用凭证 | S4 下核对 epoch 和 owner，release 成功时消耗 Block 并清零 | [过期拒绝记录](results/refactor/trace.txt)和[实现](src/assembly.rs)。代次检查针对分配提案，已发放的 Block 依赖所有权 |
| IoT-Inv.9 请求和响应各自只被对应消费者取走一次 | S4–S6 的[信箱](src/workloads/gateway.rs)每工作线程限制一个在途请求，先写后唤醒，取出后清空 | [工作线程往返](results/assembly/trace.txt)未穷举交错。缺少生产者仍可永久等待 |
| IoT-Inv.10 关中断或持锁期间的策略与回调须有界且不得阻塞 | S4、S5、S7、S10 限定关键路径，按实现审查 | 属于活性与响应要求。[IRQ 记录](results/assembly/delta.txt)不能证明执行时间上界，Trait 无法排除无限循环 |
| IoT-Inv.11 存在活动槽时保持所属 Slab 存活，每页只由一个大小类的一处状态持有 | S11、S12 在同一把锁下转移所有权，仅回收空页，配方固定槽映射 | [回放](results/heap/heap.txt)覆盖跨页、打孔重填、缓存复用。计数平衡不能证明所有交错下的正确性 |
| IoT-Inv.12 只将完整合法的 UDP 请求复制到有界队列，拒绝项不改变应用状态 | S13 限定端点、长度和操作范围，四槽满时回复 busy | [帧测试](tests/wire.rs)与[端到端回放](tests/udp.py)不保证底层网络无丢包 |
| IoT-Inv.13 P3 每次启动中只执行严格递增的有效序号 | S13 缓存最后一条请求与应答，同号异值和旧序号拒绝 | [会话测试](tests/session.rs)覆盖最高序号，重启不保留状态，未做身份认证 |
| IoT-Inv.14 P4 每类只接收严格递增的有效序号，已满或拒绝时不推进水位 | S14 按类别验证与准入，8 个槽共用容量，任务按所有权取走工作项 | 只保证入队顺序，不承诺多线程按入队顺序完成，也不保证丢失应答后重放原结果 |
| IoT-Inv.15 每批结束时工作线程全部完成，采样待处理标记最多一个 | S14 在禁抢占期间初始化计数与发布任务，最后一个完成的线程唤醒接收任务 | 轮询和分段让出不保证截止期，未处理的采样触发会合并计数 |
| IoT-Inv.16 固定板级配置只允许预期网卡进入服务 | S15 在改写 PCI 地址与命令前检查设备标识和 I/O BAR 类型，使用预先指定的槽位 | 缺设备负例验证拒绝，标识不能证明外设可信，配置空间和地址表也不由 OSTD 验证 |
| IoT-Inv.17 每个已准备的任务入口只消费一次 | S16 按序初始化，失败逆序回滚，入口返回释放守卫 | 任务槽号不提供跨代授权，底层栈另由 OSTD 回收 |
| IoT-Inv.18 路由必须同时具备对应上下文、请求类型和号码 | S17 检查类型约束及号码，错配不运行注入器和例程 | 受信任的内核负责正确标注上下文 |
| IoT-Inv.19 RV64 只使用约定的串口和 PCI 寄存器窗口 | S18 使用 IoMem 及板级绑定，网卡身份检查沿用 S15 | 固件共享 UART，未覆盖实板和多核 |
| IoT-Inv.20 分级选择只使用当前就绪票据 | S19 在同一锁内维护分级索引，按票据改优先级 | 陈旧票据拒绝，不保证任意策略无饥饿 |
| IoT-Inv.21 同一事件由单一执行者按注册表顺序处理 | S20 独占表与状态，工作线程最多一个请求在途 | 不支持并发撤销正在执行的函数 |
| IoT-Inv.22 伙伴块独占且可按原层级回收 | S21 先复核底层池权限，再提交分裂或合并 | 只管理网关池，不能推出物理页连续性 |
| IoT-Inv.23 配方、目标与编译功能一致 | S22 生成绑定、类型和功能断言、依赖审计 | 假定构建环境可信，运行时授权由内核复核 |
| IoT-Inv.24 外部构件只能声明公共 API 依赖 | S23 完整清单白名单、可信副本和实际编译图 | 依赖受控构建，不能替代宿主沙箱 |
| IoT-Inv.25 外部策略不能直接提交调度或内存状态 | S23 候选、区域和输出容量复核 | 不承诺公平性和进度 |
| IoT-Inv.26 外部上下文权限受借用和授权限制 | S23 线程与事件接口分离，传感器逐次复核 | 不隔离已经取得的数据 |
| IoT-Inv.27 调度建议必须指向同一就绪快照中的有效票据 | S24 两次复核 | 单核，回调必须返回 |
| IoT-Inv.28 动态创建遵守槽位和终结约束 | S24 同一任务控制器 | 不承诺 panic 后恢复 |
| IoT-Inv.29 外部建议不能直接分配 Gateway 帧 | S24 复核范围、回退与提交 | 仍需满足容量前提 |
| IoT-Inv.30 选中集合与构建输入一致 | S24 统一生成和依赖审计 | 信任主机与工具链 |
| IoT-Inv.31 模拟传感器逐次授权 | S25 周期事件采样 | 依赖时钟进展 |
| IoT-Inv.32 请求与结果一一对应 | S25 槽位与谓词等待 | 单一提交者 |
| IoT-Inv.33 工作线程无自由发包权限 | S25 限定应答 | 不保证内容可信 |

## 三、OSTD 接口依赖与调用约束

| 编号与 OSTD 保证 | IoT 使用点与调用条件 | IoT 自己必须维持的约束 | 验证与缺口 |
| --- | --- | --- | --- |
| S1 [调度器注册](../ostd/src/task/scheduler/mod.rs) 只接受一次初始化，重复注入会断言失败 | [启动](src/lib.rs) 在创建任务前安装 [Policy](src/scheduler.rs)，启动时断言单核 | 迁移只改变队列策略，保持当前任务和等待集合，正确处理 Spawn、Wake、Exit。OSTD 不验证优先级、公平性和队列容量 | ORDER、MIGRATED 和迁移失败回滚。没有触发重复安装断言 |
| S2 [任务切换](../ostd/src/task/processor.rs) 关本地中断完成切换交接，原子占用标志阻止同时运行同一任务，切出后才解除占用并释放前一任务引用 | [运行队列](src/scheduler.rs) 用 Arc 持有任务，由 OSTD 实际切换 | Ticket 新鲜性、唯一入队和阻塞状态由 [Tasks](src/assembly.rs) 检查。重复选择可能让切换一直等待 | 任务派发、退出、唤醒和旧票据拒绝。单核测试不能验证跨核互斥 |
| S3 [任务创建](../ostd/src/task/mod.rs) 使用[独立内核栈](../ostd/src/task/kernel_stack.rs)，栈映射两侧各预留两页保护区 | 通过 TaskOptions 创建线程，配置每栈 128 页 | 控制任务数、栈深和内存预算。保护页不保证捕获跳过保护区的越界，也不提供组件地址空间隔离 | 启动、栈探针与链接预算。未测实际栈高水位，未将保护区虚拟地址跨度算成驻留 RAM |
| S4 [SpinLock](../ostd/src/sync/spin.rs) 的守卫排他访问内部对象，[关中断守卫](../ostd/src/irq/guard.rs) 限定本地 IRQ 屏蔽范围 | [调度器](src/scheduler.rs) 使用 disable_irq 锁，普通线程的 [Gateway](src/workloads/gateway.rs) 使用 SpinLock，锁外等待 | 不在锁内阻塞、递归获取或执行无界策略。锁保护临界区，跨临界区的池快照仍须复核 | FIFO、优先级、并发工作线程及过期快照测试。无死锁自由证明 |
| S5 [禁止抢占守卫](../ostd/src/task/preempt/guard.rs) 在持有期间禁止本 CPU 普通内核抢占，释放时恢复相应计数 | [Gateway](src/workloads/gateway.rs) 批量投递期间持有，等待结果前释放 | 不能据此推导 IRQ 被屏蔽或跨核互斥。每工作线程只有一个在途请求 | 单线程和三线程 POOL、WORKER、FRAMES 记录 |
| S6 [WaitQueue](../ostd/src/sync/wait.rs) 在登记等待者后复查条件，只有条件返回 Some 才返回对应结果。Waiter 销毁时关闭唤醒端 | [Gateway](src/workloads/gateway.rs) 先在锁下写信箱，再唤醒，消费者在条件内 take。中断探针使用原子条件 | 唤醒不保存业务消息，调用方维持信箱所有权、条件可见性与生产顺序 | 工作者往返与 IRQ 探针。未穷举时序，缺少生产者仍可能永久等待 |
| S7 [时钟回调](../ostd/src/timer/mod.rs) 在注册 CPU 的时钟中断中执行，遍历回调时本地 IRQ 关闭 | [事件入口](src/workloads/events.rs) 和 [探针](src/lib.rs) 只发布原子状态或唤醒，不在回调内等待 | 控制回调时间、处理事件合并。注册回调不保证响应期限 | EVENT、IRQ、SLICE。到达时间与实际调度时间分开观察 |
| S8 [x86 串口](../ostd/src/arch/x86/serial.rs) 预留 COM1 寄存器范围，通过 Once 发布设备，以关中断自旋锁串行化对该对象的访问 | [Port](src/platform/ostd/serial.rs) 绑定前检查初始化，读写逐次加锁 | 寄存器预留不限制公开对象的调用者。角色独占依赖 Lease、组件依赖审计和内核遵守入口约定。早期日志共享 TX，单字节锁不保证整帧原子性 | UART、三种角色的串口往返和编译拒绝测试。未验证其他板卡、DMA 或恶意内核 |

[串口及调度记录](results/refactor/trace.txt) · [宿主与链接检查](results/refactor/verification.txt) · [组件边界](results/refactor/boundary.txt)

### 2026-12-19 · 细粒度组装复核

本轮在同一版 OSTD 上增加了对任务附加数据和调度回调顺序的显式依赖。S9、S10 是对原有接口的补充记录，未给 OSTD 添加功能。

| 编号与 OSTD 保证 | 使用位置和前提 | 失败后果和边界 | 证据 |
| --- | --- | --- | --- |
| S9 [TaskOptions::data 与 Task::data](../ostd/src/task/mod.rs) 以 Box 保存满足 Any + Send + Sync 的任务数据，读取时借用与任务绑定 | [recipe::task](src/recipe.rs) 为根任务、探针和工作线程构造相同的 Metadata 类型。[调度器](src/scheduler.rs) 在派发提交后调用 OnDispatch，计数用 Relaxed 原子，仅作统计 | OSTD 没有保证 data 的具体类型。遗漏初始化或混用不同 Record 会使 downcast 失败，当前封闭任务集合按断言停止。计数不参与同步，可能回绕 | [类型布局](results/assembly/layout.txt)、[启动记录](results/assembly/trace.txt) 中 counted 和 combined 的根任务计数，未注入错误类型的真实内核任务 |
| S10 [LocalRunQueue 的调用约定](../ostd/src/task/scheduler/mod.rs) 在退出时先以 Exit 更新当前任务，移除后再选后继。enqueue 的返回值请求重新调度，时钟路径依赖当前 CPU 上启用的回调 | [Queue](src/scheduler.rs) 在锁内区分 Wait 和 Exit，选取时消费退出标记，即使就绪集合为空也清除。先在只读候选上选下标，再将合法 Ticket 提交给 Tasks | IoT 必须保证本地队列一致、退出后不再运行旧任务、等待仍允许唤醒。错误的后继选择可能饥饿，错误的请求时机可能延迟响应。请求不保证当场切换 | [组合决策](results/assembly/combinations.txt)、[退出顺序与 IRQ 记录](results/assembly/delta.txt)。仅验证单 CPU 和现有回调序列 |

本轮沿用 S1–S8。S1 的注册点仍唯一，切换策略不重新注入调度器。S2、S3 的物理切换与栈映射没有变化。S4 下新增的策略函数在关中断锁内运行，仅使用已审查的有界实现，Trait 无法排除阻塞或无限循环。S5、S6 仍限定 Gateway 的批次投递与信箱等待。S7 时钟钩子只决定是否请求调度。S8 继续通过 Port 访问 UART，服务链仅获取消息值，依赖白名单沿用[组件边界测试](results/assembly/boundary.txt)。

本轮的 Rank 约束、Stage 输入输出类型相容、区域代次检查、选择下标复核和按位路由分别由 Rust 与 IoT 代码保证。在迁移至多核、增加外部任务、调整 OSTD 回调顺序或开放动态插件前，必须重新核对 S1、S2、S4、S9、S10 及无界执行风险。

### 2026-12-19 · 队列存储与实验堆

沿用 S1、S2、S4、S9、S10。队列组件须保持 IoT-Inv.4–6，并满足 IoT-Inv.10 的有界性要求。就绪队列的快照、删除与重新入队均在同一运行队列锁下完成。Packed 与 Ring 的逻辑顺序、有效长度和迁移前后的成员一致性由 IoT 内核负责，OSTD 无法检查自定义后端的行为。[宿主验证](results/queues/verification.txt) 与[镜像记录](results/queues/trace.txt)仅覆盖当前有界单核配置。其余 S3、S5–S8 沿用原有路径。

### S11 全局堆分发与槽所有权

- **源码与使用场景**　原版 OSTD 0.19.0 的 [AllocDispatch](../ostd/src/mm/heap/mod.rs)、[HeapSlot](../ostd/src/mm/heap/slot.rs)、[注册宏](../ostd/libs/ostd-macros/src/lib.rs)。[内核配方](src/recipe.rs)在构建时一并选择全局堆对象与槽映射。默认使用 OSDK，开启 heap-pages 或 heap-slab 时由 [Safe Rust 分配器](src/platform/ostd/heap.rs)覆盖。
- **OSTD 保证**　安全构造接口负责从底层分配有效槽。大槽由整页支持，释放接口消费槽。OSTD 在返回裸指针前核对映射尺寸、请求大小和实际地址对齐。释放时 OSTD 按指针和同一 Layout 的映射重建 HeapSlot，再调用上层 dealloc。裸指针与 GlobalAlloc 的 unsafe 代码保留在 OSTD 内。
- **实现者义务**　同时注册对象和稳定的 const 槽映射，保证分配和释放使用相同的槽种类及大小。分发器的尺寸检查不能代替种类匹配。禁止在分配回调中递归申请堆内存，避免展开、死锁和依赖未初始化的服务。需要针对可用内存、对齐、并发及失败路径另做验证。无映射或返回不匹配会触发终止。
- **验证及边界**　[强符号与计数](results/queues/heap.txt)验证了启动及两种标准容器路径。未测试多核、低内存故障、长期碎片或运行时切换。更改 OSTD 分发、OSDK 链接模板、页大小或槽映射时重新检查。

### S12 通用堆的 Slab 生命周期

- **依赖**　沿用 S4、S11 和论文 Inv.1、9、10，新增 IoT-Inv.11。原版 OSTD 的 [Slab](../ostd/src/mm/heap/slab.rs) 跟踪活动槽数，归还时检查归属，销毁非空页会 panic。[帧链表](../ostd/src/mm/frame/linked_list.rs)管理帧的链表成员关系。
- **内核责任**　[大小类](src/platform/ostd/heap.rs)持有部分占用、已满、空闲备用三种状态的页。操作期间临时移出链表，归还按槽地址定位所属页，依活动数重新入表。空页可立即释放或每类保留一页。槽大小小于一页才允许进入 Slab 路径，注册映射和分配共用 classify，避免回收时误判种类。
- **上下文**　SpinLock 配合 LocalIrqDisabled 保护小槽状态。锁内仅读取策略常量，不调用应用，不使用动态容器保存元数据。必须复核下层帧申请和释放不会重入全局堆，否则可能死锁。IoT-Inv.10 仍需审查关中断时长，不能由锁推导时延上界。
- **证据**　[探针](tests/heap_probe.rs)检查两个部分占用页的选择、释放及容器数据。[链接记录](results/heap/heap.txt)区分原版弱符号与配方强符号。逐页配置不依赖 Slab 生命周期。未覆盖 SMP、耗尽、长期碎片和超页对齐终止路径。变更槽种类、页大小、锁序或缓存策略时重新验证。

### S13 P3 网卡端口与 UDP 边界

- **沿用**　S1、S2、S7、S8 和 IoT-Inv.2、3。网卡在普通任务上下文轮询。沿用 OSTD 时钟回调维护 tick，回调不解析网络报文。网卡请求不经过串口。测试结束信号由持有串口凭证的本地任务读取。
- **Inv.7**　[网卡驱动](src/platform/ostd/nic.rs)持有设备位 16 和 17 个独立的 [IoPort](../ostd/src/io/io_port/mod.rs)。[端口分配器](../ostd/src/io/io_port/allocator.rs)排除已登记的敏感区并检查普通 acquire 的区间占用，依赖平台正确列出敏感端口。启动时再次申请 0x300 必须失败。句柄释放后可以重新申请。端口独占不确认设备身份，板级端口和寄存器表须与 QEMU 参数一致。策略和应用 crate 不依赖 OSTD，直接拥有 OSTD 访问权的其他内核代码仍需审查。
- **Inv.3、6 的条件**　网卡中断屏蔽，采用 8 位端口复制。NE2000 的 remote DMA 在板载 RAM 中寻址，驱动没有传递客体物理地址。未验证恶意设备、中断注入或 IOMMU 隔离。更换总线主控 DMA 网卡须重新核对映射、缓冲区归属、设备停止和撤销顺序。
- **上层责任**　Inv.4 支持通过安全接口处理内核对象。OSTD 不识别网络协议和序号。IoT-Inv.12、13 由[帧解析](src/workloads/net/wire.rs)、[接收循环](src/workloads/net/mod.rs)与[会话](src/workloads/net/service.rs)实现。若接入多个控制端，必须重新设计身份、会话和重放窗口。固定地址与回环转发都不能认证发送者。

### S14 P4 混合负载的任务、队列和采样

- **沿用接口**　[执行路径](src/workloads/net/mixed.rs)复用 S1–S7、S11–S13。论文 Inv.2、4、8 依赖 OSTD 的任务调度、对象访问与单任务运行约束。Inv.1、9、10 仍适用于 Slab 分配，Inv.7 仍依赖端口分配器。未新增 OSTD 接口，网卡仍走 S13 的轮询路径。原有单核和可信板级配置假设不变。
- **锁与所有权**　[队列](src/workloads/net/admission.rs)只保存已复制的请求及应答地址。SpinLock 保护队列、网卡与执行器，各自独立。工作项出队即转移所有权，慢处理、显式让出、等待均在锁外。工作线程不持有 IoPort，发送函数在网卡锁内执行有限长度复制。此路径不在中断回调中使用普通自旋锁。若改成网卡中断驱动，必须复核 IRQ 重入和锁序。
- **批次**　同一时刻只有一批。接收任务在禁止普通抢占时设置剩余工作线程数并发布就绪标记，释放守卫后才等待。工作线程用 WaitQueue 复查原子条件，每个线程每批减一次计数。最后一个线程完成并唤醒接收任务后复核队列为空。禁抢占不提供跨 CPU 互斥。此处的 8 槽只限制已准入的批次，不保证外部网络无丢包。
- **采样与活性**　时钟回调只记录最早待处理的 tick、唤醒采样任务或累计合并次数。采样任务在普通任务上下文执行 Monitor 和 Actuator。直方图记录观察到的唤醒滞后，未覆盖回调未触发的硬件时钟，也不能证明响应上界。采样计数和堆页计数是观测量。长期运行需重新评估计数回绕、过载和忙等。
- **证据**　[准入参考模型](tests/admission.rs)与[端到端测试](tests/mixed.py)核对队列容量、拒绝、应答匹配、工作量及恢复。P4 使用版本 2 的分类序号。与 P3 版本 1 的单会话去重语义分开验收。未验证多核、跨启动重放防护和恶意端点。

### S15 P5 ARM64 板级接口

仅适用于 QEMU virt、highmem=off、GICv3、单 CPU 和固定 PCI 拓扑。继承 S1–S14 的上层条件，S8、S13 需区分架构。新增 IoT-Inv.16。

| 范围 | 依赖的保证与调用条件 | 上层责任、证据与限制 |
| --- | --- | --- |
| 论文 Inv.2、3、8 | [ARM 平台初始化](../ostd/src/arch/arm/mod.rs)建立异常处理、GIC 与计时器。[GICv3](../ostd/src/arch/arm/irq/chip/gicv3.rs)预留中断控制器 MMIO。实际任务上下文切换和 IRQ 屏蔽仍在 OSTD 内 | 复跑 S1–S7 的调度、迁移、退出、时钟和等待队列路径。每端只启用一个 CPU，未验证 SMP、恶意中断或实时上界 |
| Inv.4、7 与 S8 | [PL011](../ostd/src/arch/arm/serial.rs)通过设备树寻找串口，持 SERIAL_PORT 锁收发。角色凭证沿用 [Port](src/platform/ostd/serial.rs) | 原版 PL011 初始化明确标注地址尚需在 I/O 内存分配器预留。不能由该锁、Lease 或安全 Rust 推出物理寄存器全局独占。应用和策略 crate 仍不直接依赖 OSTD，内核须审查其他映射 |
| Inv.6、7 与 S13 | [ARM MMIO 可分配区](../ostd/src/arch/arm/io/mod.rs)依赖启动内存描述和敏感设备预留。[IoMem](../ostd/src/io/io_mem/mod.rs)管理已分配区间，VmIoOnce 核对范围与对齐 | [绑定](src/platform/ostd/nic.rs)只在初始化期间持有 00:01.0 配置页，32 B I/O 窗口随网卡存活，重复申请窗口必须失败。配置页释放后仍需保证其他内核代码不重新配置该设备。驱动只开启 I/O 解码，检查总线主控关闭，不传客体物理地址。未验证 DMA 隔离和恶意外设 |
| S11、S12 与 Inv.1、9、10 | 两端使用同一全局堆映射及 Slab 生命周期约束 | 启动存量随架构变化。比较测量窗口的分配、释放和增量页数，单独列出峰值。帧隔离仍依赖原版 OSTD |
| 启动与关机 | [PSCI](../ostd/src/arch/arm/power.rs)的 SystemOff 不传递 ExitCode。x86-64 使用调试退出装置 | 正例同时要求协议校验、IOT DONE 和正确进程状态。ARM64 无网卡负例要求拒绝标记、不出现 READY 或 DONE、无 panic 并正常关机。仅检查进程状态可能误判 |

[缺网卡测试](tests/no_nic.py)与[跨平台回放](tests/cross.py)只验证以上具体配置。更换设备树、固件、ECAM、桥窗口、BAR、CPU 数、网卡型号或启用设备中断与 DMA 时必须重审。

### S16 P6 控制块、创建与终结

沿用 S1–S4、S6、S10 和 Inv.1、Inv.8。原版 [TaskOptions](../ostd/src/task/mod.rs) 将入口封装为一次性闭包，单独持有 data。build 成功后 spawn 才启动任务。OSTD 负责底层任务、栈与切换，[IoT 控制器](src/lifecycle.rs)负责以下约束。

- 先占位，再校验属性，最后构造 [Record](src/recipe.rs) 和 OSTD 入口。位图原子更新给出当前未占用槽位，容量与调度器共用 LIMIT。守卫跟随入口闭包移动。链中后续步骤失败会丢弃已创建的守卫，正常返回按相反次序执行终结器。拒绝发布时丢弃闭包，不能执行用户入口。
- 槽号允许重用，仅供记录。队列仍使用 Ticket 和 Task 身份判断新鲜性。槽位覆盖到任务函数返回，早于 OSTD 完成底层退出和最终释放 Arc。根任务负责创建，IRQ 不创建任务。将来若支持并发创建或外部强制退出，需要重新核对容量、退出时序与回收。关机和 panic 中止不承诺执行析构。
- [专项测试](tests/services.rs)注入各级失败，模拟未启动即丢弃。在 QEMU 内核路径中核对六次正常终结、缺属性回滚、根任务仍存活。未强制制造底层栈分配失败。CLOSED 统计成功初始化的守卫销毁次数，不能推断物理页已经释放。

### S17 P7 内核服务路由

沿用 S5–S7。OSTD 提供定时器上下文、条件等待和唤醒。[Dispatcher](src/dispatch.rs) 以执行上下文、请求类型、服务号联合匹配。缺少 Route 或 Routine 的组合编译失败，不匹配的号码在执行注入器前按当前请求的映射检查。不同请求类型不依靠全局号码唯一性区分。

[内核映射](src/services.rs)的时钟路径只做原子更新和条件唤醒，未装配计数注入器。任务创建与让出要求 MayBlock，注入器对返回的 Result 错误也执行后置动作。事件上下文不能实例化要求 MayBlock 的例程。上下文类型由受信任的 IoT 内核选取，不能阻止内核主动构造 Thread、直调 OSTD 或在新例程中写入阻塞操作。应用与策略 crate 仍受依赖审计约束。新增服务需要复核实际调用上下文、持锁情况和最坏执行时间。

### S18 RV64 virt

沿用 Inv.7、S7、S13–S15。原版 [RISC-V OSTD](../ostd/src/arch/riscv/io/io_mem.rs) 与[通用 IoMem](../ostd/src/io/io_mem/mod.rs)负责受管区间申请和访问边界。当前 RISC-V 的 read_once 和 write_once 使用 volatile 操作，源码保留单指令实现的 TODO。这组 QEMU 测试不能证明编译后总能生成单条访存指令。设备树、寄存器布局、OpenSBI 初始化状态、PCI 地址和角色授权由部署配置及 IoT 内核负责。

- [UART](src/platform/ostd/serial.rs) 先申请 Lease 再申请 8 字节寄存器区间，失败时释放凭证。原版 [SBI 控制台](../ostd/src/arch/riscv/serial.rs) 仍可通过固件输出。IoMem 占用不能约束固件访问，也不保证与调试输出之间的整帧互斥。
- [PCI](src/platform/ostd/nic.rs) 固定检查 00:01.0、10ec:8029 和 I/O BAR，先验明设备再改写。沿用 S15 对 DMA、热插拔和配置页释放后的限制。通过 [SBI 关机](../ostd/src/arch/riscv/power.rs)退出，启动成功要同时核对业务回放、结束标记和进程状态。缺网卡时只接受明确拒绝且未发布 READY 的结果。
- 仅覆盖单核 QEMU virt。迁移到实板需要复核固件、串口时钟和寄存器间距、内存属性、PCI 拓扑和中断控制器。

### S19 P8 调度事件、分级与改优先级

沿用 Inv.8、S1–S5、S7、S10、S16。原版 [Scheduler 与 LocalRunQueue](../ostd/src/task/scheduler/mod.rs) 传递入队原因及 Tick、Wait、Yield、Exit。OSTD 负责上下文切换，选择谁运行及何时提出抢占请求由 IoT 内核负责。

- [调度器](src/scheduler.rs)在同一个关本地中断的调度锁下读取票据、调整优先级和重建[分级索引](src/policies/levels.rs)。非当前任务须有仍就绪的 Ticket。失效票据先拒绝再写入，调整后在下个调度点生效。原子优先级只负责内部可变性，单靠原子写入不能保证索引同步。
- 每层掩码中的位号只对当前就绪快照有效。入队、切换、迁移和优先级变更都复核索引。策略输出经成员与范围检查，再用原队列票据提交。运行时只绑定内核内置的有界处理器。变更策略、上限超过 8、引入外部回调、多核或改变 OSTD 回调顺序时需重审。
- [时间片](src/policies/quantum.rs)以有竞争的 Tick 为单位，派发或竞争消失会重置。到期提出重新调度请求，不能推出准确的墙钟时间、无饥饿或响应期限。验证覆盖真实抢占请求、就绪任务调优先级、过期拒绝及宿主参考选择结果。

### S20 P9 处理函数与执行模型

沿用 S2、S3、S6–S8、S16、S17。[注册表](src/registry.rs)由一个执行者独占，注册、替换、撤销要求可变借用，保留处理状态。越界、重复注册及缺失处理函数分别返回错误。表项是类型相同的函数指针，安装权限在内核。没有从串口载入任意函数或跨 CPU 热更新。

[事件入口](src/workloads/events.rs)在根任务内执行或把消息值交给工作线程。后者仅允许一个请求在途，先在锁中存入再唤醒。等待者通过 WaitQueue 条件重新检查并取走值。锁内不运行处理函数，不跨等待持锁。两条路径均由根任务独占 UART，定时器只发布原子状态。单生产者、单消费者和处理函数最终返回是前提。不能据此保证任意处理函数无阻塞或工作线程故障后自动恢复。

### S21 P10 分配算法与回收

沿用 Inv.1、S3、S4、S11、S12 及 IoT-Inv.7–8。[Fit](crates/components/src/lib.rs)仅查看 FreeRegions，以满足布局的连续空闲区为候选。内核持锁复核 epoch、布局和占用位后才提交。扫描次序和空间利用率不由 OSTD 保证。

[伙伴池](src/buddy.rs)维护 31 个树节点的空闲掩码，申请时先在局部副本中分裂，底层 Pool 成功提交才发布。回收时先由原池校验并清零，随后逐级合并空闲兄弟。Block 同时绑定原池、节点和请求长度，借用同时受池和凭证生命周期限制。此算法管理 256 字节网关缓冲池。全局堆另由 [Heap](src/platform/ostd/heap.rs) 将静态尺寸表映射到 OSTD 的 Slab 和大型槽，分配与释放必须使用同一尺寸表。新增 32、128、512 字节档位。更换尺寸、页大小或 OSTD 元数据约束时重测实际分配与释放。

### S22 P11 静态组装与构建来源

本轮未增加 OSTD 接口，沿用 S16–S21 的任务控制块、服务上下文、调度、事件表及全局堆约束。IoT-Inv.23 是上层构建与接入约束，OSTD 不解析配置。

- [配置解析器](tools/assembly.py)只接受内置实现、合法参数和获准的板级标识。配置文本不能直接成为 Rust 表达式或依赖路径。依赖环、静态冲突、重复绑定、容量与计时器依赖在主机端检查。设备存在性仍通过运行时探测确认。
- [SystemRecipe](src/system.rs)约束调度、记录扩展、队列存储、事件处理、放置及堆策略。生成类型只决定策略。任务所有权和队列票据继续由核心验证。堆分类与回收仍共用同一注册类型和槽位映射。启动时仍只在单 CPU 上安装一次调度器，未引入热替换内核入口。
- 编译期逐项核对功能位与目标架构。链接检查镜像跨度与静态预留。[配置拒绝](tests/config.py)包含错误存储类型和错配功能，[指纹与符号检查](tests/profiles.py)验证配方实际参与构建。客户端依赖白名单和 Safe Rust 限制不变。
- 主机工具、构件目录、生成目录、编译器、锁文件及 OSDK 属于构建信任假设。哈希用于复核实验来源，不能防御篡改构建树。该机制未为任意第三方代码建立隔离，也不能阻止已依赖 OSTD 的受信适配层直接调用底层接口。新的设备与运行时接口仍须独立审查。

证据见[拒绝日志](results/p11/config.txt)、[三平台对照](results/p11/delta.txt)和[开发追踪](README.md)。

### S23 P12 外部应用和策略

P12 没有新增 OSTD 接口。沿用 S16–S22 的任务、服务、调度、内存和静态组装约束。IoT-Inv.24–26 属于上层的构建或运行时检查。

| 使用位置 | 依赖的不变量与复核 | 尚存假设 |
| --- | --- | --- |
| [主机组装](tools/extensions.py) | 私有目录生成只依赖 iot-api 的客户端，使用框架固定的 crate 根和禁止 unsafe 的编译约束。比较完整清单、角色、锁和 API 快照，拒绝重命名、可选、构建、过程宏、条件及传递依赖。检查实际 Cargo 指纹及启动图 | 信任工具链、OSDK、框架、主机缓存和临时目录。Cargo 指纹依赖固定版本。Safe Rust 不隔离编译进程的文件读取 |
| [任务与调度](src/runtime.rs) | 复用 TaskOptions::data、单 CPU 抢占保护与 IRQ 锁。扩展值限定为 Copy + Send + Sync + 'static 且不超过 64 B。Chain 在发布前按槽位、秩和外部初始化顺序建链，失败释放已完成步骤，正常退出先终结外部属性。当前任务属性在锁内复制，解锁后再调用标签函数 | 初始化器在禁止抢占的发布区间内执行，须快速返回且不阻塞。任务异常终止、panic 或永不返回不在正常回收证明内 |
| 选择和事件处理 | 选择器在任务上下文对固定的三个秩给出顺序。对每一步索引判界，调度锁内只使用数值表、当前候选和经复核的票据。抢占与时间片只使用关联常量。事件注册表由执行者独占，调用之间才可替换。事件上下文不提供线程让出接口 | 有界批次的优先级顺序不等于任意动态任务的调度算法。不能由类型推出公平性或时延上界 |
| 服务和内存 | 共享原有 Dispatcher 和 Pool。服务号、参数和调用上下文由内核绑定。先验证放置建议，再提供暂存空间，业务错误也经过离开钩子和回收。保留首个 16 B 块测试占用拒绝。全局堆只读取常量，尺寸、空闲顺序、保留策略与配置必须一致。槽位映射和释放复用同一类型 | 堆算法不会在分配锁内调用外部函数。缓冲池权限不限制第三方通过标准分配接口消耗其他可用内存 |
| 上下文和输出 | 借用内核私有对象并只暴露[契约](crates/api/src/lib.rs)。事件或线程回调不能安全延长借用、复制核心所有权或取得网卡句柄。模拟传感器每次核验授权。即使外部准入策略放行，核心仍用受检索引控制容量 | 同地址空间，外部程序可复制读取的数据。无信息流控制、硬件隔离或服务可用性保证 |

构建信任面新增 Python 扩展工具、SDK 模板及其生成规则。内核运行时授权面新增任务属性桥接、锁外选择与策略适配、上下文、服务缓冲和输出复核。六个扩展 crate 参与镜像执行，其正确性会影响业务。没有新增第三方主机构建依赖。验证依据见[负例与回放脚本](tests/external.py)、[主机拒绝记录](results/p12/extensions/host.txt)及[三平台验收](results/p12/extensions/summary.txt)。

### S24 P13 前重构 · 同一配方与实时就绪候选

[基线 ba660fbe0](https://github.com/le-monde-bleu/asterinas/commit/ba660fbe09aa15fea65e9436fdb9e23eaaa235d7)。OSTD 和 OSDK 源码未改。继续依赖 S11、S12、S16–S23。S23 的三任务排序只描述历史版本，本节取代其选择时机与固定六包假设。以下 IoT-Inv.27–30 均为上层约束。

| 编号与实现 | OSTD 或语言提供的前提 | 上层检查、失效后果和证据 |
| --- | --- | --- |
| IoT-Inv.27 [候选复核](src/scheduler.rs) | [disable_preempt](../ostd/src/task/preempt/guard.rs) 的守卫增加本 CPU 的禁止抢占计数，不能跨线程转移，析构时减少计数。禁止抢占期间中断仍可能到达。沿用 S19 的单核和 IRQ 锁前提 | 在锁内复制就绪票据，锁外只交付托管任务的秩切片。由位置映射回票据，提交与派发时分别对照完整快照。越界选择退到首个托管候选，失效或无建议走内核队首。相同秩不代表相同任务。遗漏复核可能派发已离队任务。启动、主动让出及终结触发提议。中断路径只读受限常量，不执行外部选择函数。见[重复秩与动态任务](tests/mix.py)和[非法索引](tests/external.py) |
| IoT-Inv.28 [线程创建和终结](src/runtime.rs) | [TaskOptions::spawn 与 Task::yield_now](../ostd/src/task/mod.rs) 提供任务运行与让出。Rust 的借用约束临时上下文，Drop 仅在正常析构路径可靠 | 线程获得函数指针形式的创建入口，事件上下文没有它。创建仍经 [Dispatcher 与 Controller](src/services.rs) 领取槽、验证属性并安装守卫。成功初始化计入 LIVE，守卫负责终结。失败回滚，不将拒绝的任务发布到队列。根任务占用一槽。动态用例拒绝秩 255，四个初始任务与一个子任务完成五次终结。计数出错可导致提前退出或永久等待 |
| IoT-Inv.29 [Gateway 放置策略](src/policies/checked.rs) | 沿用 S21 的池锁与内存所有权。区域适配、代次和范围由 [IoT Pool](src/assembly.rs) 保证 | 锁外调用策略，先用快照验证布局与空闲范围，建议失效则用内置策略，再在锁内提交。放置建议不能授权实际写入。单个生产者、最多三个并发帧是回退后存在可用区域的前提。服务池采用拒绝语义。见 [usize::MAX 与正常放置](tests/bridge.py) |
| IoT-Inv.30 [工作区与审计](tools/project.py) | 依赖主机工具链和受信任框架，OSTD 不审查 Cargo 清单 | 版本 1 和 2 共享可信临时构建。已声明的包逐项审核，选中集合须与绑定图相符，只有选中的客户端进入工作区和锁文件。逐文件核对复制内容，固定禁止 unsafe 的客户端根。复核实际依赖和启动图，防止引入越权接口。见[组合验收](results/pre13/composition.txt)和[扩展负例](results/pre13/extensions/summary.txt) |

保留同一地址空间与单核限制。受信任代码仍包括内核适配层和设备工作负载。锁外提议期间仍禁止抢占，不返回的策略会影响整机进度。测试覆盖重复秩、拒绝和实际执行路径，未穷举中断交错，也未证明调度公平性、最坏时延或恶意客户端隔离。

### S25 P13 外部周期事件与 UDP 应答

基于 5d4457e5c 的 OSTD。沿用 S13、S15、S18 的设备约束，S16、S17 的任务发布和服务路由，S19、S20 的派发边界和 S22–S24 的依赖与票据复核。运行条件为单核、已初始化时钟中断、可信核心独占设备。以[输入摘要](results/p13/inputs.sha256)定位版本。

| 条目和入口 | OSTD 保证与前提 | IoT 责任、失败影响与验证 |
| --- | --- | --- |
| IoT-Inv.31 [周期事件](src/runtime.rs) | [定时器](../ostd/src/timer/mod.rs)在当前 CPU 注册回调，IoT 在 services::tick 路径递增本地计数。三端 arch::read_tsc 读取体系结构计数器，不保证同频 | 仅授权模拟传感器的事件模型可启用 1–1000 tick 周期。在任务上下文按差值等待，再按事件输入更新读数，sample 复核权限。等待时不能屏蔽时钟中断。停表或回调不返回会停滞，调度可使采样延后。计数器只用于观测。见[拒绝日志](results/p13/gates.txt)和[温度输出](results/p13/developer/riscv64/temperature/run.uart) |
| IoT-Inv.32 [工作线程交接](src/workloads/net/datagram.rs) | OSTD SpinLock 保护单个槽位，WaitQueue::wait_until 按条件复查并等待。仅在可阻塞的任务上下文使用，不能带自旋锁等待。唤醒本身不存储报文 | 每个通道一个请求和一个结果。先写槽并释放锁再唤醒，对端在谓词中 take。唯一提交者收到结果后才派下一项，插件在锁外运行。改变并发度须重新证明不覆盖、不串答。插件不返回会阻塞接收，停机时两个常驻任务随镜像结束。见[应答回放](developer/p13/replay.py) |
| IoT-Inv.33 [应答权限](crates/api/src/lib.rs) | OSTD 提供底层 I/O 与同步接口，授权、协议和设备独占归 IoT 负责 | 只把固定长度数据副本与通道号交给普通客户端。网卡与原始报头留在核心，回复对象由通过解析的请求确定。最多暂存四条，满载在核心立即回复忙。插件可伪造业务状态或读数，协议没有认证。发送失败断言会终止镜像。见[逐包核对](developer/p13/report.py)和[抓包](results/p13/developer/aarch64/industry/network.pcap) |

构建侧继续信任编译器、主机、脚本和缓存。只读测试检查构建期间的文件完整性，无法证明对恶意主机的隔离。时间片触发的是重新调度请求，何者运行还取决于选择器与就绪顺序。应用的公平性、业务分类和时延不属于 OSTD 内存安全保证。

### M0 · 单核调度与堆后端可行性

基线为 P13 `2d5a6a19b` 的原版 OSTD 0.19.0、OSDK 和 4 KiB 页。沿用 S1–S5、S10–S12、S16、S19、S22 和 S25。M0 单独编译两个无依赖、禁止 unsafe 的关键路径 crate。它们和适配器均由实验者审核并计入可用性及资源管理的可信计算基，未授予 P13 普通应用这些权限。以下约束仅针对实验镜像。

| 接口及继承范围 | IoT 侧责任、失效后果与证据 |
| --- | --- |
| [Scheduler、LocalRunQueue](../ostd/src/task/scheduler/mod.rs)，沿用 Inv.8 的上下文切换前提 | [适配器](experiments/m0/sched_main.rs)在首个任务前只注入一次。单 CPU，关本地中断持锁，CPU 归属设置成功才入队。就绪和运行持有真实 Arc，等待或退出移出并清除归属。独立[调度模块](experiments/m0/sched.rs)在锁内仅维护有界下标队列，不能获得 Task。IoT-Inv.4、5 的复核只覆盖当前闭合负载，候选非当前且存在，尚无代次或独立防重账本。满表、重复下标、过期选择可能 panic、漏派或错派，不能装入任意第三方代码。M4 需在创建前准入、核验代次和状态，enqueue 返回值仅指请求抢占的 CPU。 |
| [时钟与抢占请求](../ostd/src/task/scheduler/mod.rs)，沿用 IoT-Inv.10 | 先使等待者阻塞，再装定时回调并开启本核抢占请求。回调只做原子操作和唤醒，锁内不分配、不输出、不等待、不调用应用。Tick 返回 true 设置请求，未提供抢占时延上界。[实测](results/m0/x86_64/sched/first.uart)让出前未恢复，显式让出后恢复。无法保证任意不让出的内核任务间的公平性。 |
| [两项注册宏](../ostd/libs/ostd-macros/src/lib.rs)、[堆分发](../ostd/src/mm/heap/mod.rs)和[槽](../ostd/src/mm/heap/slot.rs)，沿用 S11、S12 的 Inv.1、9、10 前提 | [堆适配器](experiments/m0/bank_main.rs)持有私有非 Clone 的页与槽包装类型，原始指针转换留在 OSTD。全局静态状态须在 main 之前可用。分配和回收共享 const 映射，小槽核对所属页、仅释放空页，大槽按整页归还。IoT-Inv.11 依赖[后端](experiments/m0/bank.rs)不丢弃、错换或重复归还令牌。错配会导致泄漏、分配失败或中止。锁内最多扫描 128 个页位，不等于下层帧申请有固定时延。禁止递归分配、睡眠和日志，故障路径仍需专项审查。[实测](results/m0/x86_64/bank/first.uart)只覆盖成功路径。M5 须补容量耗尽、错误映射、重入和长时压力。 |
| [物理帧分配器](../osdk/deps/frame-allocator/src/lib.rs)和[栈映射](../ostd/src/task/kernel_stack.rs) | 只有 F 组核心直接读取同一 OSDK 空闲字节计数，未把计数器或修改权限交给外部应用。单核回调仅取样和更新原子最小值。堆探针分开运行，未持锁打印。[页数与堆统计](results/m0/memory.csv)不用于准入，采样遗漏会低估峰值，不能据此承诺无 OOM 或无栈溢出。 |

[复测方案](experiments/m0/README.md)中的临时入口仅用于实验。P13 原始绑定图无法描述这些入口覆盖，须合并阅读实验配置及源码。当前没有实现 M1 的部署者摘要批准、模块审计或 M3 的正式生成路径。

### M1 · 目录、普通包准入和平台门面

M1 以 `98ba45274` 的 OSTD 0.19.0 为基线，未改变 OSTD 或 OSDK。复核 S2、S4、S5、S8、S19、S22–S25。目录描述可供查询的约束，权限在受控的生成、编译、提交和设备入口分别落实。

| 继承或新增约束 | 保证、调用前提和上层责任 | 证据及失败边界 |
| --- | --- | --- |
| Inv.2，IoT-Inv.10 | [平台门面](src/platform/ostd/mod.rs)仅允许核心注册固定 tick 服务，单 CPU 初始化一次。先注册再短暂关本地中断写入闹钟，守卫不离开作用域。[原版守卫](../ostd/src/irq/guard.rs)为 !Send、!Sync，析构时恢复先前状态 | 对实际守卫要求 Send 触发 E0277，见 [x86-64](results/m1/x86_64/guard.txt)、[ARM64](results/m1/aarch64/guard.txt)、[RV64](results/m1/riscv64/guard.txt)。!Send 不能排除在本任务内持守卫阻塞，也不保护其他 CPU。违规可能造成死锁或丢失定时进展 |
| Inv.8，IoT-Inv.4、5 | OSTD 的运行互斥之外，核心负责候选合法性。[选择入口](src/framework/mod.rs)仅借用等级切片并检查返回位置。[调度器](src/scheduler.rs)在自愿调度点、队列锁外调用外部选择器，重新加锁核对快照和票据 | [单项替换](results/m1/x86_64/selector/run.uart)与[非法下标测试](tests/m1.py)。非法位置回退，失效提案不提交。普通代码不会因此成为锁内策略，仍可因 panic 或不返回影响系统 |
| Inv.7 的适用范围，IoT-Inv.2、3 | 模拟读数没有直接使用 MMIO，权限来自 [任务上下文](src/runtime.rs)与 Sensor 的 Option 状态。未授权的 observe 不能产生访问权。事件映射只获得 u32，事件上下文不提供让出接口 | [拒绝](results/m1/riscv64/denied/run.uart)和[授权](results/m1/riscv64/starter/run.uart)，另有 E0599 非法上下文测试。真实串口和 NE2000 沿用 S8、S13、S15、S18，未验证恶意 DMA |
| IoT-Inv.1、2，构建边界 | [普通包检查](tools/extensions.py)校验固定描述、清单、锁和 API，禁止自报关键权限。[元数据审计](audit.py)检查内核与普通包的声明、解析、实际来源、库目标和构建脚本。普通外部包的功能依赖只有 iot-api，编译器隐式依赖另列。框架和平台仍为同一受信 crate 的私有模块 | [主机拒绝记录](results/m1/host.txt)含错误签名、越界导入、构建脚本及伪造资格。[逐绑定记录](results/m1/evidence.txt)对应三端共 42 个端口样例。构建主机、编译器、生成工具和 OSTD 的受信性仍是前提，Cargo 检查不能隔离恶意主机或证明算法正确 |

关键路径目前仅保留 M0 的实验资格。普通包即使实现相同 Trait 也不能获得完整调度或堆注册权；后续需独立部署者审批和专用门面。

### M2 · 独立应用、协议处理和项目边界

基线 `606c784c0`，OSTD 0.19.0、OSDK 与公共 API 签名保持不变。沿用 S8、S13、S15、S16、S18、S20、S22–S25 及 M1。新增的是 IoT 框架的绑定和业务约束，未向 OSTD 归入新的安全保证。

| 依赖与约束 | 责任与验证 | 限制及失败后果 |
| --- | --- | --- |
| Inv.2、8，IoT-Inv.4、5、10 | [执行器](src/runtime.rs)在任务上下文构造应用。事件回调只借用 EventContext，线程入口借用 ThreadContext。定时器仅推进时间，业务回调不在 IRQ 中运行。外部应用未获得 Task、守卫或队列提交权限。见[事件](results/m2/aarch64/event/run.uart)、[线程](results/m2/riscv64/thread/run.uart)和[独立映射器](results/m2/x86_64/custom/clients.json) | OSTD 负责 CPU 状态与任务执行互斥。生命周期、任务准入、票据与权限是核心责任。单核同地址空间不保证应用不阻塞、不 panic 或满足截止期 |
| Inv.7，IoT-Inv.1–3 | [角色绑定](tools/providers.py)要求 v1 application.logic 的提供者种类与板级角色相同，缺省才使用内置路径。编译器检查 Device + Default 或两种 Stage 和 Default。外部代码只接收 Message、32 字节帧或 4 字节载荷，串口仍由 [Port](src/platform/ostd/serial.rs) 独占。Gateway 在释放帧池锁并复制数据后执行解码，再由收集任务编码回复。见 [Gateway 绑定](results/m2/x86_64/gateway/plan.json)和[帧记录](results/m2/x86_64/gateway/frames.json) | 角色标签和类型不能保证实际阈值、阀门状态和回复内容正确。两次 Stage 调用各自初始化实例，不保证跨调用保存状态。应用不能借助授权接口选择端口或发送目标 |
| Inv.6、7 的条件保持，IoT-Inv.12、13 的适用范围 | [UDP 适配器](src/workloads/net/datagram.rs)在释放输入锁后向工作线程传递请求副本，网络端持有应答地址。工业样例按三个设备分别使用原子最大序号，非法请求先拒绝，过载在调用应用前返回 2、lane 255。[仓库外记录](results/m2/public/industrial-gateway/packets.csv)含重复、旧序号、非法输入、突发和恢复 | 序号是[工业应用](applications/industrial-gateway/app/src/lib.rs)的业务属性，重启后重置，无发送方认证。通用 UDP 模板仅回显，不能继承工业序号保证。普通实现可返回错误业务状态，保留状态码属于协议约定。没有新 DMA 或 IOMMU 保证 |
| M1 普通包依赖边界，IoT-Inv.1、2 | [复制工具](tools/extensions.py)按固定文件列表创建独立项目，核对 API 快照、清单和组件类型。受信生成器重建 no_std 包，外部包只直接依赖 iot-api。内置三种业务使用框架分发的固定源码，外部工程只通过 ext-app 接入。见[主机拒绝记录](results/m2/host.txt)、[客户包指纹](results/m2/public/temperature/clients.json)与[复算脚本](tests/m2_report.py) | 项目自带的主机 cargo check 只适用于可信开发工程。它不替代目标包审计，不能视为恶意项目沙箱。生成和测试主机仍需可信 |

M2 的独立性指工程、入口和构建依赖。所有应用仍运行在内核态，未建立 Inv.5 相关的用户地址空间隔离。板级路径的对照使用同一业务源码，独立向量用于校验协议。

### M3 · 需求声明、静态绑定与平台适配

原版 OSTD 的接口假设延续 M1。需求解析、权限常量、构件审核和产品启动顺序属于上层框架的可信代码。应用和外部服务仍以普通包接入，声明无法获得关键路径资格。以下是本轮直接用到的保证及其边界。

| 关联项 | 在 M3 的使用 | 反例和验证范围 |
| --- | --- | --- |
| Inv.2、8，IoT-Inv.4、5 | [平台入口](src/platform/ostd/mod.rs)核对单核后安装调度器，由原有控制器准备任务记录，平台端通过 TaskOptions 发布任务。产品入口和实验入口分别注册一次 tick，在注册后开启时钟抢占。调度器内部保留 OSTD 的 Task、锁和就绪回调类型 | [宿主替身](src/platform/startup.rs)检查启动顺序、多核拒绝和根任务失败传播。三端[旧回归](results/m3/m1/summary.csv)另查实际抢占、唤醒与退出。[IRQ 守卫](results/m3/m1/riscv64/guard.txt)不能跨线程发送。单核结果不外推到 SMP |
| Inv.1、4、9、10，IoT-Inv.11 | [堆适配器](src/platform/ostd/heap.rs)保留原有 Slab、HeapSlot 所有权、对齐检查和释放路径。外部服务只收到复制后的数值，不持有堆槽或真实帧。链接器对镜像跨度与全局栈、堆预留之和进行检查 | [负例](results/m3/riscv64/state.txt)通过目标 Rust 编译器拒绝过小的 Plugin 状态上界。这只约束一个入口实例的静态布局，不限制独立 static、递归、任务栈峰值或堆申请，也不能证明无内存耗尽 |
| Inv.7，IoT-Inv.2、3 | [解析器](tools/demand.py)复核接口版本、上下文和独占资源，底层 [UART](src/platform/ostd/serial.rs) 与 [网卡](src/platform/ostd/nic.rs) 仍由 Lease 与受信平台代码持有。UDP 传递请求副本，依赖 UART 停止通道不会授予应用 UART 读写能力 | [主机反例](results/m3/m3-host.txt)拒绝重复占用 uart0、直接要求平台私有接口和撤销许可。早期日志仍与协议共用串口硬件。Inv.3、6 仍仅有条件适用，NE2000 使用程序控制 I/O，未验证恶意设备或 DMA |
| Inv.4，IoT-Inv.1、2 | [配方](tools/assembly.py)将需求与部署许可交集固化为关联类型和常量。[上下文](src/runtime.rs)在调用服务、发布、创建子任务和提供传感器读数前检查能力。无标签或读时钟权限时兼容接口返回 0，其他拒绝返回 Denied | [线程对照](tests/m3_thread.rs)有额外部署许可但未声明读传感器和派生任务，均必须失败。普通包可见原有 trait 方法，受限的是可执行操作。返回 0 不等于隐藏时间侧信道。旧 v1/v2 配置沿用原权限语义 |
| 构建可信边界 | [构建器](tools/project.py)复查实际 Cargo 包、特性、ELF 符号和预算。[裁剪证据](results/m3/x86_64/product-pruned/closure.json)与[正对照](results/m3/x86_64/product-industrial-gateway/closure.json)配对。已禁用的网络包携带编译失败哨兵，组装后不进入应用依赖图 | 解析顺序描述启动依赖，不赋予包执行初始化钩子的权力。摘要用于核对来源，不是签名或对抗恶意工具链的证明。符号缺失单独不能证明代码不可达 |

Inv.5 仍未启用。所有应用和服务处于同一内核地址空间。Safe Rust、依赖约束和授权检查不能隔离 panic、死循环与拒绝服务。

## 后续维护

新增功能时先核对论文不变量的适用条件，再列出上层新增约束和负责检查的组件，最后更新接口条目及验证证据。没有对应论文编号的上层约束单独保留。

每次接入 OSTD 接口、升级 OSTD、改变 CPU 数量或中断上下文时，同步新增或复核相应编号。阶段追踪中列出沿用、变化和新增的编号，写明源码版本与入口、保证、调用前提、IoT 验证点、失败后果、实验路径和未验证项。未在源码或契约中确认的性质标为假设。Rust 的所有权、Cargo 的直接依赖规则、IoT 的设备凭证与缓冲池账本分别记录，避免把这些性质归给 OSTD。
