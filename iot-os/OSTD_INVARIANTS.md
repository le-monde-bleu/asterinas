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
| Inv.5 用户程序不能篡改敏感内存 | 当前不涉及 | [入口](src/lib.rs)创建内核任务，[Gateway](runtime/adapters/frames.rs)直接调用 iot_apps。引入用户态后需重查地址空间、用户缓冲区访问与陷入返回路径 |
| Inv.6 外设不能篡改敏感内存，包括 I/O 内存 | 有条件 | S8 覆盖串口，S13、S15 通过端口或 PCI I/O 窗口读写网卡片上 RAM。接入 DMA 设备前需核对实际 IOMMU 配置、可访问区间和映射撤销，当前无恶意 DMA 验证 |
| Inv.7 OSTD 客户端不能篡改敏感 I/O 内存或端口 | 直接 | S8 使用[串口接口](../ostd/src/arch/x86/serial.rs)。OSTD 允许调用公开的 SERIAL_PORT，S13 依赖 OSTD 排除敏感端口。S15 记录 ARM64 MMIO 和串口例外，角色授权另见 IoT-Inv.2、3 |
| Inv.8 同一 Task 在任意时刻最多在一个 CPU 上运行 | 直接 | S2 的[切换路径](../ostd/src/task/processor.rs)原子占用任务。单核回归不能验证跨核互斥，S10 的队列一致性另由上层维护 |
| Inv.9 HeapSlot 及其派生对象不能比所属 Slab 活得更久 | 按配置 | 未开启自定义堆时，S2、S9 的 Arc、Box 经[默认分配器](../osdk/src/base_crate/main.rs.template)分配。此条适用于来自 Slab 的槽，默认堆未独立验证回收路径。S11 的逐页配置只分配 LargeSlot。S12 的 Slab 配置直接依赖此条，需维持 IoT-Inv.11 |
| Inv.10 只有 HeapSlot 满足大小和对齐要求才能创建对象 | 按配置 | 默认配置下 S2、S9 依赖[堆分配器](../osdk/deps/heap-allocator/src/allocator.rs)和 [HeapSlot](../ostd/src/mm/heap/slot.rs) 的布局契约。S11 自定义堆直接依赖 OSTD 的槽检查与 Inv.1 的页分配前提。Gateway 固定字节池另见 IoT-Inv.7、8 |

## 二、IoT 新增安全约束

上层四个 crate 禁止 unsafe。内存安全仍依赖 Rust 工具链、OSTD 与底层实现。若要保证角色授权和任务状态完整性，还需信任上层适配器、资源账本和构建时的依赖限制。下表区分类型、授权、状态完整性与活性要求，列出的测试仅覆盖已有样例。

| 项目编号与要求 | 实施机制和相关接口 | 现有证据及限制 |
| --- | --- | --- |
| IoT-Inv.1 组件输入输出类型与所需能力相容 | [配方](runtime/image/recipe.rs)通过 Rank、Stage 和 Trait 约束组合，S9 的运行时元数据另行检查 | [组合测试](results/assembly/combinations.txt)拒绝错误类型。类型相容无法保证业务语义正确 |
| IoT-Inv.2 组件只使用授权资源 | S8 通过 API 传值，限制应用和策略的直接依赖 | [编译拒绝记录](results/assembly/boundary.txt)覆盖当前依赖图。内核仍能直接访问 SERIAL_PORT，需审查依赖变化和句柄转交 |
| IoT-Inv.3 同一独占资源不得重复授予 | S8 由 [Lease](runtime/core/assembly.rs) 检查设备位冲突，Port 持有凭证 | [冲突拒绝](results/refactor/trace.txt)仅覆盖受管入口。早期日志共享 TX，未保证整帧独占 |
| IoT-Inv.4 每个任务只有一个合法状态，退出后不得重新派发 | S1、S2、S10 由 Tasks 管理就绪、运行、等待和退出 | [退出记录](results/assembly/delta.txt)覆盖单核回调顺序，新增任务入口须重新检查 |
| IoT-Inv.5 调度结果必须属于当前就绪集合 | S2、S10 由[调度器](runtime/adapters/scheduler.rs)复核下标和 Ticket 后提交 | [组合测试](results/assembly/combinations.txt)覆盖选择规则，不能推出公平性 |
| IoT-Inv.6 切换策略保持任务集合和状态，失败保留原状态 | S1、S4、S10 在锁内检查迁移顺序是就绪集合的合法排列及容量足够 | [迁移与回滚记录](results/refactor/trace.txt)未覆盖多核并发迁移 |
| IoT-Inv.7 活跃缓冲区满足范围、对齐和互斥要求 | S4 下 Pool::commit 复核布局、位图和代次 | [放置策略测试](results/assembly/combinations.txt)仅针对 256 字节池，未替换通用堆 |
| IoT-Inv.8 过期方案和异池凭证不得生效，回收后不得复用凭证 | S4 下核对 epoch 和 owner，release 成功时消耗 Block 并清零 | [过期拒绝记录](results/refactor/trace.txt)和[实现](runtime/core/assembly.rs)。代次检查针对分配提案，已发放的 Block 依赖所有权 |
| IoT-Inv.9 请求和响应各自只被对应消费者取走一次 | S4–S6 的[信箱](runtime/adapters/frames.rs)每工作线程限制一个在途请求，先写后唤醒，取出后清空 | [工作线程往返](results/assembly/trace.txt)未穷举交错。缺少生产者仍可永久等待 |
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
| IoT-Inv.32 请求与结果一一对应 | S25 槽位与谓词等待，M6 按请求绑定票号和报头 | 单一提交者，M6 允许四项排队，按序完成 |
| IoT-Inv.33 工作线程无自由发包权限 | S25 限定应答 | 不保证内容可信 |

## 三、OSTD 接口依赖与调用约束

| 编号与 OSTD 保证 | IoT 使用点与调用条件 | IoT 自己必须维持的约束 | 验证与缺口 |
| --- | --- | --- | --- |
| S1 [调度器注册](../ostd/src/task/scheduler/mod.rs) 只接受一次初始化，重复注入会断言失败 | [启动](src/lib.rs) 在创建任务前安装 [Policy](runtime/adapters/scheduler.rs)，启动时断言单核 | 迁移只改变队列策略，保持当前任务和等待集合，正确处理 Spawn、Wake、Exit。OSTD 不验证优先级、公平性和队列容量 | ORDER、MIGRATED 和迁移失败回滚。没有触发重复安装断言 |
| S2 [任务切换](../ostd/src/task/processor.rs) 关本地中断完成切换交接，原子占用标志阻止同时运行同一任务，切出后才解除占用并释放前一任务引用 | [运行队列](runtime/adapters/scheduler.rs) 用 Arc 持有任务，由 OSTD 实际切换 | Ticket 新鲜性、唯一入队和阻塞状态由 [Tasks](runtime/core/assembly.rs) 检查。重复选择可能让切换一直等待 | 任务派发、退出、唤醒和旧票据拒绝。单核测试不能验证跨核互斥 |
| S3 [任务创建](../ostd/src/task/mod.rs) 使用[独立内核栈](../ostd/src/task/kernel_stack.rs)，栈映射两侧各预留两页保护区 | 通过 TaskOptions 创建线程，配置每栈 128 页 | 控制任务数、栈深和内存预算。保护页不保证捕获跳过保护区的越界，也不提供组件地址空间隔离 | 启动、栈探针与链接预算。未测实际栈高水位，未将保护区虚拟地址跨度算成驻留 RAM |
| S4 [SpinLock](../ostd/src/sync/spin.rs) 的守卫排他访问内部对象，[关中断守卫](../ostd/src/irq/guard.rs) 限定本地 IRQ 屏蔽范围 | [调度器](runtime/adapters/scheduler.rs) 使用 disable_irq 锁，普通线程的 [Gateway](runtime/adapters/frames.rs) 使用 SpinLock，锁外等待 | 不在锁内阻塞、递归获取或执行无界策略。锁保护临界区，跨临界区的池快照仍须复核 | FIFO、优先级、并发工作线程及过期快照测试。无死锁自由证明 |
| S5 [禁止抢占守卫](../ostd/src/task/preempt/guard.rs) 在持有期间禁止本 CPU 普通内核抢占，释放时恢复相应计数 | [Gateway](runtime/adapters/frames.rs) 批量投递期间持有，等待结果前释放 | 不能据此推导 IRQ 被屏蔽或跨核互斥。每工作线程只有一个在途请求 | 单线程和三线程 POOL、WORKER、FRAMES 记录 |
| S6 [WaitQueue](../ostd/src/sync/wait.rs) 在登记等待者后复查条件，只有条件返回 Some 才返回对应结果。Waiter 销毁时关闭唤醒端 | [Gateway](runtime/adapters/frames.rs) 先在锁下写信箱，再唤醒，消费者在条件内 take。中断探针使用原子条件 | 唤醒不保存业务消息，调用方维持信箱所有权、条件可见性与生产顺序 | 工作者往返与 IRQ 探针。未穷举时序，缺少生产者仍可能永久等待 |
| S7 [时钟回调](../ostd/src/timer/mod.rs) 在注册 CPU 的时钟中断中执行，遍历回调时本地 IRQ 关闭 | [事件入口](runtime/adapters/events.rs) 和 [探针](src/lib.rs) 只发布原子状态或唤醒，不在回调内等待 | 控制回调时间、处理事件合并。注册回调不保证响应期限 | EVENT、IRQ、SLICE。到达时间与实际调度时间分开观察 |
| S8 [x86 串口](../ostd/src/arch/x86/serial.rs) 预留 COM1 寄存器范围，通过 Once 发布设备，以关中断自旋锁串行化对该对象的访问 | [Port](runtime/platform/ostd/serial.rs) 绑定前检查初始化，读写逐次加锁 | 寄存器预留不限制公开对象的调用者。角色独占依赖 Lease、组件依赖审计和内核遵守入口约定。早期日志共享 TX，单字节锁不保证整帧原子性 | UART、三种角色的串口往返和编译拒绝测试。未验证其他板卡、DMA 或恶意内核 |

