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
| Inv.5 用户程序不能篡改敏感内存 | 当前不涉及 | [入口](src/lib.rs)创建内核任务，[Gateway](src/gateway.rs)直接调用 iot_apps。引入用户态后需重查地址空间、用户缓冲区访问与陷入返回路径 |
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
| IoT-Inv.9 请求和响应各自只被对应消费者取走一次 | S4–S6 的[信箱](src/gateway.rs)每工作线程限制一个在途请求，先写后唤醒，取出后清空 | [工作线程往返](results/assembly/trace.txt)未穷举交错。缺少生产者仍可永久等待 |
| IoT-Inv.10 关中断或持锁期间的策略与回调须有界且不得阻塞 | S4、S5、S7、S10 限定关键路径，按实现审查 | 属于活性与响应要求。[IRQ 记录](results/assembly/delta.txt)不能证明执行时间上界，Trait 无法排除无限循环 |
| IoT-Inv.11 存在活动槽时保持所属 Slab 存活，每页只由一个大小类的一处状态持有 | S11、S12 在同一把锁下转移所有权，仅回收空页，配方固定槽映射 | [回放](results/heap/heap.txt)覆盖跨页、打孔重填、缓存复用。计数平衡不能证明所有交错下的正确性 |
| IoT-Inv.12 只将完整合法的 UDP 请求复制到有界队列，拒绝项不改变应用状态 | S13 限定端点、长度和操作范围，四槽满时回复 busy | [帧测试](tests/wire.rs)与[端到端回放](tests/udp.py)不保证底层网络无丢包 |
| IoT-Inv.13 P3 每次启动中只执行严格递增的有效序号 | S13 缓存最后一条请求与应答，同号异值和旧序号拒绝 | [会话测试](tests/session.rs)覆盖最高序号，重启不保留状态，未做身份认证 |
| IoT-Inv.14 P4 每类只接收严格递增的有效序号，已满或拒绝时不推进水位 | S14 按类别验证与准入，8 个槽共用容量，任务按所有权取走工作项 | 只保证入队顺序，不承诺多线程按入队顺序完成，也不保证丢失应答后重放原结果 |
| IoT-Inv.15 每批结束时工作线程全部完成，采样待处理标记最多一个 | S14 在禁抢占期间初始化计数与发布任务，最后一个完成的线程唤醒接收任务 | 轮询和分段让出不保证截止期，未处理的采样触发会合并计数 |
| IoT-Inv.16 固定板级配置只允许预期网卡进入服务 | S15 在改写 PCI 地址与命令前检查设备标识和 I/O BAR 类型，使用预先指定的槽位 | 缺设备负例验证拒绝，标识不能证明外设可信，配置空间和地址表也不由 OSTD 验证 |

## 三、OSTD 接口依赖与调用约束

