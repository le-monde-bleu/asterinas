# 实现和替换构件

从公开工具创建工作区。每个客户端使用 2024 edition、版本 0.1.0、公开类型 Plugin 和唯一的 iot-api 路径依赖。component.toml 的 name 要匹配注册表，kind 给出契约类别。只提交 src/lib.rs 的实现，框架负责生成禁止 unsafe 的库根。新包要同步更新成员表与 Cargo.lock，具体格式见[新增构件](REFACTOR.md)。不需要修改生成工程。

以下六项实现均可独立阅读。完整的开发者工作区生成器见 [create.py](../developer/p13/create.py)。在已复制的示例目录执行 `python3 -B create.py "$TOOL" demo riscv64 extensions` 再运行 `python3 -B "$TOOL" run demo/system.toml`。用另一个目录创建 standard 作对照。

| 实现和接口 | system.toml 中的选择 | 可区分的输入与预期 |
| --- | --- | --- |
| [选择器](../developer/p13/selector.rs) Select | scheduler.selector，hooks 显式 builtin | 对秩 3、2、1 选择离 2 最近的任务，同距按队列顺序。321 变为 231 |
| [时间片](../developer/p13/hooks.rs) SchedulerEventHandler | scheduler.hooks | 比较 cooperative 和 quantum。两者都用 [FIFO](../developer/p13/fifo.rs)。[探针](../developer/p13/slice.rs)忙等 12 tick 期间检查未切换，再创建低秩任务。在创建返回时观察另一线程是否已置位。分别输出 0 和 1 |
| [放置算法](../developer/p13/placement.rs) Placement | memory.placement 或 Gateway 的 memory.placement_provider | 从 64 B 处循环查找。服务池首块已占用，16 变为 64。Gateway 使用同一构件时 0 变为 64 |
| [统计属性](../developer/p13/task.rs) TaskAttribute、TaskInitializer、TaskFinalizer | task.extension | 每次成功创建递增序号，标签为序号乘 100 加秩。第二个任务的标签从 2 变为 202。终结时检查次数 |
| [过滤器](../developer/p13/filter.rs) ServiceRoutine | services.routine，injector 显式 builtin | 允许 10，拒绝 17。应用将 Denied 映射为 999 |
| [事件处理器](../developer/p13/handler.rs) EventHandler | execution.handler | 输入 6、13 先加 4 再送服务。与过滤器组合输出 [10, 999]，标准组合为 [6, 13] |

六项共涉及八次 trait 实现。FIFO 只用于固定对照条件，另计一个实现。时间片与选择器使用独立配置，避免无意中从选择器继承钩子。每个实现只需要自己类别的 trait。服务、事件和堆等组合绑定还有其他契约，单独替换时可显式选择标准提供者。

## 验证建议

先检查配置图，再观察生成的关联类型、实际包指纹和串口行为。仅看到包名不足以证明运行中执行了指定算法。选择器须返回当前切片中的索引，内核复核就绪票据。放置策略只返回偏移。全局堆不调用放置回调。不要在选择、初始化或终结中等待其他任务，否则可能影响系统进度。
