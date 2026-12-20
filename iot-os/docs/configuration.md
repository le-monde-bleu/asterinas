# 配置与诊断

`iot-build list` 输出内置目录。用 check 验证配置，用 graph 查看应用、端口与依赖，用 generate 检查静态配方。check 不能替代 build 的类型、常量和链接检查。每次修改都从开发者配置重新生成。

| 设置 | 可选项及默认值 |
| --- | --- |
| system | name 和 platform 必填，平台为 x86_64、aarch64 或 riscv64。version 默认 1 |
| 版本 1 应用 | application.package 取 base、monitor、actuator、gateway、udp、mixed。除 base 外要声明 uart0，udp 和 mixed 还要 ne2000 |
| 调度 | 默认 fifo，可取 priority、multilevel、round-robin。后者的 quantum 为 1 或 3，默认 3。队列默认为 packed，可选 ring |
| 任务 | 固定八槽，容量与上限相同。保留 priority 属性，可加入 dispatch-count |
| 执行 | Monitor、Actuator 默认 event，可改 thread。Gateway 使用 1 或 3 个线程，默认 3。mixed 使用 1 或 2 个，默认 1 |
| 内存 | 默认堆为 default，mixed 默认为 slab 并开启 check。另有 pages、dense。帧池有 first、reverse、best-fit、worst-fit、buddy。外部 placement_provider 不能与 buddy 合并 |
| 版本 2 | 必须声明 scheduler.policy 为 custom、memory.heap 为 slab、devices.sensor 为布尔值以及 execution.model。未绑定实现的端口使用标准构件 |
| 事件输入 | inputs 为至多 64 个 u32，默认 [4, 6]。period_ticks 默认为 0，即立即派发。1 至 1000 仅适用于已授权传感器的事件任务 |
| 网络工作线程 | 版本 1 的 UDP 可配置 application.worker，指向 kind 为 datagram 的包。未绑定时保留原 UDP 应用 |
| 预算 | resources.memory_budget 默认 8MiB，可声明 6MiB、7MiB，最终以链接结果为准 |

版本 2 的多任务设置、独立策略和组合提供者详见[绑定表](REFACTOR.md)。内置设备示例见 [examples](../examples)。从 [create.py](../developer/p13/create.py) 生成 S1 到 S8 之一可得到独立的完整配置，例如 `python3 -B create.py "$TOOL" demo aarch64 S6`。

## 定位错误

- 提示 unknown provider 或 incompatible binding 时，检查引用名称和 component.toml 的 kind。
- 提示 unapproved manifest 时，检查包名、唯一 API 依赖、源文件位置、工作区成员及锁文件。不要用未审核的开发者构建脚本生成内核。
- 提示 requires 或 claimed 时，先核对 graph 的资源与互斥要求。缺少声明时 graph 也可能拒绝解析。
- rustc 的 trait bound 错误表示提供者未实现匹配契约。E0080 还可能指向堆常量、属性大小或时间片限制。
- 链接提示 IoT budget exceeded 时查看链接跨度、固定栈与堆预留，调整组合后重新构建。