[串口及调度记录](results/refactor/trace.txt) · [宿主与链接检查](results/refactor/verification.txt) · [组件边界](results/refactor/boundary.txt)

### 2026-12-19 · 细粒度组装复核

本轮在同一版 OSTD 上增加了对任务附加数据和调度回调顺序的显式依赖。S9、S10 是对原有接口的补充记录，未给 OSTD 添加功能。

| 编号与 OSTD 保证 | 使用位置和前提 | 失败后果和边界 | 证据 |
| --- | --- | --- | --- |
| S9 [TaskOptions::data 与 Task::data](../ostd/src/task/mod.rs) 以 Box 保存满足 Any + Send + Sync 的任务数据，读取时借用与任务绑定 | [recipe::task](runtime/image/recipe.rs) 为根任务、探针和工作线程构造相同的 Metadata 类型。[调度器](runtime/adapters/scheduler.rs) 在派发提交后调用 OnDispatch，计数用 Relaxed 原子，仅作统计 | OSTD 没有保证 data 的具体类型。遗漏初始化或混用不同 Record 会使 downcast 失败，当前封闭任务集合按断言停止。计数不参与同步，可能回绕 | [类型布局](results/assembly/layout.txt)、[启动记录](results/assembly/trace.txt) 中 counted 和 combined 的根任务计数，未注入错误类型的真实内核任务 |
| S10 [LocalRunQueue 的调用约定](../ostd/src/task/scheduler/mod.rs) 在退出时先以 Exit 更新当前任务，移除后再选后继。enqueue 的返回值请求重新调度，时钟路径依赖当前 CPU 上启用的回调 | [Queue](runtime/adapters/scheduler.rs) 在锁内区分 Wait 和 Exit，选取时消费退出标记，即使就绪集合为空也清除。先在只读候选上选下标，再将合法 Ticket 提交给 Tasks | IoT 必须保证本地队列一致、退出后不再运行旧任务、等待仍允许唤醒。错误的后继选择可能饥饿，错误的请求时机可能延迟响应。请求不保证当场切换 | [组合决策](results/assembly/combinations.txt)、[退出顺序与 IRQ 记录](results/assembly/delta.txt)。仅验证单 CPU 和现有回调序列 |

本轮沿用 S1–S8。S1 的注册点仍唯一，切换策略不重新注入调度器。S2、S3 的物理切换与栈映射没有变化。S4 下新增的策略函数在关中断锁内运行，仅使用已审查的有界实现，Trait 无法排除阻塞或无限循环。S5、S6 仍限定 Gateway 的批次投递与信箱等待。S7 时钟钩子只决定是否请求调度。S8 继续通过 Port 访问 UART，服务链仅获取消息值，依赖白名单沿用[组件边界测试](results/assembly/boundary.txt)。

本轮的 Rank 约束、Stage 输入输出类型相容、区域代次检查、选择下标复核和按位路由分别由 Rust 与 IoT 代码保证。在迁移至多核、增加外部任务、调整 OSTD 回调顺序或开放动态插件前，必须重新核对 S1、S2、S4、S9、S10 及无界执行风险。

### 2026-12-19 · 队列存储与实验堆

沿用 S1、S2、S4、S9、S10。队列组件须保持 IoT-Inv.4–6，并满足 IoT-Inv.10 的有界性要求。就绪队列的快照、删除与重新入队均在同一运行队列锁下完成。Packed 与 Ring 的逻辑顺序、有效长度和迁移前后的成员一致性由 IoT 内核负责，OSTD 无法检查自定义后端的行为。[宿主验证](results/queues/verification.txt) 与[镜像记录](results/queues/trace.txt)仅覆盖当前有界单核配置。其余 S3、S5–S8 沿用原有路径。

### S11 全局堆分发与槽所有权

- **源码与使用场景**　原版 OSTD 0.19.0 的 [AllocDispatch](../ostd/src/mm/heap/mod.rs)、[HeapSlot](../ostd/src/mm/heap/slot.rs)、[注册宏](../ostd/libs/ostd-macros/src/lib.rs)。[内核配方](runtime/image/recipe.rs)在构建时一并选择全局堆对象与槽映射。默认使用 OSDK，开启 heap-pages 或 heap-slab 时由 [Safe Rust 分配器](runtime/platform/ostd/heap.rs)覆盖。
- **OSTD 保证**　安全构造接口负责从底层分配有效槽。大槽由整页支持，释放接口消费槽。OSTD 在返回裸指针前核对映射尺寸、请求大小和实际地址对齐。释放时 OSTD 按指针和同一 Layout 的映射重建 HeapSlot，再调用上层 dealloc。裸指针与 GlobalAlloc 的 unsafe 代码保留在 OSTD 内。
- **实现者义务**　同时注册对象和稳定的 const 槽映射，保证分配和释放使用相同的槽种类及大小。分发器的尺寸检查不能代替种类匹配。禁止在分配回调中递归申请堆内存，避免展开、死锁和依赖未初始化的服务。需要针对可用内存、对齐、并发及失败路径另做验证。无映射或返回不匹配会触发终止。
- **验证及边界**　[强符号与计数](results/queues/heap.txt)验证了启动及两种标准容器路径。未测试多核、低内存故障、长期碎片或运行时切换。更改 OSTD 分发、OSDK 链接模板、页大小或槽映射时重新检查。

### S12 通用堆的 Slab 生命周期

- **依赖**　沿用 S4、S11 和论文 Inv.1、9、10，新增 IoT-Inv.11。原版 OSTD 的 [Slab](../ostd/src/mm/heap/slab.rs) 跟踪活动槽数，归还时检查归属，销毁非空页会 panic。[帧链表](../ostd/src/mm/frame/linked_list.rs)管理帧的链表成员关系。
- **内核责任**　[大小类](runtime/platform/ostd/heap.rs)持有部分占用、已满、空闲备用三种状态的页。操作期间临时移出链表，归还按槽地址定位所属页，依活动数重新入表。空页可立即释放或每类保留一页。槽大小小于一页才允许进入 Slab 路径，注册映射和分配共用 classify，避免回收时误判种类。
- **上下文**　SpinLock 配合 LocalIrqDisabled 保护小槽状态。锁内仅读取策略常量，不调用应用，不使用动态容器保存元数据。必须复核下层帧申请和释放不会重入全局堆，否则可能死锁。IoT-Inv.10 仍需审查关中断时长，不能由锁推导时延上界。
- **证据**　[探针](runtime/platform/ostd/heap_probe.rs)检查两个部分占用页的选择、释放及容器数据。[链接记录](results/heap/heap.txt)区分原版弱符号与配方强符号。逐页配置不依赖 Slab 生命周期。未覆盖 SMP、耗尽、长期碎片和超页对齐终止路径。变更槽种类、页大小、锁序或缓存策略时重新验证。

### S13 P3 网卡端口与 UDP 边界

- **沿用**　S1、S2、S7、S8 和 IoT-Inv.2、3。网卡在普通任务上下文轮询。沿用 OSTD 时钟回调维护 tick，回调不解析网络报文。网卡请求不经过串口。测试结束信号由持有串口凭证的本地任务读取。
- **Inv.7**　[网卡驱动](runtime/platform/ostd/nic.rs)持有设备位 16 和 17 个独立的 [IoPort](../ostd/src/io/io_port/mod.rs)。[端口分配器](../ostd/src/io/io_port/allocator.rs)排除已登记的敏感区并检查普通 acquire 的区间占用，依赖平台正确列出敏感端口。启动时再次申请 0x300 必须失败。句柄释放后可以重新申请。端口独占不确认设备身份，板级端口和寄存器表须与 QEMU 参数一致。策略和应用 crate 不依赖 OSTD，直接拥有 OSTD 访问权的其他内核代码仍需审查。
- **Inv.3、6 的条件**　网卡中断屏蔽，采用 8 位端口复制。NE2000 的 remote DMA 在板载 RAM 中寻址，驱动没有传递客体物理地址。未验证恶意设备、中断注入或 IOMMU 隔离。更换总线主控 DMA 网卡须重新核对映射、缓冲区归属、设备停止和撤销顺序。
- **上层责任**　Inv.4 支持通过安全接口处理内核对象。OSTD 不识别网络协议和序号。IoT-Inv.12、13 由[帧解析](runtime/adapters/net/wire.rs)、[接收循环](runtime/adapters/net/mod.rs)与[会话](applications/session.rs)实现。若接入多个控制端，必须重新设计身份、会话和重放窗口。固定地址与回环转发都不能认证发送者。

### S14 P4 混合负载的任务、队列和采样

