# IoT 内核依赖的 OSTD 安全不变量

适用范围为 Asterinas `5b86e0fe3` 的 OSTD 0.19.0，x86-64、单 CPU、启用早期 COM1。P2 重构后核对。下表根据源码和接口建立，回归只覆盖调用路径。没有形式化证明、SMP 压测、越界故障注入或硬件验证。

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

## 后续维护

每次接入 OSTD 接口、升级 OSTD、改变 CPU 数量或中断上下文时，同步新增或复核相应编号。阶段追踪中列出沿用、变化和新增的编号，写明源码版本与入口、保证、调用前提、IoT 验证点、失败后果、实验路径和未验证项。未在源码或契约中确认的性质标为假设。Rust 的所有权、Cargo 的直接依赖规则、IoT 的设备凭证与缓冲池账本分别记录，避免把这些性质归给 OSTD。