| 编号与 OSTD 保证 | IoT 使用点与调用条件 | IoT 自己必须维持的约束 | 验证与缺口 |
| --- | --- | --- | --- |
| S1 [调度器注册](../ostd/src/task/scheduler/mod.rs) 只接受一次初始化，重复注入会断言失败 | [启动](src/lib.rs) 在创建任务前安装 [Policy](src/scheduler.rs)，启动时断言单核 | 迁移只改变队列策略，保持当前任务和等待集合，正确处理 Spawn、Wake、Exit。OSTD 不验证优先级、公平性和队列容量 | ORDER、MIGRATED 和迁移失败回滚。没有触发重复安装断言 |
| S2 [任务切换](../ostd/src/task/processor.rs) 关本地中断完成切换交接，原子占用标志阻止同时运行同一任务，切出后才解除占用并释放前一任务引用 | [运行队列](src/scheduler.rs) 用 Arc 持有任务，由 OSTD 实际切换 | Ticket 新鲜性、唯一入队和阻塞状态由 [Tasks](src/assembly.rs) 检查。重复选择可能让切换一直等待 | 任务派发、退出、唤醒和旧票据拒绝。单核测试不能验证跨核互斥 |
| S3 [任务创建](../ostd/src/task/mod.rs) 使用[独立内核栈](../ostd/src/task/kernel_stack.rs)，栈映射两侧各预留两页保护区 | 通过 TaskOptions 创建线程，配置每栈 128 页 | 控制任务数、栈深和内存预算。保护页不保证捕获跳过保护区的越界，也不提供组件地址空间隔离 | 启动、栈探针与链接预算。未测实际栈高水位，未将保护区虚拟地址跨度算成驻留 RAM |
| S4 [SpinLock](../ostd/src/sync/spin.rs) 的守卫排他访问内部对象，[关中断守卫](../ostd/src/irq/guard.rs) 限定本地 IRQ 屏蔽范围 | [调度器](src/scheduler.rs) 使用 disable_irq 锁，普通线程的 [Gateway](src/gateway.rs) 使用 SpinLock，锁外等待 | 不在锁内阻塞、递归获取或执行无界策略。锁保护临界区，跨临界区的池快照仍须复核 | FIFO、优先级、并发工作线程及过期快照测试。无死锁自由证明 |
| S5 [禁止抢占守卫](../ostd/src/task/preempt/guard.rs) 在持有期间禁止本 CPU 普通内核抢占，释放时恢复相应计数 | [Gateway](src/gateway.rs) 批量投递期间持有，等待结果前释放 | 不能据此推导 IRQ 被屏蔽或跨核互斥。每工作线程只有一个在途请求 | 单线程和三线程 POOL、WORKER、FRAMES 记录 |
| S6 [WaitQueue](../ostd/src/sync/wait.rs) 在登记等待者后复查条件，只有条件返回 Some 才返回对应结果。Waiter 销毁时关闭唤醒端 | [Gateway](src/gateway.rs) 先在锁下写信箱，再唤醒，消费者在条件内 take。中断探针使用原子条件 | 唤醒不保存业务消息，调用方维持信箱所有权、条件可见性与生产顺序 | 工作者往返与 IRQ 探针。未穷举时序，缺少生产者仍可能永久等待 |
| S7 [时钟回调](../ostd/src/timer/mod.rs) 在注册 CPU 的时钟中断中执行，遍历回调时本地 IRQ 关闭 | [事件入口](src/events.rs) 和 [探针](src/lib.rs) 只发布原子状态或唤醒，不在回调内等待 | 控制回调时间、处理事件合并。注册回调不保证响应期限 | EVENT、IRQ、SLICE。到达时间与实际调度时间分开观察 |
| S8 [x86 串口](../ostd/src/arch/x86/serial.rs) 预留 COM1 寄存器范围，通过 Once 发布设备，以关中断自旋锁串行化对该对象的访问 | [Port](src/serial.rs) 绑定前检查初始化，读写逐次加锁 | 寄存器预留不限制公开对象的调用者。角色独占依赖 Lease、组件依赖审计和内核遵守入口约定。早期日志共享 TX，单字节锁不保证整帧原子性 | UART、三种角色的串口往返和编译拒绝测试。未验证其他板卡、DMA 或恶意内核 |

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

- **源码与使用场景**　原版 OSTD 0.19.0 的 [AllocDispatch](../ostd/src/mm/heap/mod.rs)、[HeapSlot](../ostd/src/mm/heap/slot.rs)、[注册宏](../ostd/libs/ostd-macros/src/lib.rs)。[内核配方](src/recipe.rs)在构建时一并选择全局堆对象与槽映射。默认使用 OSDK，开启 heap-pages 或 heap-slab 时由 [Safe Rust 分配器](src/heap.rs)覆盖。
- **OSTD 保证**　安全构造接口负责从底层分配有效槽。大槽由整页支持，释放接口消费槽。OSTD 在返回裸指针前核对映射尺寸、请求大小和实际地址对齐。释放时 OSTD 按指针和同一 Layout 的映射重建 HeapSlot，再调用上层 dealloc。裸指针与 GlobalAlloc 的 unsafe 代码保留在 OSTD 内。
- **实现者义务**　同时注册对象和稳定的 const 槽映射，保证分配和释放使用相同的槽种类及大小。分发器的尺寸检查不能代替种类匹配。禁止在分配回调中递归申请堆内存，避免展开、死锁和依赖未初始化的服务。需要针对可用内存、对齐、并发及失败路径另做验证。无映射或返回不匹配会触发终止。
- **验证及边界**　[强符号与计数](results/queues/heap.txt)验证了启动及两种标准容器路径。未测试多核、低内存故障、长期碎片或运行时切换。更改 OSTD 分发、OSDK 链接模板、页大小或槽映射时重新检查。

### S12 通用堆的 Slab 生命周期