- **沿用接口**　[执行路径](runtime/adapters/net/mixed.rs)复用 S1–S7、S11–S13。论文 Inv.2、4、8 依赖 OSTD 的任务调度、对象访问与单任务运行约束。Inv.1、9、10 仍适用于 Slab 分配，Inv.7 仍依赖端口分配器。未新增 OSTD 接口，网卡仍走 S13 的轮询路径。原有单核和可信板级配置假设不变。
- **锁与所有权**　[队列](runtime/adapters/net/admission.rs)只保存已复制的请求及应答地址。SpinLock 保护队列、网卡与执行器，各自独立。工作项出队即转移所有权，慢处理、显式让出、等待均在锁外。工作线程不持有 IoPort，发送函数在网卡锁内执行有限长度复制。此路径不在中断回调中使用普通自旋锁。若改成网卡中断驱动，必须复核 IRQ 重入和锁序。
- **批次**　同一时刻只有一批。接收任务在禁止普通抢占时设置剩余工作线程数并发布就绪标记，释放守卫后才等待。工作线程用 WaitQueue 复查原子条件，每个线程每批减一次计数。最后一个线程完成并唤醒接收任务后复核队列为空。禁抢占不提供跨 CPU 互斥。此处的 8 槽只限制已准入的批次，不保证外部网络无丢包。
- **采样与活性**　时钟回调只记录最早待处理的 tick、唤醒采样任务或累计合并次数。采样任务在普通任务上下文执行 Monitor 和 Actuator。直方图记录观察到的唤醒滞后，未覆盖回调未触发的硬件时钟，也不能证明响应上界。采样计数和堆页计数是观测量。长期运行需重新评估计数回绕、过载和忙等。
- **证据**　[准入参考模型](tests/admission.rs)与[端到端测试](tests/mixed.py)核对队列容量、拒绝、应答匹配、工作量及恢复。P4 使用版本 2 的分类序号。与 P3 版本 1 的单会话去重语义分开验收。未验证多核、跨启动重放防护和恶意端点。

### S15 P5 ARM64 板级接口

仅适用于 QEMU virt、highmem=off、GICv3、单 CPU 和固定 PCI 拓扑。继承 S1–S14 的上层条件，S8、S13 需区分架构。新增 IoT-Inv.16。

| 范围 | 依赖的保证与调用条件 | 上层责任、证据与限制 |
| --- | --- | --- |
| 论文 Inv.2、3、8 | [ARM 平台初始化](../ostd/src/arch/arm/mod.rs)建立异常处理、GIC 与计时器。[GICv3](../ostd/src/arch/arm/irq/chip/gicv3.rs)预留中断控制器 MMIO。实际任务上下文切换和 IRQ 屏蔽仍在 OSTD 内 | 复跑 S1–S7 的调度、迁移、退出、时钟和等待队列路径。每端只启用一个 CPU，未验证 SMP、恶意中断或实时上界 |
| Inv.4、7 与 S8 | [PL011](../ostd/src/arch/arm/serial.rs)通过设备树寻找串口，持 SERIAL_PORT 锁收发。角色凭证沿用 [Port](runtime/platform/ostd/serial.rs) | 原版 PL011 初始化明确标注地址尚需在 I/O 内存分配器预留。不能由该锁、Lease 或安全 Rust 推出物理寄存器全局独占。应用和策略 crate 仍不直接依赖 OSTD，内核须审查其他映射 |
| Inv.6、7 与 S13 | [ARM MMIO 可分配区](../ostd/src/arch/arm/io/mod.rs)依赖启动内存描述和敏感设备预留。[IoMem](../ostd/src/io/io_mem/mod.rs)管理已分配区间，VmIoOnce 核对范围与对齐 | [绑定](runtime/platform/ostd/nic.rs)只在初始化期间持有 00:01.0 配置页，32 B I/O 窗口随网卡存活，重复申请窗口必须失败。配置页释放后仍需保证其他内核代码不重新配置该设备。驱动只开启 I/O 解码，检查总线主控关闭，不传客体物理地址。未验证 DMA 隔离和恶意外设 |
| S11、S12 与 Inv.1、9、10 | 两端使用同一全局堆映射及 Slab 生命周期约束 | 启动存量随架构变化。比较测量窗口的分配、释放和增量页数，单独列出峰值。帧隔离仍依赖原版 OSTD |
| 启动与关机 | [PSCI](../ostd/src/arch/arm/power.rs)的 SystemOff 不传递 ExitCode。x86-64 使用调试退出装置 | 正例同时要求协议校验、IOT DONE 和正确进程状态。ARM64 无网卡负例要求拒绝标记、不出现 READY 或 DONE、无 panic 并正常关机。仅检查进程状态可能误判 |

[缺网卡测试](tests/no_nic.py)与[跨平台回放](tests/cross.py)只验证以上具体配置。更换设备树、固件、ECAM、桥窗口、BAR、CPU 数、网卡型号或启用设备中断与 DMA 时必须重审。

### S16 P6 控制块、创建与终结

沿用 S1–S4、S6、S10 和 Inv.1、Inv.8。原版 [TaskOptions](../ostd/src/task/mod.rs) 将入口封装为一次性闭包，单独持有 data。build 成功后 spawn 才启动任务。OSTD 负责底层任务、栈与切换，[IoT 控制器](runtime/core/lifecycle.rs)负责以下约束。

- 先占位，再校验属性，最后构造 [Record](runtime/image/recipe.rs) 和 OSTD 入口。位图原子更新给出当前未占用槽位，容量与调度器共用 LIMIT。守卫跟随入口闭包移动。链中后续步骤失败会丢弃已创建的守卫，正常返回按相反次序执行终结器。拒绝发布时丢弃闭包，不能执行用户入口。
- 槽号允许重用，仅供记录。队列仍使用 Ticket 和 Task 身份判断新鲜性。槽位覆盖到任务函数返回，早于 OSTD 完成底层退出和最终释放 Arc。根任务负责创建，IRQ 不创建任务。将来若支持并发创建或外部强制退出，需要重新核对容量、退出时序与回收。关机和 panic 中止不承诺执行析构。
- [专项测试](tests/services.rs)注入各级失败，模拟未启动即丢弃。在 QEMU 内核路径中核对六次正常终结、缺属性回滚、根任务仍存活。未强制制造底层栈分配失败。CLOSED 统计成功初始化的守卫销毁次数，不能推断物理页已经释放。

### S17 P7 内核服务路由

沿用 S5–S7。OSTD 提供定时器上下文、条件等待和唤醒。[Dispatcher](runtime/core/dispatch.rs) 以执行上下文、请求类型、服务号联合匹配。缺少 Route 或 Routine 的组合编译失败，不匹配的号码在执行注入器前按当前请求的映射检查。不同请求类型不依靠全局号码唯一性区分。

[内核映射](runtime/adapters/services.rs)的时钟路径只做原子更新和条件唤醒，未装配计数注入器。任务创建与让出要求 MayBlock，注入器对返回的 Result 错误也执行后置动作。事件上下文不能实例化要求 MayBlock 的例程。上下文类型由受信任的 IoT 内核选取，不能阻止内核主动构造 Thread、直调 OSTD 或在新例程中写入阻塞操作。应用与策略 crate 仍受依赖审计约束。新增服务需要复核实际调用上下文、持锁情况和最坏执行时间。

### S18 RV64 virt

沿用 Inv.7、S7、S13–S15。原版 [RISC-V OSTD](../ostd/src/arch/riscv/io/io_mem.rs) 与[通用 IoMem](../ostd/src/io/io_mem/mod.rs)负责受管区间申请和访问边界。当前 RISC-V 的 read_once 和 write_once 使用 volatile 操作，源码保留单指令实现的 TODO。这组 QEMU 测试不能证明编译后总能生成单条访存指令。设备树、寄存器布局、OpenSBI 初始化状态、PCI 地址和角色授权由部署配置及 IoT 内核负责。

- [UART](runtime/platform/ostd/serial.rs) 先申请 Lease 再申请 8 字节寄存器区间，失败时释放凭证。原版 [SBI 控制台](../ostd/src/arch/riscv/serial.rs) 仍可通过固件输出。IoMem 占用不能约束固件访问，也不保证与调试输出之间的整帧互斥。
- [PCI](runtime/platform/ostd/nic.rs) 固定检查 00:01.0、10ec:8029 和 I/O BAR，先验明设备再改写。沿用 S15 对 DMA、热插拔和配置页释放后的限制。通过 [SBI 关机](../ostd/src/arch/riscv/power.rs)退出，启动成功要同时核对业务回放、结束标记和进程状态。缺网卡时只接受明确拒绝且未发布 READY 的结果。
- 仅覆盖单核 QEMU virt。迁移到实板需要复核固件、串口时钟和寄存器间距、内存属性、PCI 拓扑和中断控制器。

### S19 P8 调度事件、分级与改优先级

沿用 Inv.8、S1–S5、S7、S10、S16。原版 [Scheduler 与 LocalRunQueue](../ostd/src/task/scheduler/mod.rs) 传递入队原因及 Tick、Wait、Yield、Exit。OSTD 负责上下文切换，选择谁运行及何时提出抢占请求由 IoT 内核负责。

- [调度器](runtime/adapters/scheduler.rs)在同一个关本地中断的调度锁下读取票据、调整优先级和重建[分级索引](runtime/core/policies/levels.rs)。非当前任务须有仍就绪的 Ticket。失效票据先拒绝再写入，调整后在下个调度点生效。原子优先级只负责内部可变性，单靠原子写入不能保证索引同步。
- 每层掩码中的位号只对当前就绪快照有效。入队、切换、迁移和优先级变更都复核索引。策略输出经成员与范围检查，再用原队列票据提交。运行时只绑定内核内置的有界处理器。变更策略、上限超过 8、引入外部回调、多核或改变 OSTD 回调顺序时需重审。
- [时间片](runtime/core/policies/quantum.rs)以有竞争的 Tick 为单位，派发或竞争消失会重置。到期提出重新调度请求，不能推出准确的墙钟时间、无饥饿或响应期限。验证覆盖真实抢占请求、就绪任务调优先级、过期拒绝及宿主参考选择结果。

