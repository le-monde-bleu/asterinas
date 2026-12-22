# 普通构件开发 · 执行器、分发器和服务集合

在[示例工程](application.md)根目录创建 flow 文件夹。将下面三个样例复制到同名文件中。普通包由框架添加 no_std 和禁止 unsafe 的 crate 属性，只依赖 [ext-flow-api](../../flow/api/src/lib.rs)。名称以小写字母开头，只用小写字母和数字，最多 24 个字符。不同角色使用不同文件。

```toml
[modules]
dispatcher = "client.scan"
services = "client.checked"
executor = "client.direct"
```

| 角色 | 最小实现契约 | 可回切对照 |
| --- | --- | --- |
| [scan](../../developer/m7/scan.rs) | Plugin 实现 Dispatcher。构表拒绝重复和超容量。只查原服务号，按 2、1 进入，按 1、2 离开。即使调用失败也要退出链 | flow.dense 或 flow.sparse |
| [checked](../../developer/m7/checked.rs) | 实现 Services。TABLE 必须包含 7、42、83 各一次。apply 返回匹配的值类型。只公开基础服务形状，扩展的 95 仍限定于受支持的 scaled 组合 | flow.basic |
| [direct](../../developer/m7/direct.rs) | 实现 Executor。保存一个回调、拒绝重复注册、支持替换和停止。最多 4 个待处理票号。Stop 必须排空。WORKERS 为 0 | flow.event 或 flow.workers |

新构件先在应用副本上替换一个角色，运行 check 和 graph，再编译。诊断 `client flow role collision` 表示角色重名，缺失的 trait 或错误的静态服务表会在编译时失败。不要把串口、网卡或 OSTD 添加到客户端。执行器取得的是票号，原始请求和应答权留在核心。

核验示例见[组装结果](../../results/m7/m7/riscv64/stats-public/plan.json)及[运行记录](../../results/m7/m7/riscv64/stats-public/run.uart)。trace=2112 表示这条处理链。仅靠该轨迹无法区分 scan 与内置 sparse，还要看实际编译包、源码摘要和符号。集成与安全故障测试分别见 [board_run.py](../../developer/m7/board_run.py) 和 [host.py](../../developer/m7/host.py)。