- **依赖**　沿用 S4、S11 和论文 Inv.1、9、10，新增 IoT-Inv.11。原版 OSTD 的 [Slab](../ostd/src/mm/heap/slab.rs) 跟踪活动槽数，归还时检查归属，销毁非空页会 panic。[帧链表](../ostd/src/mm/frame/linked_list.rs)管理帧的链表成员关系。
- **内核责任**　[大小类](src/heap.rs)持有部分占用、已满、空闲备用三种状态的页。操作期间临时移出链表，归还按槽地址定位所属页，依活动数重新入表。空页可立即释放或每类保留一页。槽大小小于一页才允许进入 Slab 路径，注册映射和分配共用 classify，避免回收时误判种类。
- **上下文**　SpinLock 配合 LocalIrqDisabled 保护小槽状态。锁内仅读取策略常量，不调用应用，不使用动态容器保存元数据。必须复核下层帧申请和释放不会重入全局堆，否则可能死锁。IoT-Inv.10 仍需审查关中断时长，不能由锁推导时延上界。
- **证据**　[探针](tests/heap_probe.rs)检查两个部分占用页的选择、释放及容器数据。[链接记录](results/heap/heap.txt)区分原版弱符号与配方强符号。逐页配置不依赖 Slab 生命周期。未覆盖 SMP、耗尽、长期碎片和超页对齐终止路径。变更槽种类、页大小、锁序或缓存策略时重新验证。

### S13 P3 网卡端口与 UDP 边界

- **沿用**　S1、S2、S7、S8 和 IoT-Inv.2、3。网卡在普通任务上下文轮询。沿用 OSTD 时钟回调维护 tick，回调不解析网络报文。网卡请求不经过串口。测试结束信号由持有串口凭证的本地任务读取。
- **Inv.7**　[网卡驱动](src/net/nic.rs)持有设备位 16 和 17 个独立的 [IoPort](../ostd/src/io/io_port/mod.rs)。[端口分配器](../ostd/src/io/io_port/allocator.rs)排除已登记的敏感区并检查普通 acquire 的区间占用，依赖平台正确列出敏感端口。启动时再次申请 0x300 必须失败。句柄释放后可以重新申请。端口独占不确认设备身份，板级端口和寄存器表须与 QEMU 参数一致。策略和应用 crate 不依赖 OSTD，直接拥有 OSTD 访问权的其他内核代码仍需审查。
- **Inv.3、6 的条件**　网卡中断屏蔽，采用 8 位端口复制。NE2000 的 remote DMA 在板载 RAM 中寻址，驱动没有传递客体物理地址。未验证恶意设备、中断注入或 IOMMU 隔离。更换总线主控 DMA 网卡须重新核对映射、缓冲区归属、设备停止和撤销顺序。
- **上层责任**　Inv.4 支持通过安全接口处理内核对象。OSTD 不识别网络协议和序号。IoT-Inv.12、13 由[帧解析](src/net/wire.rs)、[接收循环](src/net/mod.rs)与[会话](src/net/service.rs)实现。若接入多个控制端，必须重新设计身份、会话和重放窗口。固定地址与回环转发都不能认证发送者。

### S14 P4 混合负载的任务、队列和采样

- **沿用接口**　[执行路径](src/net/mixed.rs)复用 S1–S7、S11–S13。论文 Inv.2、4、8 依赖 OSTD 的任务调度、对象访问与单任务运行约束。Inv.1、9、10 仍适用于 Slab 分配，Inv.7 仍依赖端口分配器。未新增 OSTD 接口，网卡仍走 S13 的轮询路径。原有单核和可信板级配置假设不变。
- **锁与所有权**　[队列](src/net/admission.rs)只保存已复制的请求及应答地址。SpinLock 保护队列、网卡与执行器，各自独立。工作项出队即转移所有权，慢处理、显式让出、等待均在锁外。工作线程不持有 IoPort，发送函数在网卡锁内执行有限长度复制。此路径不在中断回调中使用普通自旋锁。若改成网卡中断驱动，必须复核 IRQ 重入和锁序。
- **批次**　同一时刻只有一批。接收任务在禁止普通抢占时设置剩余工作线程数并发布就绪标记，释放守卫后才等待。工作线程用 WaitQueue 复查原子条件，每个线程每批减一次计数。最后一个线程完成并唤醒接收任务后复核队列为空。禁抢占不提供跨 CPU 互斥。此处的 8 槽只限制已准入的批次，不保证外部网络无丢包。
- **采样与活性**　时钟回调只记录最早待处理的 tick、唤醒采样任务或累计合并次数。采样任务在普通任务上下文执行 Monitor 和 Actuator。直方图记录观察到的唤醒滞后，未覆盖回调未触发的硬件时钟，也不能证明响应上界。采样计数和堆页计数是观测量。长期运行需重新评估计数回绕、过载和忙等。
- **证据**　[准入参考模型](tests/admission.rs)与[端到端测试](tests/mixed.py)核对队列容量、拒绝、应答匹配、工作量及恢复。P4 使用版本 2 的分类序号。与 P3 版本 1 的单会话去重语义分开验收。未验证多核、跨启动重放防护和恶意端点。