### S20 P9 处理函数与执行模型

沿用 S2、S3、S6–S8、S16、S17。[注册表](runtime/core/registry.rs)由一个执行者独占，注册、替换、撤销要求可变借用，保留处理状态。越界、重复注册及缺失处理函数分别返回错误。表项是类型相同的函数指针，安装权限在内核。没有从串口载入任意函数或跨 CPU 热更新。

[事件入口](runtime/adapters/events.rs)在根任务内执行或把消息值交给工作线程。后者仅允许一个请求在途，先在锁中存入再唤醒。等待者通过 WaitQueue 条件重新检查并取走值。锁内不运行处理函数，不跨等待持锁。两条路径均由根任务独占 UART，定时器只发布原子状态。单生产者、单消费者和处理函数最终返回是前提。不能据此保证任意处理函数无阻塞或工作线程故障后自动恢复。

### S21 P10 分配算法与回收

沿用 Inv.1、S3、S4、S11、S12 及 IoT-Inv.7–8。[Fit](crates/components/src/lib.rs)仅查看 FreeRegions，以满足布局的连续空闲区为候选。内核持锁复核 epoch、布局和占用位后才提交。扫描次序和空间利用率不由 OSTD 保证。

[伙伴池](runtime/core/buddy.rs)维护 31 个树节点的空闲掩码，申请时先在局部副本中分裂，底层 Pool 成功提交才发布。回收时先由原池校验并清零，随后逐级合并空闲兄弟。Block 同时绑定原池、节点和请求长度，借用同时受池和凭证生命周期限制。此算法管理 256 字节网关缓冲池。全局堆另由 [Heap](runtime/platform/ostd/heap.rs) 将静态尺寸表映射到 OSTD 的 Slab 和大型槽，分配与释放必须使用同一尺寸表。新增 32、128、512 字节档位。更换尺寸、页大小或 OSTD 元数据约束时重测实际分配与释放。

### S22 P11 静态组装与构建来源

本轮未增加 OSTD 接口，沿用 S16–S21 的任务控制块、服务上下文、调度、事件表及全局堆约束。IoT-Inv.23 是上层构建与接入约束，OSTD 不解析配置。

- [配置解析器](tools/assembly.py)只接受内置实现、合法参数和获准的板级标识。配置文本不能直接成为 Rust 表达式或依赖路径。依赖环、静态冲突、重复绑定、容量与计时器依赖在主机端检查。设备存在性仍通过运行时探测确认。
- [SystemRecipe](runtime/image/system.rs)约束调度、记录扩展、队列存储、事件处理、放置及堆策略。生成类型只决定策略。任务所有权和队列票据继续由核心验证。堆分类与回收仍共用同一注册类型和槽位映射。启动时仍只在单 CPU 上安装一次调度器，未引入热替换内核入口。
- 编译期逐项核对功能位与目标架构。链接检查镜像跨度与静态预留。[配置拒绝](tests/config.py)包含错误存储类型和错配功能，[指纹与符号检查](tests/profiles.py)验证配方实际参与构建。客户端依赖白名单和 Safe Rust 限制不变。
- 主机工具、构件目录、生成目录、编译器、锁文件及 OSDK 属于构建信任假设。哈希用于复核实验来源，不能防御篡改构建树。该机制未为任意第三方代码建立隔离，也不能阻止已依赖 OSTD 的受信适配层直接调用底层接口。新的设备与运行时接口仍须独立审查。

证据见[拒绝日志](results/p11/config.txt)、[三平台对照](results/p11/delta.txt)和[开发追踪](README.md)。

### S23 P12 外部应用和策略

P12 没有新增 OSTD 接口。沿用 S16–S22 的任务、服务、调度、内存和静态组装约束。IoT-Inv.24–26 属于上层的构建或运行时检查。

| 使用位置 | 依赖的不变量与复核 | 尚存假设 |
| --- | --- | --- |
| [主机组装](tools/extensions.py) | 私有目录生成只依赖 iot-api 的客户端，使用框架固定的 crate 根和禁止 unsafe 的编译约束。比较完整清单、角色、锁和 API 快照，拒绝重命名、可选、构建、过程宏、条件及传递依赖。检查实际 Cargo 指纹及启动图 | 信任工具链、OSDK、框架、主机缓存和临时目录。Cargo 指纹依赖固定版本。Safe Rust 不隔离编译进程的文件读取 |
| [任务与调度](runtime/adapters/runtime.rs) | 复用 TaskOptions::data、单 CPU 抢占保护与 IRQ 锁。扩展值限定为 Copy + Send + Sync + 'static 且不超过 64 B。Chain 在发布前按槽位、秩和外部初始化顺序建链，失败释放已完成步骤，正常退出先终结外部属性。当前任务属性在锁内复制，解锁后再调用标签函数 | 初始化器在禁止抢占的发布区间内执行，须快速返回且不阻塞。任务异常终止、panic 或永不返回不在正常回收证明内 |
| 选择和事件处理 | 选择器在任务上下文对固定的三个秩给出顺序。对每一步索引判界，调度锁内只使用数值表、当前候选和经复核的票据。抢占与时间片只使用关联常量。事件注册表由执行者独占，调用之间才可替换。事件上下文不提供线程让出接口 | 有界批次的优先级顺序不等于任意动态任务的调度算法。不能由类型推出公平性或时延上界 |
| 服务和内存 | 共享原有 Dispatcher 和 Pool。服务号、参数和调用上下文由内核绑定。先验证放置建议，再提供暂存空间，业务错误也经过离开钩子和回收。保留首个 16 B 块测试占用拒绝。全局堆只读取常量，尺寸、空闲顺序、保留策略与配置必须一致。槽位映射和释放复用同一类型 | 堆算法不会在分配锁内调用外部函数。缓冲池权限不限制第三方通过标准分配接口消耗其他可用内存 |
| 上下文和输出 | 借用内核私有对象并只暴露[契约](crates/api/src/lib.rs)。事件或线程回调不能安全延长借用、复制核心所有权或取得网卡句柄。模拟传感器每次核验授权。即使外部准入策略放行，核心仍用受检索引控制容量 | 同地址空间，外部程序可复制读取的数据。无信息流控制、硬件隔离或服务可用性保证 |

构建信任面新增 Python 扩展工具、SDK 模板及其生成规则。内核运行时授权面新增任务属性桥接、锁外选择与策略适配、上下文、服务缓冲和输出复核。六个扩展 crate 参与镜像执行，其正确性会影响业务。没有新增第三方主机构建依赖。验证依据见[负例与回放脚本](tests/external.py)、[主机拒绝记录](results/p12/extensions/host.txt)及[三平台验收](results/p12/extensions/summary.txt)。

### S24 P13 前重构 · 同一配方与实时就绪候选

