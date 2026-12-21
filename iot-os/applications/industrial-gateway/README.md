# 工业 UDP 网关

入口为 [app/src/lib.rs](app/src/lib.rs) 的 `Plugin`，实现 `DatagramWorker::process`。网卡所有者将 12 字节大端 GW 请求分发给两个工作线程。应用只处理副本，按设备维护最大序号。状态 0 正常、1 告警、3 重复、4 过期、5 非法。框架过载返回 2 和 lane 255，不调用业务。向量格式为设备、序号、读数、预期状态。四批突发后校验恢复。无持久化和身份认证。

[配置](system.toml)默认 riscv64，也支持 aarch64 和 x86_64。业务仅依赖随工程复制的 api 快照。先用框架对应的 Rust 工具链在本目录执行以下命令，IOT 指向框架 tools/iot-build 的绝对路径。

```bash
cargo check --workspace --offline --locked
python3 -B "$IOT" check system.toml
python3 -B "$IOT" graph system.toml
python3 -B "$IOT" build system.toml
```

最后一行输出导出目录，size.json 的 image 字段给出镜像相对路径。[测试向量](vectors.json)按顺序在同一次启动内执行。使用框架 tests/m2_public.py 或 tests/m2_board.py 做协议回放。单独执行 run 时，外设型应用会等待外部输入，不能按自动退出程序使用。无需在本工程启动 QEMU、注册中断或调用 OSTD。

## M3 产品入口

[应用清单](app.toml)声明所需接口，[部署清单](product.toml)授予相应权限。使用以下命令生成产品镜像。保留 system.toml 可复测 M2 实验路径。

```bash
python3 -B "$IOT" check product.toml
python3 -B "$IOT" graph product.toml
python3 -B "$IOT" build product.toml
```