### S15 P5 ARM64 板级接口

仅适用于 QEMU virt、highmem=off、GICv3、单 CPU 和固定 PCI 拓扑。继承 S1–S14 的上层条件，S8、S13 需区分架构。新增 IoT-Inv.16。

| 范围 | 依赖的保证与调用条件 | 上层责任、证据与限制 |
| --- | --- | --- |
| 论文 Inv.2、3、8 | [ARM 平台初始化](../ostd/src/arch/arm/mod.rs)建立异常处理、GIC 与计时器。[GICv3](../ostd/src/arch/arm/irq/chip/gicv3.rs)预留中断控制器 MMIO。实际任务上下文切换和 IRQ 屏蔽仍在 OSTD 内 | 复跑 S1–S7 的调度、迁移、退出、时钟和等待队列路径。每端只启用一个 CPU，未验证 SMP、恶意中断或实时上界 |
| Inv.4、7 与 S8 | [PL011](../ostd/src/arch/arm/serial.rs)通过设备树寻找串口，持 SERIAL_PORT 锁收发。角色凭证沿用 [Port](src/serial.rs) | 原版 PL011 初始化明确标注地址尚需在 I/O 内存分配器预留。不能由该锁、Lease 或安全 Rust 推出物理寄存器全局独占。应用和策略 crate 仍不直接依赖 OSTD，内核须审查其他映射 |
| Inv.6、7 与 S13 | [ARM MMIO 可分配区](../ostd/src/arch/arm/io/mod.rs)依赖启动内存描述和敏感设备预留。[IoMem](../ostd/src/io/io_mem/mod.rs)管理已分配区间，VmIoOnce 核对范围与对齐 | [绑定](src/net/nic.rs)只在初始化期间持有 00:01.0 配置页，32 B I/O 窗口随网卡存活，重复申请窗口必须失败。配置页释放后仍需保证其他内核代码不重新配置该设备。驱动只开启 I/O 解码，检查总线主控关闭，不传客体物理地址。未验证 DMA 隔离和恶意外设 |
| S11、S12 与 Inv.1、9、10 | 两端使用同一全局堆映射及 Slab 生命周期约束 | 启动存量随架构变化。比较测量窗口的分配、释放和增量页数，单独列出峰值。帧隔离仍依赖原版 OSTD |
| 启动与关机 | [PSCI](../ostd/src/arch/arm/power.rs)的 SystemOff 不传递 ExitCode。x86-64 使用调试退出装置 | 正例同时要求协议校验、IOT DONE 和正确进程状态。ARM64 无网卡负例要求拒绝标记、不出现 READY 或 DONE、无 panic 并正常关机。仅检查进程状态可能误判 |

[缺网卡测试](tests/no_nic.py)与[跨平台回放](tests/cross.py)只验证以上具体配置。更换设备树、固件、ECAM、桥窗口、BAR、CPU 数、网卡型号或启用设备中断与 DMA 时必须重审。

## 后续维护

新增功能时先核对论文不变量的适用条件，再列出上层新增约束和负责检查的组件，最后更新接口条目及验证证据。没有对应论文编号的上层约束单独保留。

每次接入 OSTD 接口、升级 OSTD、改变 CPU 数量或中断上下文时，同步新增或复核相应编号。阶段追踪中列出沿用、变化和新增的编号，写明源码版本与入口、保证、调用前提、IoT 验证点、失败后果、实验路径和未验证项。未在源码或契约中确认的性质标为假设。Rust 的所有权、Cargo 的直接依赖规则、IoT 的设备凭证与缓冲池账本分别记录，避免把这些性质归给 OSTD。