[基线 ba660fbe0](https://github.com/le-monde-bleu/asterinas/commit/ba660fbe09aa15fea65e9436fdb9e23eaaa235d7)。OSTD 和 OSDK 源码未改。继续依赖 S11、S12、S16–S23。S23 的三任务排序只描述历史版本，本节取代其选择时机与固定六包假设。以下 IoT-Inv.27–30 均为上层约束。

| 编号与实现 | OSTD 或语言提供的前提 | 上层检查、失效后果和证据 |
| --- | --- | --- |
| IoT-Inv.27 [候选复核](runtime/adapters/scheduler.rs) | [disable_preempt](../ostd/src/task/preempt/guard.rs) 的守卫增加本 CPU 的禁止抢占计数，不能跨线程转移，析构时减少计数。禁止抢占期间中断仍可能到达。沿用 S19 的单核和 IRQ 锁前提 | 在锁内复制就绪票据，锁外只交付托管任务的秩切片。由位置映射回票据，提交与派发时分别对照完整快照。越界选择退到首个托管候选，失效或无建议走内核队首。相同秩不代表相同任务。遗漏复核可能派发已离队任务。启动、主动让出及终结触发提议。中断路径只读受限常量，不执行外部选择函数。见[重复秩与动态任务](tests/mix.py)和[非法索引](tests/external.py) |
| IoT-Inv.28 [线程创建和终结](runtime/adapters/runtime.rs) | [TaskOptions::spawn 与 Task::yield_now](../ostd/src/task/mod.rs) 提供任务运行与让出。Rust 的借用约束临时上下文，Drop 仅在正常析构路径可靠 | 线程获得函数指针形式的创建入口，事件上下文没有它。创建仍经 [Dispatcher 与 Controller](runtime/adapters/services.rs) 领取槽、验证属性并安装守卫。成功初始化计入 LIVE，守卫负责终结。失败回滚，不将拒绝的任务发布到队列。根任务占用一槽。动态用例拒绝秩 255，四个初始任务与一个子任务完成五次终结。计数出错可导致提前退出或永久等待 |
| IoT-Inv.29 [Gateway 放置策略](runtime/core/policies/checked.rs) | 沿用 S21 的池锁与内存所有权。区域适配、代次和范围由 [IoT Pool](runtime/core/assembly.rs) 保证 | 锁外调用策略，先用快照验证布局与空闲范围，建议失效则用内置策略，再在锁内提交。放置建议不能授权实际写入。单个生产者、最多三个并发帧是回退后存在可用区域的前提。服务池采用拒绝语义。见 [usize::MAX 与正常放置](tests/bridge.py) |
| IoT-Inv.30 [工作区与审计](tools/project.py) | 依赖主机工具链和受信任框架，OSTD 不审查 Cargo 清单 | 版本 1 和 2 共享可信临时构建。已声明的包逐项审核，选中集合须与绑定图相符，只有选中的客户端进入工作区和锁文件。逐文件核对复制内容，固定禁止 unsafe 的客户端根。复核实际依赖和启动图，防止引入越权接口。见[组合验收](results/pre13/composition.txt)和[扩展负例](results/pre13/extensions/summary.txt) |

保留同一地址空间与单核限制。受信任代码仍包括内核适配层和设备工作负载。锁外提议期间仍禁止抢占，不返回的策略会影响整机进度。测试覆盖重复秩、拒绝和实际执行路径，未穷举中断交错，也未证明调度公平性、最坏时延或恶意客户端隔离。

### S25 P13 外部周期事件与 UDP 应答

基于 5d4457e5c 的 OSTD。沿用 S13、S15、S18 的设备约束，S16、S17 的任务发布和服务路由，S19、S20 的派发边界和 S22–S24 的依赖与票据复核。运行条件为单核、已初始化时钟中断、可信核心独占设备。以[输入摘要](results/p13/inputs.sha256)定位版本。

| 条目和入口 | OSTD 保证与前提 | IoT 责任、失败影响与验证 |
| --- | --- | --- |
| IoT-Inv.31 [周期事件](runtime/adapters/runtime.rs) | [定时器](../ostd/src/timer/mod.rs)在当前 CPU 注册回调，IoT 在 services::tick 路径递增本地计数。三端 arch::read_tsc 读取体系结构计数器，不保证同频 | 仅授权模拟传感器的事件模型可启用 1–1000 tick 周期。在任务上下文按差值等待，再按事件输入更新读数，sample 复核权限。等待时不能屏蔽时钟中断。停表或回调不返回会停滞，调度可使采样延后。计数器只用于观测。见[拒绝日志](results/p13/gates.txt)和[温度输出](results/p13/developer/riscv64/temperature/run.uart) |
| IoT-Inv.32 [工作线程交接](runtime/adapters/net/datagram.rs) | OSTD SpinLock 保护单个槽位，WaitQueue::wait_until 按条件复查并等待。仅在可阻塞的任务上下文使用，不能带自旋锁等待。唤醒本身不存储报文 | 每个通道一个请求和一个结果。先写槽并释放锁再唤醒，对端在谓词中 take。唯一提交者收到结果后才派下一项，插件在锁外运行。改变并发度须重新证明不覆盖、不串答。插件不返回会阻塞接收，停机时两个常驻任务随镜像结束。见[应答回放](developer/p13/replay.py) |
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
| Inv.2，IoT-Inv.10 | [平台门面](runtime/platform/ostd/mod.rs)仅允许核心注册固定 tick 服务，单 CPU 初始化一次。先注册再短暂关本地中断写入闹钟，守卫不离开作用域。[原版守卫](../ostd/src/irq/guard.rs)为 !Send、!Sync，析构时恢复先前状态 | 对实际守卫要求 Send 触发 E0277，见 [x86-64](results/m1/x86_64/guard.txt)、[ARM64](results/m1/aarch64/guard.txt)、[RV64](results/m1/riscv64/guard.txt)。!Send 不能排除在本任务内持守卫阻塞，也不保护其他 CPU。违规可能造成死锁或丢失定时进展 |
| Inv.8，IoT-Inv.4、5 | OSTD 的运行互斥之外，核心负责候选合法性。[选择入口](runtime/core/framework/mod.rs)仅借用等级切片并检查返回位置。[调度器](runtime/adapters/scheduler.rs)在自愿调度点、队列锁外调用外部选择器，重新加锁核对快照和票据 | [单项替换](results/m1/x86_64/selector/run.uart)与[非法下标测试](tests/m1.py)。非法位置回退，失效提案不提交。普通代码不会因此成为锁内策略，仍可因 panic 或不返回影响系统 |
| Inv.7 的适用范围，IoT-Inv.2、3 | 模拟读数没有直接使用 MMIO，权限来自 [任务上下文](runtime/adapters/runtime.rs)与 Sensor 的 Option 状态。未授权的 observe 不能产生访问权。事件映射只获得 u32，事件上下文不提供让出接口 | [拒绝](results/m1/riscv64/denied/run.uart)和[授权](results/m1/riscv64/starter/run.uart)，另有 E0599 非法上下文测试。真实串口和 NE2000 沿用 S8、S13、S15、S18，未验证恶意 DMA |
| IoT-Inv.1、2，构建边界 | [普通包检查](tools/extensions.py)校验固定描述、清单、锁和 API，禁止自报关键权限。[元数据审计](audit.py)检查内核与普通包的声明、解析、实际来源、库目标和构建脚本。普通外部包的功能依赖只有 iot-api，编译器隐式依赖另列。框架和平台仍为同一受信 crate 的私有模块 | [主机拒绝记录](results/m1/host.txt)含错误签名、越界导入、构建脚本及伪造资格。[逐绑定记录](results/m1/evidence.txt)对应三端共 42 个端口样例。构建主机、编译器、生成工具和 OSTD 的受信性仍是前提，Cargo 检查不能隔离恶意主机或证明算法正确 |

关键路径目前仅保留 M0 的实验资格。普通包即使实现相同 Trait 也不能获得完整调度或堆注册权；后续需独立部署者审批和专用门面。

### M2 · 独立应用、协议处理和项目边界

基线 `606c784c0`，OSTD 0.19.0、OSDK 与公共 API 签名保持不变。沿用 S8、S13、S15、S16、S18、S20、S22–S25 及 M1。新增的是 IoT 框架的绑定和业务约束，未向 OSTD 归入新的安全保证。

| 依赖与约束 | 责任与验证 | 限制及失败后果 |
| --- | --- | --- |
| Inv.2、8，IoT-Inv.4、5、10 | [执行器](runtime/adapters/runtime.rs)在任务上下文构造应用。事件回调只借用 EventContext，线程入口借用 ThreadContext。定时器仅推进时间，业务回调不在 IRQ 中运行。外部应用未获得 Task、守卫或队列提交权限。见[事件](results/m2/aarch64/event/run.uart)、[线程](results/m2/riscv64/thread/run.uart)和[独立映射器](results/m2/x86_64/custom/clients.json) | OSTD 负责 CPU 状态与任务执行互斥。生命周期、任务准入、票据与权限是核心责任。单核同地址空间不保证应用不阻塞、不 panic 或满足截止期 |
| Inv.7，IoT-Inv.1–3 | [角色绑定](tools/providers.py)要求 v1 application.logic 的提供者种类与板级角色相同，缺省才使用内置路径。编译器检查 Device + Default 或两种 Stage 和 Default。外部代码只接收 Message、32 字节帧或 4 字节载荷，串口仍由 [Port](runtime/platform/ostd/serial.rs) 独占。Gateway 在释放帧池锁并复制数据后执行解码，再由收集任务编码回复。见 [Gateway 绑定](results/m2/x86_64/gateway/plan.json)和[帧记录](results/m2/x86_64/gateway/frames.json) | 角色标签和类型不能保证实际阈值、阀门状态和回复内容正确。两次 Stage 调用各自初始化实例，不保证跨调用保存状态。应用不能借助授权接口选择端口或发送目标 |
| Inv.6、7 的条件保持，IoT-Inv.12、13 的适用范围 | [UDP 适配器](runtime/adapters/net/datagram.rs)在释放输入锁后向工作线程传递请求副本，网络端持有应答地址。工业样例按三个设备分别使用原子最大序号，非法请求先拒绝，过载在调用应用前返回 2、lane 255。[仓库外记录](results/m2/public/industrial-gateway/packets.csv)含重复、旧序号、非法输入、突发和恢复 | 序号是[工业应用](applications/industrial-gateway/app/src/lib.rs)的业务属性，重启后重置，无发送方认证。通用 UDP 模板仅回显，不能继承工业序号保证。普通实现可返回错误业务状态，保留状态码属于协议约定。没有新 DMA 或 IOMMU 保证 |
| M1 普通包依赖边界，IoT-Inv.1、2 | [复制工具](tools/extensions.py)按固定文件列表创建独立项目，核对 API 快照、清单和组件类型。受信生成器重建 no_std 包，外部包只直接依赖 iot-api。内置三种业务使用框架分发的固定源码，外部工程只通过 ext-app 接入。见[主机拒绝记录](results/m2/host.txt)、[客户包指纹](results/m2/public/temperature/clients.json)与[复算脚本](tests/m2_report.py) | 项目自带的主机 cargo check 只适用于可信开发工程。它不替代目标包审计，不能视为恶意项目沙箱。生成和测试主机仍需可信 |

M2 的独立性指工程、入口和构建依赖。所有应用仍运行在内核态，未建立 Inv.5 相关的用户地址空间隔离。板级路径的对照使用同一业务源码，独立向量用于校验协议。

### M3 · 需求声明、静态绑定与平台适配

原版 OSTD 的接口假设延续 M1。需求解析、权限常量、构件审核和产品启动顺序属于上层框架的可信代码。应用和外部服务仍以普通包接入，声明无法获得关键路径资格。以下是本轮直接用到的保证及其边界。

| 关联项 | 在 M3 的使用 | 反例和验证范围 |
| --- | --- | --- |
| Inv.2、8，IoT-Inv.4、5 | [平台入口](runtime/platform/ostd/mod.rs)核对单核后安装调度器，由原有控制器准备任务记录，平台端通过 TaskOptions 发布任务。产品入口和实验入口分别注册一次 tick，在注册后开启时钟抢占。调度器内部保留 OSTD 的 Task、锁和就绪回调类型 | [宿主替身](runtime/platform/startup.rs)检查启动顺序、多核拒绝和根任务失败传播。三端[旧回归](results/m3/m1/summary.csv)另查实际抢占、唤醒与退出。[IRQ 守卫](results/m3/m1/riscv64/guard.txt)不能跨线程发送。单核结果不外推到 SMP |
| Inv.1、4、9、10，IoT-Inv.11 | [堆适配器](runtime/platform/ostd/heap.rs)保留原有 Slab、HeapSlot 所有权、对齐检查和释放路径。外部服务只收到复制后的数值，不持有堆槽或真实帧。链接器对镜像跨度与全局栈、堆预留之和进行检查 | [负例](results/m3/riscv64/state.txt)通过目标 Rust 编译器拒绝过小的 Plugin 状态上界。这只约束一个入口实例的静态布局，不限制独立 static、递归、任务栈峰值或堆申请，也不能证明无内存耗尽 |
| Inv.7，IoT-Inv.2、3 | [解析器](tools/demand.py)复核接口版本、上下文和独占资源，底层 [UART](runtime/platform/ostd/serial.rs) 与 [网卡](runtime/platform/ostd/nic.rs) 仍由 Lease 与受信平台代码持有。UDP 传递请求副本，依赖 UART 停止通道不会授予应用 UART 读写能力 | [主机反例](results/m3/m3-host.txt)拒绝重复占用 uart0、直接要求平台私有接口和撤销许可。早期日志仍与协议共用串口硬件。Inv.3、6 仍仅有条件适用，NE2000 使用程序控制 I/O，未验证恶意设备或 DMA |
| Inv.4，IoT-Inv.1、2 | [配方](tools/assembly.py)将需求与部署许可交集固化为关联类型和常量。[上下文](runtime/adapters/runtime.rs)在调用服务、发布、创建子任务和提供传感器读数前检查能力。无标签或读时钟权限时兼容接口返回 0，其他拒绝返回 Denied | [线程对照](tests/fixtures/m3_thread.rs)有额外部署许可但未声明读传感器和派生任务，均必须失败。普通包可见原有 trait 方法，受限的是可执行操作。返回 0 不等于隐藏时间侧信道。旧 v1/v2 配置沿用原权限语义 |
| 构建可信边界 | [构建器](tools/project.py)复查实际 Cargo 包、特性、ELF 符号和预算。[裁剪证据](results/m3/x86_64/product-pruned/closure.json)与[正对照](results/m3/x86_64/product-industrial-gateway/closure.json)配对。已禁用的网络包携带编译失败哨兵，组装后不进入应用依赖图 | 解析顺序描述启动依赖，不赋予包执行初始化钩子的权力。摘要用于核对来源，不是签名或对抗恶意工具链的证明。符号缺失单独不能证明代码不可达 |

Inv.5 仍未启用。所有应用和服务处于同一内核地址空间。Safe Rust、依赖约束和授权检查不能隔离 panic、死循环与拒绝服务。

## M4 · 受审任务管理与完整调度器

适用于选择 [modules] 关键模块的系统。普通 Selector 仍使用原来的锁外路径。未改 OSTD、OSDK。应用、策略和受审模块仍在内核态，Inv.5 不适用。

| 前提 | 新路径实际依赖和上层责任 |
| --- | --- |
| Inv.1、4、8，IoT-Inv.4 | OSTD 构造内核栈、保存上下文并约束任务 CPU 归属。[适配器](runtime/adapters/modular.rs)独占真实 Task 数组，在本地 IRQ 守卫和同一把锁下设置与清除 CPU。Wake 还核对 Arc 身份。OSTD 不验证上层代次、阶段或配额。单 CPU 运行未验证 SMP。 |
| Inv.2、8，IoT-Inv.4–6、10 | 禁止抢占不阻止 tick。版本由[核心账本](runtime/core/engine.rs)提交，按槽、代次、阶段和版本复核迁移，在草稿上校验就绪集合和候选。enqueue 返回值仅表达抢占请求。Wait 与 Exit 由 OSTD 回调驱动，普通初始化与终结放在锁外。已发布任务可能先于创建者返回而退出，创建者不得二次撤销。 |
| IoT-Inv.1、2 | [审核清单](critical/approval.json)由部署者在应用外指定。绑定检查目标、契约、上下文、文件和摘要，复查编译依赖。关键实现只获得[值接口](contracts/rt/src/lib.rs)，不传递 Task、锁、IRQ 守卫或设备。清单不是签名，假设部署者及构建环境可信。 |
| IoT-Inv.5、6 | 环形队列、位图队列或 EDF 私有堆中只有一个拥有顺序。换模块发生于编译期。EDF 比较要求有效截止期跨度小于半个 u64 周期。调度错误、饥饿、锁内超时、断言失败仍可能影响整个系统。 |

受审包进入调度完整性和可用性的可信计算基。Safe Rust 和依赖约束无法证明调用有界、无阻塞、无重入、无分配或无日志，新增实现须逐项人工核对。主机[模型与拒绝测试](results/m4/model.log)覆盖预留后撤销，未在真实 OSTD 中注入物理页耗尽。[单核矩阵](results/m4/modules.csv)分别列出时钟请求和选择不同任务的次数。计数不能证明时限，也不能把每次选择归因到唯一一次中断。

## M5 · 服务池、Gateway 帧池与全局堆

适用范围为选择 mem.* 模块的产品镜像。M4 的调度不变量仍独立成立。未更改 OSTD 与 OSDK。普通应用只使用业务接口，不获得块凭证、物理地址或页对象。全部仍在内核态，Inv.5 不适用。

| 依赖 | M5 保证、责任与证据 |
| --- | --- |
| IoT-Inv.7、8 | [Arena](runtime/core/arena.rs)持有实际存储，构件修改私有状态草稿。重新核对地址范围、对齐、重叠、epoch 及变更后的占用集合。借用限于请求长度，归还消耗凭证并清零预留区。服务头也走同一个后端。异池操作必须保留原凭证。[主机参考账本](results/m5/memory.txt)检查碎片、失败原子性和复用，[编译记录](results/m5/memory-host.txt)检查 E0382。不能据此推导任意构件没有内部逻辑错误。 |
| Inv.1、4、9，IoT-Inv.11 | [门面](runtime/platform/ostd/memory.rs)持有唯一 Slab 所有权，受审包仅得到尺寸、索引与占用结果。只有 OSTD 分配成功才登记新页。满页仍保留在所有者数组，归还按实际页地址和大小类复核，只有计数归零才销毁页。大块走 HeapSlot 专用接口。Inv.9 对逐页后端无 Slab 义务。 |
| Inv.10、IoT-Inv.11 | [审核读取器](tools/memory.py)和目标 const 断言限制大小类与顺序。注册映射和实际分配复用[同一分类函数](contracts/memory/src/lib.rs)。上层检查结果大小和物理对齐，OSTD 核对布局和指针。每个镜像核验一对注册符号及实际后端，见[符号记录](results/m5/m5/riscv64/probe-binary-slabs/symbols.txt)。 |
| Inv.2、IoT-Inv.1、2、10 | 全局堆使用静态 Bank 和禁用本地 IRQ 的自旋锁，Gateway 在帧池锁内操作，服务池由单任务持有。审核者负责验证循环上界、无堆递归、无日志、无阻塞及无重入。M5 包属于内存分配正确性和可用性的可信计算基。部署者控制审核文件及构建环境，摘要不能替代来源认证。 |
| 失败边界 | 可失败调用对非法大小和对齐返回错误，Slab 索引最多 256 页。[独立镜像](results/m5/m5/riscv64/abort-bits-pages/run.uart)验证真实全局分配失败触发 OSTD abort。不得把分配失败解释为所有应用均可恢复。单核、有限序列和计数平衡不证明多核互斥、无泄漏或最坏时延。 |

## M6 · 业务分发、执行器和原请求应答

基线 M5 `b956fac0f`。沿用 S13、S15–S18、S22–S25 和 M4、M5。单核，所有应用运行在内核态。OSTD/OSDK 保持原样。下表区分底层依赖与 IoT 责任。新增授权、票号和服务语义均由上层落实。

| 依赖 | 上层维护方式和失效边界 |
| --- | --- |
| Inv.1、2、4、8，M4、M5 | [执行适配](runtime/adapters/flow.rs)通过原有任务、等待队列和锁把数据转交给工作线程。先写槽后唤醒，通过谓词取走数据，释放锁后才执行回调。任务切换、内核栈和守卫仍由 OSTD 管理。使用定制堆时继续依赖 Inv.9、10 和 M5 审核。线程唤醒和时钟进展是活性前提，单核实验没有验证 SMP。 |
| IoT-Inv.1、2、30，S17 | [组装器](tools/flow.py)生成静态类型绑定、角色摘要和任务预算。[授权入口](runtime/core/gate.rs)不把身份、许可、上下文或特权函数交给分发器。复核服务签名、参数、调用目标、单次执行和栈式退出。只有线程可以请求阻塞操作，中断保持静态入口。任意 Result 错误返回均经过[服务池归还](runtime/adapters/runtime.rs)。不回滚插件已修改的私有业务状态。 |
| IoT-Inv.31，S25 | [温度驱动](runtime/adapters/samples.rs)逐次检查 Image::SENSOR，服务 7 校验原值，应用获得受限 Context。读数为模拟输入。旧路径的授权继续有效。 |
| IoT-Inv.32、33，S25，Inv.6、7 按平台沿用 | [UDP 端点](runtime/adapters/net/flow_udp.rs)保管 NIC、报头、消息和 4 个槽。执行器只获已发布的票号。按队首、通道和消费状态复核，计数器耗尽拒绝继续，处理结果须回显工作票号。只向原请求应答。忙回复由核心生成。单个交换完成后再提交下一项，乱序并行返回不在本轮范围。业务内容、对端身份及网络可靠性没有保证。 |

[模型](results/m6/flow-model.txt)验证异常处理链、票号和在途排空。[组装负例](results/m6/flow-host.txt)与[构建及板级记录](results/m6/flow.csv)验证拒绝、外部 crate 边界和真实路径。普通构件没有 OSTD 依赖。主机、工具链、核心和受审关键构件仍受信任。Safe Rust 和依赖审计无法排除死循环、panic、资源耗尽或恶意业务输出，不能由此推导出应用间地址空间隔离。

## M7 · 冻结接口与外部实现验收

从 M6 `f366e29d2` 出发。沿用 M4–M6 及 S17、S22–S25。没有改动 OSTD 和 OSDK。框架的受信边界包括受控的构建环境、依赖检查、IoT 核心和部署者认可的关键实现。普通构件能影响业务正确性和可用性。全部应用仍在同一内核地址空间。

| 条目 | 依赖与维护点 | 证据和限制 |
| --- | --- | --- |
| M-01 · IoT-Inv.30 | [审核包](sdk/examples/m7/review.json)限定代码、依赖与描述。根目录由部署方控制。普通分发器、服务集合和执行器只能依赖值接口，不能从应用清单授予调度或内存权限 | [分层检查](results/m7/layers.txt)、[外部模型](results/m7/model7.log)和[依赖指纹](results/m7/m7/riscv64/svc-all/clients.json)。摘要检测字节漂移，不验证审核者身份。冻结框架与可写客户工程分离。未抵御恶意工具链 |
| M-02 · IoT-Inv.28 | 沿用 Inv.1、2、4、8。list 按完整键查找，states 只保存槽阶段，代次、发布、回滚和 OSTD Task 归属仍由 [Engine](runtime/core/engine.rs) 和 [适配器](runtime/adapters/modular.rs) 复核 | [状态模型](developer/m7/host.py)与[发放退出](results/m7/m7/aarch64/controller1/run.uart)。单核没有覆盖 SMP 的并发过期竞争 |
| M-03 · IoT-Inv.27 | rotate 经 ReadyQueue 取出和重新排队，line 只移动有界数组。禁用本地 IRQ 的锁保护提交。OSTD 负责实际切换，核心复核任务集合与键 | [单项替换](results/m7/substitutions.csv)、[调度轨迹](results/m7/m7/x86_64/scheduler1/run.uart)。外部实现必须保证有界进展，类型系统不能证明公平性 |
| M-04 · IoT-Inv.29 | 沿用 Inv.1、4、10，Slab 对照另依赖 Inv.9。cells 管理 16 个单元，实际字节存储、重叠和释放由 Arena 检查。bytes 只对整页做 checked 记账，槽构造与页归还保留在 OSTD 及内存适配器 | [外部六包代码量](results/m7/effort.csv)和[堆对照](results/m7/performance.csv)。活动页数不等于应用私有页数，8 MiB 链接预算不强制动态页配额 |
| M-05 · S17 | [生成器](tools/flow.py)对外部基础服务包静态复核 7、42、83 各一次。运行时 [Gate](runtime/core/gate.rs) 复核路由元数据和调用上下文，错误不提交。中断路由未开放 | [分层重放](results/m7/layers.txt)中重复号被 E0080 拒绝，同号错签名在 Gate 初始化时拒绝。服务实现可以产生错误业务值，内核不为业务结果背书 |
| M-06 · IoT-Inv.31–33 | 继续沿用 S25 的 Inv.6、7 平台前提。direct 执行器只能获得票号和受控回调。硬件与原报文、队首消费和应答保留在核心 | [双端口记录](results/m7/m7/riscv64/udp-time1/peers.json)、[运行计数](results/m7/samples.csv)。没有增加自由发包、认证或故障隔离能力 |

[测量构件](experiments/probes/meter.rs)仅在专用镜像启用。开始前的堆请求直接透传。测量区间内使用平台计数器和静态原子量，在锁外统一打印。不为测量取消运行时检查。计数包含计时和调度扰动，无法给出实板截止期或最坏时延保证。原子量只用于观测，不作为权限或调度依据。单次引导内计数远低于 64 位上限，未设计长期运行溢出处理。

## R0–R1 · 基线与目录的信任边界

基线为 M7 `6f163f3b9`，沿用 S22、S23、S25 及 M4–M7。
[历史台账索引](results/r0/invariants.csv)按原提交行号定位。
本轮未迁移内核接口，未改变启动宏、任务、内存、中断或设备访问路径。
没有新增 OSTD 保证。下列约束属于宿主工具与证据管理。

| 条目 | 责任与前提 | 失败后果、复核与限制 |
|---|---|---|
| R0-01 · 构建来源 | 固定 Git 提交、原始输入与工具链。在隔离副本恢复换行前要求内容摘要命中 M7 记录 | 输入漂移会污染资源对照。[首轮](results/r0/initial-eol.csv)与[恢复记录](results/r0/normalize.log)分开保存。封存前后核对不阻止临时修改 |
| R1-01 · 目录不授予权限 | [目录](tools/inventory.py)供检索，角色上下文与 review 要求来自受控规范。外部关键包仍经原 critical 和 memory 审核，普通包不能用声明替代审核 | 避免把可发现性当作可部署性。[差分](results/r1/host.log)复测自审批、错误目标、摘要漂移、依赖与契约拒绝。索引本身不保证算法正确、回调有界或身份真实性 |
| R1-02 · 角色与资源所有权 | 沿用 M4 队列归属和 M5 资源归还规则。EDF 持有内部队列，FIFO 组合 ring 或 bitmap。服务与执行仍由 M6 Gate 和适配层约束 | [组合反例](tests/r1_index.py)检查额外队列和错误角色。[板级对照](results/r1/comparison.csv)检查任务顺序、池归还、耗尽及服务输出。覆盖单核 QEMU，未验证 SMP、实板和故障隔离 |
| R1-03 · 检查与构建分离 | 仅测试进程代入新候选表，生产生成器不读取结果归档。Rust 编译、依赖审计与运行时检查保留 | [兼容测试](results/r1/compat.log)及[拒绝对照](results/r1/rejections.csv)复核已有检查。共享校验函数可能存在共同缺陷，R2 切换前仍需独立预期表 |

## R2 · 构建期计划、静态绑定与暂存一致性

沿用 S22、S23、S25、M4–M7 及 R0-01、R1-01、R1-02。
R1-03 的测试期目录对照已转为生产选择与复核，原始 R1 实现保留在独立的基线目录。
[本轮入口](tools/assembler/resolve.py)未新增 OSTD 调用，内核启动、IRQ 受限区、调度、任务对象、页分配和设备委托入口均未移动。
以下是 IoT 框架及受信构建工具的义务。

| 条目 | 责任与前提 | 失败后果、复核和边界 |
|---|---|---|
| R2-01 · 选择与授权 | [角色映射](tools/assembler/registry.py)来自受控目录。普通客户不能自批。关键包仍逐请求核对摘要、目标和契约，生成前再核对角色边 | 错配可能将其他实现带入关键上下文。[独立进程对照](results/r2/pairs.log)、[宿主反例](results/r2/host.log)覆盖越权、错误角色和失配。目录与部署审批本身须可信 |
| R2-02 · 已验证输入 | [Plan](tools/assembler/plan.py)持有已选源码与配方，不重新读取应用来决定绑定。归档 JSON 不能作为授权。探针只由测试侧派生，与普通计划分开 | 避免检查结果与实际源码分离。[测试](tests/r2_host.py)验证解析后修改应用、替换源码副本和非法探针。摘要只用于一致性检查，不能证明来源真实 |
| R2-03 · 构建与缓存 | [工程生成](tools/project.py)区分工具链、锁、平台与计划，清单变化时隔离旧启动工程。[暂存复核](tools/assembler/emit.py)比较源码、配方、绑定和配置，保留 Cargo 审计 | 防止构建错误配置或复用旧绑定。[漂移测试](results/r2/validation.log)及[实际镜像](results/r2/comparison.csv)交叉验证。要求构建目录、解释器和编译器受控，不覆盖并发篡改或恶意宿主 |
| R2-04 · 运行时约束 | 仍由 M4 的任务账本、M5 的分配和回收复核、M6 的 Gate 以及 OSTD 平台适配执行原有检查。计划不授予任务句柄、裸设备或内存访问能力 | 每版 42 项正常启动、3 项预期耗尽，45 对 ELF 摘要一致。仅覆盖单核 QEMU 配置，不能外推任意实现、SMP 或真实硬件 |

## R3 · 契约、实现与审核包迁移

沿用 R2-01 至 R2-04 和 M4–M6 的上下文限制。
三平台均使用原版 OSTD。未改变 CPU 数量、中断上下文、调度器注册、分配器注册或设备访问路径。
以下义务由 IoT 框架和构建环境承担。

| 条目 | 约束与检查位置 | 证据及边界 |
|---|---|---|
| R3-01 · 契约同一性 | [兼容入口](crates/api/src/lib.rs)在同一 crate 内引入应用和策略定义。SDK 从相同输入生成独立源码，保留 no_std 与 forbid(unsafe_code)。完整构件只依赖对应域的值接口 | [接口核验](results/r3/library.log)对照 R2 的 23 个公共 Trait、3 个域契约和 18 个实现。应用和策略仍共享 iot-api 的可见符号，目录不构成权限边界 |
| R3-02 · 审核包可移植性 | [读取器](tools/library.py)只对框架指定的标准根校验并还原唯一的契约相对路径。外部部署根继续采用原白名单、依赖和摘要。每个导出包按原清单二次复核，审批权仍属于部署者 | [路径和依赖反例](results/r3/library.log)、[外部替换](results/r3/external.log)。仅对可移植文本计算原审核摘要，文件本身的路径变化另行核对。依赖可信检出、构建目录和审批清单，无法抵御恶意宿主 |
| R3-03 · 暂存和回切 | [生成器](tools/project.py)将兼容入口、策略和契约源码加入构建前复查。任务对象、页与设备仍留在原平台适配路径，核心复核任务状态、布局、资源回收和服务权限 | [暂存漂移反例](results/r3/host.log)、[回切复核](results/r3/validation.log)、[标准模型](results/r3/standard.log)。替换发生在重新组装和启动时。测试不证明任意回调的终止性、调度公平性或分配器正确性 |

## R4 · 核心规则与平台权限

沿用 M4–M6 及 R2、R3 的审核和运行时约束。单 CPU 假设不变。
原版 OSTD 和 OSDK 无修改。核心可单独编译，产品镜像仍由同一内核 crate 的私有模块协作。
下面的分层检查属于 IoT 侧义务，不赋予 OSTD 新的保证。

| 条目 | 依赖的保证与上层责任 | 证据及边界 |
|---|---|---|
| R4-01 · 启动和时钟 | [平台入口](runtime/platform/ostd/mod.rs)通过 OSTD 取得 CPU 数、任务创建与时钟操作。[镜像](runtime/image/entry.rs)注入调度器安装、根任务与 tick 入口。[引导顺序](runtime/platform/startup.rs)检查单核，安装成功路径先注册调度器再创建根任务，先注册时钟再使能抢占 | [启动模型](tests/m3_host.py)、[中断守卫反例](tests/m1_board.py)。OSTD 守卫限制本地中断保护范围，探针在守卫存活期间取时与设置闹钟。守卫不能在线程间转移，不能据此推出 SMP 正确性 |
| R4-02 · 核心和回调 | [引擎](runtime/core/engine.rs)、[分配账本](runtime/core/arena.rs)和 [Gate](runtime/core/gate.rs)校验提议，核心不依赖 OSTD。适配器使用 OSTD 的类型化任务数据、锁和等待队列，控制回调时机。[同步通道](runtime/platform/ostd/channel.rs)的单请求协议由调用方维持 | [核心隔离编译](tests/r4_layers.py)、[契约模型](tests/contracts/)。Rust 借用约束和 OSTD 同步原语不保证业务次序、公平、无死锁或回调可用性 |
| R4-03 · 网络和设备 | [NIC](runtime/platform/ostd/nic.rs)通过原有 OSTD 端口或 MMIO 接口操作设备，独占租约和 MAC 的选择由 IoT 负责。网卡初始化和复位使用相同地址。[UDP 适配器](runtime/adapters/net/flow_udp.rs)保有端点，客户端只接收报文副本、通道编号并返回值 | [双端口测试](tests/m6_fixture.py)核对回包归属。[旧会话](applications/session.rs)负责序号、去重与业务处理。数据正确性、网络认证及外设真实性超出 OSTD 的内存安全保证 |
| R4-04 · 应用来源和裁剪 | [审计器](audit.py)固定 iot-apps 的清单及应用库入口。应用与完整构件不能直接依赖 OSTD。[工程生成](tools/project.py)检查计划、内部 UDP 特性、实际应用特性及暂存副本摘要 | [裁剪测试](results/r4/layers.log)及[配对复核](tests/r4_report.py)。应用均在内核地址空间内，目录和 Cargo 特性无法替代硬件隔离。构建主机、清单、受审关键包及镜像入口仍需可信 |
| R4-05 · 全局堆与时钟回调 | OSTD 注册每 CPU 时钟回调时持有本地中断守卫并保存装箱回调。平台保留泛型和 Send、Sync、静态生命周期约束，传入零大小函数项。堆探针在平台层按特性开启，维持分配器关键路径不打印、不递归分配的义务 | [时钟对照](results/r4/clock.csv)与[独立构建](results/r4/standalone.log)。六组负载修复前多占一页，修复后与 R3 相同。资源差异属于 IoT 实现选择，OSTD 不承诺任意回调均无分配 |

## R5 · 工程生成、计时与独立重放

沿用 R4-01 至 R4-05。没有新增 OSTD 调用或改动 OSTD、OSDK。下列构建与验证义务由 IoT 侧承担。

| 条目 | 依赖条件与上层责任 | 证据及失效边界 |
|---|---|---|
| R5-01 · SDK 与审核 | [模板](sdk/templates/)和[示例](sdk/examples/m7/)只提供输入。客户端仍经契约、依赖审核和部署者审批，进入示例目录不能取得 OSTD 权限。审核关键包时仍校验来源、版本与内容 | [外部客户检查](tests/assembly/layers.py)、[历史诊断](results/r5/rejections.csv)和[部署证据](results/r5/records/m7/)。示例 review.json 只用于实验，实际部署不能让应用自批 |
| R5-02 · 镜像边界 | 平台持有 OSTD 对象，根入口保留启动宏。生成的[客户库根](runtime/image/osdk/plugin.rs.in)要求 no_std、禁止 unsafe，组装器检查包装和暂存文件。Cargo 图及最终特性仍须与计划一致 | [生成器](tools/assembler/image.py)、[绑定核对](tools/assembler/emit.py)、[三平台核对](results/r5/validation.log)。构建主机、工具、模板和审批记录本身必须可信。哈希不能证明程序语义 |
| R5-03 · 计时 | [计时探针](experiments/probes/meter.rs)经平台读取计数器，按原有单 CPU 和受控运行阶段的条件汇总原子计数。临界路径不分配或打印。启用探针仍需已验证的模块组合，计时源码也受暂存摘要保护 | [开关与漂移反例](results/r5/layout.log)、[符号和启动记录](results/r5/probes.csv)。原子计数不提供跨 CPU 的一致快照，计数器读数不等价于墙钟或最坏执行时间。未启用 m7-meter 的镜像不含这一计时模块，独立的 heap-check 功能保持原语义 |
| R5-04 · 实验重放 | 导出客户和复现脚本在宿主执行，不进入客户依赖闭包。部署清单与运行源码分开保留，计时回放核对启动介质摘要 | [独立工程](results/r5/standalone.log)、[启动分类](results/r5/boots.csv)及[复测](results/r5/tails.csv)。历史内核仅用于对照，归档无启动介质。未验证多核、硬件设备隔离与真实设备时延 |

## R6 · 模块选择、审批快照与只读接入

本轮仅变更宿主工具。以下检查由组装框架承担。运行时继续依赖原版 OSTD 的任务切换、锁与本地中断保护、内存和设备访问接口，未增加 OSTD API 或扩大客户权限。

| 编号 | 必须保持的约束 | 证据和边界 |
|---|---|---|
| R6-01 · 角色与执行上下文 | [选择器](tools/assembler/modules.py)按角色核对来源。[调度](tools/critical.py)与[内存](tools/memory.py)分别核对关键包的接口与调用上下文。内置队列排斥外部队列，同步线程不实例化事件执行器。最终模块边必须与请求选择一致 | [错边反例](results/r6/selection.log)、[历史差分](results/r6/host.log)与[绑定核对](results/r6/validation.log)。原有 OSTD 锁与 IRQ 保护仅覆盖受保护范围，不能证明客户策略有界、无死锁或公平 |
| R6-02 · 部署者授权 | 同一组装请求首次按需读取应用外审批文件，调度和内存分别匹配批准条目。新请求重新读取，不从计划、历史投影或旧请求继承批准。审核过的堆和调度实现仍需满足 OSTD 对回调及资源生命周期的要求 | [快照和路径测试](tests/assembly/r6_selection.py)、[包与清单对照](results/r6/library.log)、[历史拒绝](results/r6/rejections.csv)。信任构建宿主、部署者和受控文件系统。摘要匹配不能替代对关键算法语义的审查 |
| R6-03 · 只读框架 | 开发与构建输出位于外部工作目录。平台适配层持有 OSTD 对象，普通客户仍通过受约束接口访问。测试专用的受控缓存不来自外部客户 | [精简工程](results/r6/standalone.log)、[封存前](results/r6/before.sha256)和[封存后](results/r6/after.sha256)、[配对表](results/r6/comparison.csv)。摘要只核对文件内容与路径。只读限制用于开发阶段，所有应用仍在内核态，未验证地址空间隔离、多核或真实硬件 |

## 后续维护

新增功能时先核对论文不变量的适用条件，再列出上层新增约束和负责检查的组件，最后更新接口条目及验证证据。没有对应论文编号的上层约束单独保留。

每次接入 OSTD 接口、升级 OSTD、改变 CPU 数量或中断上下文时，同步新增或复核相应编号。阶段追踪中列出沿用、变化和新增的编号，写明源码版本与入口、保证、调用前提、IoT 验证点、失败后果、实验路径和未验证项。未在源码或契约中确认的性质标为假设。Rust 的所有权、Cargo 的直接依赖规则、IoT 的设备凭证与缓冲池账本分别记录，避免把这些性质归给 OSTD。
