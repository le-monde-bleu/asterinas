# P13 前重构 · 统一组装与构件边界

以 [P12 ba660fbe0](https://github.com/le-monde-bleu/asterinas/commit/ba660fbe09aa15fea65e9436fdb9e23eaaa235d7) 为基线。本文说明当前接口。测量与取舍见[开发追踪](../README.md)，安全假设见[台账 S24](../OSTD_INVARIANTS.md)。

## 从配置到镜像

1. [iot-build](../tools/iot-build) 的公开命令共用 [inspect 和 execute](../tools/extensions.py)。配置版本 1 表达设备工作负载及历史内置配置，版本 2 表达托管任务。版本决定字段语义，构件来源由具体绑定决定。二者都可以没有外部依赖，也都能接入本地构件。
2. [assembly.py](../tools/assembly.py) 解析内置依赖、互斥条件、资源声明和平台。托管任务复用基础启动配置并添加 runtime。注册表审核所有声明的本地包。[providers.py](../tools/providers.py) 按契约匹配名称，得到规范配置、功能闭包和绑定图。只有被引用的包进入内核工作区。未知名称、错配的构件类别和越界参数在 Cargo 前拒绝。trait 与关联类型由 rustc 验证。
3. [project.py](../tools/project.py) 统一生成工作区，按 TOML 数据结构创建清单与锁。内核源码、标准库和审计脚本逐文件复制并核对哈希。只有目标配方、外部包包装、清单和预算等构建输入由工具给出。审计器通过参数接收框架位置和所选包。两个版本均在临时目录构建，导出到新目录，详见 [P11](P11.md) 与 [P12](P12.md)。
4. [SystemRecipe](../runtime/image/system.rs) 的关联类型和 start 是静态装配接口。运行时没有 TOML 解析和动态加载。旧 Cargo 入口留给历史对照与拒绝测试，matrix 是回归工具。核心掌握任务状态迁移、票据、内存提交及设备授权。OSTD 保持原版。

| 位置 | 责任与边界 |
| --- | --- |
| [iot-api](../crates/api/src/lib.rs) | 统一公共契约，模板与实际构建使用同一 API |
| [iot-components](../crates/components/src/lib.rs)、[iot-apps](../applications/compat.rs) | 只直接依赖 API 的标准策略与业务，包括 Standard 和 Echo |
| [policies](../runtime/core/policies/)、[drivers](../runtime/platform/ostd/)、[workloads](../runtime/adapters/) | 分离内核专用队列和调度算法、设备适配、原有工作负载。需要私有票据或 OSTD 设备句柄的模块仍在受信任的内核 crate 中 |
| [runtime](../runtime/adapters/runtime.rs)、[scheduler](../runtime/adapters/scheduler.rs)、[services](../runtime/adapters/services.rs) | 将借用上下文、受检策略建议和生命周期接到实际任务。设备工作负载无需链接托管任务适配层 |

目录划分没有产生新的权限域。尤其是设备驱动和内置工作负载适配代码仍可使用内核内部接口。严格的依赖限制适用于独立客户端 crate。未开放替换 IRQ 内代码、底层驱动或全局分配器的任意回调。

## 从零选择托管构件

以下完整配置只使用内置 Echo，不需要开发者 Cargo 工作区。保存为 system.toml 后执行 `python3 -B tools/iot-build run /实际路径/system.toml`。

```toml
[system]
version = 2
name = "standard"
platform = "riscv64"
[devices]
sensor = false
[execution]
model = "event"
inputs = [13, 17]
[scheduler]
policy = "custom"
[memory]
heap = "slab"
```

默认创建一个秩为 1 的主任务，输出 [13, 17]。在 [new 模板](P12.md) 上保留 application.package 和 scheduler.selector，移除 memory.strategy、task.extension、services.routine 与 execution.events 的绑定，设置 scheduler.hooks 为 builtin。保留各包的声明以便下次复用。在原 execution 表中修改两行即可让外部应用和 Echo 同时执行。

```toml
ranks = [7, 2, 2, 4]
entries = ["idle", "main", "builtin", "idle"]
```

main 使用 application.package，省略时回落到 Echo。idle 只走任务生命周期。其余名称可直接指向已注册的 app。允许重复秩，任务身份由票据区分。一个系统选择一种托管模型。事件输入最多 64 个 u32，每个上下文的输出最多 4 项，应用须处理拒绝。线程可用 ThreadContext::spawn 申请新任务。初始工作任务为 1 至 7 个，根任务占一个槽，运行中总上限仍为 8。模板的三个任务和输入是显式示例配置。

### 新增构件

在开发者工作区添加 `components/gate`，声明 `[components.gate]` 下的 `path = "components/gate"`，并在 execution 表中设 `admission = "gate"`。将目录加入工作区 members，复用相邻构件清单格式，包名取 ext-gate，唯一依赖路径为 ../../api。同步在 Cargo.lock 中加入相同名称、版本 0.1.0、依赖 ["iot-api"] 的本地包。component.toml 如下。

```toml
[component]
name = "gate"
kind = "admission"
implementation = "Plugin"
```

src/lib.rs 只需实现这个端口。

```rust
pub struct Plugin;
impl iot_api::AdmissionPolicy for Plugin {
    fn accept(used: usize, _: usize) -> bool { used == 0 }
}
```

这项策略只允许一次发布。搭配会检查第二次发布失败的线程使用，见[动态用例](../tests/mix.py)。直接搭配对第二次发布调用 unwrap 的模板会触发 panic。

| 独立配置 | kind | 省略时的绑定 |
| --- | --- | --- |
| application.package 或 entries 直接引用 | app | Echo |
| task.extension | task | Standard 的 u8 属性及初始化和终结 |
| scheduler.selector | selector | Highest |
| scheduler.hooks | hooks 或 selector | 跟随选择器 |
| services.routine | service | 原值返回 |
| services.injector | injector 或 service | 跟随服务 |
| execution.handler、execution.admission | handler、admission | 跟随 execution.events，组合类别 events |
| memory.placement、memory.classes_provider、memory.order_provider、memory.reclaim_provider | placement、classes、order、reclaim | 跟随 memory.strategy，组合类别 memory |

显式 builtin 可覆盖组合绑定。全局堆仍仅使用通过静态核对的常量。构件数量不再固定为六个，新增已有类别的实现不改框架。全新类别仍需要设计契约、落实权限检查并接入调用点。

### 让原有 Gateway 使用外部策略

从 new 工作区保留 components 各表，其他内容使用 [gateway.toml](../examples/gateway.toml)。在 memory 表设 `placement = "first"` 及 `placement_provider = "my_memory"`。外部策略优先，内置 first 兜底。Buddy 拥有另一套分配与释放规则，拒绝与此端口组合。[适配器](../runtime/core/policies/checked.rs) 先复核候选区域，再由内核池验证代次。逆向扫描的首次偏移为 224，越界建议回退至 0。见[回放脚本](../tests/bridge.py)。

## 迁移和复测

旧 P12 工作区的 API 快照缺少新契约。用当前 new 在另一目录生成可信模板，比对并更新 api/src/lib.rs。要复现原来的三任务示例，显式保留新模板的 ranks、entries 和 inputs。不要用外部工作区覆盖框架 API。导出目录不再用作下次编译缓存。

按 [P11 的三平台流程](P11.md) 回放内置矩阵，再按 [P12 的复测步骤](P12.md) 运行外部、混装与 Gateway 测试。用 [refactor.py](../tests/refactor.py) 校验归档的图、实际依赖、启动锁、预算和串口标志，生成同案例资源差。负载峰值与启动探针的含义分开报告。P13 仍需按独立开发者的实际流程验收。
