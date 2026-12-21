# 开发应用

M2 起优先使用 [独立应用工程和模板](M2.md)。下文的 P13 工具仍可调用同一组工程。

[create.py](../developer/p13/create.py) 和 [public.py](../developer/p13/public.py) 只依赖 Python 标准库、公开 CLI 及运行所需的 QEMU。开发时可复制整个 developer/p13 目录到仓库外。bench.py 与 replay.py 是测量工具，复用框架内部审计和板级测试模块，不是开发应用的必要步骤。

## 温度监测与告警

[温度应用入口](../applications/temperature/app/src/lib.rs) 实现 EventApplication。实例持有告警状态与上次采样 tick。将 devices.sensor 设为 true，execution.model 设为 event，period_ticks 设为 3，inputs 设为 [29, 30, 200, 28]。适配层按 tick 投递模拟输入并更新 sample，回调只借用 EventContext。未启用周期模式时沿用旧模拟值 10。到期检查为轮询，可能因调度延迟而晚到。

| 样本 | 行为 | 编码 |
| --- | --- | ---: |
| 29 | 正常 | 29 |
| 30 | 达到告警阈值 | 1030 |
| 200 | 超过合法范围，保留告警状态 | 3200 |
| 28 | 恢复 | 2028 |

输出编码为状态乘 1000 加原样本。样例只处理给定的有限序列，输出上下文最多接受四项。接入其他输入须处理容量拒绝和数值范围。事件上下文不支持阻塞、创建线程或主动让出。

## 工业设备状态采集网关

[表驱动配置](../developer/p13/create.py) 中的 industry 选择 UDP、uart0 和 ne2000，通过 application.worker 绑定 [DatagramWorker](../applications/industrial-gateway/app/src/lib.rs)。内核准备两个工作线程，每个请求调用 process 一次。业务使用按设备分开的原子序号，不依赖请求落在哪个线程。

- 请求共 12 字节，依次为 ASCII GW、设备号 u8、版本 1、序号 u32、读数 u32。整数按网络字节序。设备号 0 至 2，序号从 1 开始。读数合法范围 0 至 100。
- 回复共 16 字节，保留请求前八字节，再写状态 u8、工作线程号 u8、排队 tick 数 u16 和结果 u32。排队时间超过 65535 时饱和。
- 状态 0 为普通，1 为紧急，2 为缓冲区已满，3 为重复，4 为旧序号，5 为字段无效。读数 80 起标为紧急。拒绝不更新序号。相同序号按重复处理，不对内容做一致性证明。忙回复由入口直接产生，线程号为 255。
- 队列按四条一批缓存，最早请求等待至少 10 tick 后开始处理。紧急是业务分类，没有抢占或插队保证。新建实例不保留上次启动的序号。传输使用隔离的 QEMU 用户网络，未提供认证、持久化和生产网络重试。

用 [public.py](../developer/p13/public.py) 自动分配宿主回环端口，发送两个设备的读数并校验回复。完整回放还覆盖 3 台设备、无效输入、重复和旧序号、突发与恢复。线程应用若不需要 UDP，可直接实现 ThreadApplication，使用 ThreadContext 的 spawn 与 yield_now。
