# 从空目录到第一个镜像

准备与 [P11 工具链](P11.md) 一致的 Linux 开发环境。需要 Python 3.11+、仓库指定 Rust、匹配的 cargo-osdk、GNU binutils、对应的 QEMU 和已缓存的 Cargo 依赖。x86-64 还用到 OVMF、GRUB 和 xorriso。只读框架须能在本地找到对应的 OSTD、OSDK 和工具链配置。开发目录和临时目录要可写。

从 iot-os 目录设置工具的绝对路径，后续只操作自己的项目。

```bash
TOOL="$PWD/tools/iot-build"
DEMO="$PWD/developer/p13"
WORK=$(mktemp -d)
cd "$WORK"
python3 -B "$TOOL" new starter
cd starter
python3 -B "$TOOL" check system.toml
python3 -B "$TOOL" graph system.toml
python3 -B "$TOOL" generate system.toml
python3 -B "$TOOL" run system.toml
```

默认 RV64 模板应输出 `EXT OUTPUT [20, 34]` 和 `IOT DONE`。新建项目必须使用尚不存在的目录。每次公开构建会创建私有临时工程，编译后将产物导出到配置旁边的 target/iot-build。最后打印的导出目录内，size.json 给出镜像相对路径和剩余字节，clients.json 列出实际外部包，target/profiles 下保存配方及依赖图。

## 替换为自己的应用

```bash
cd "$WORK"
cp -r "$DEMO" examples
python3 -B examples/create.py "$TOOL" thermometer riscv64 temperature
python3 -B "$TOOL" run thermometer/system.toml
python3 -B examples/public.py "$TOOL" smoke industry
```

应看到温度结果 `[29, 1030, 3200, 2028]`。工业示例执行两次 UDP 往返并通过 UART 正常关闭。直接 run 网络镜像会等待网络流量与串口停止信号，使用 public.py 可以自动配置转发和停止。公开示例只调用命令行、读导出信息并使用 QEMU，不依赖框架内部 Python 模块。

继续阅读[配置](configuration.md)、[应用开发](application-development.md)、[构件开发](component-development.md)、[体系结构](architecture.md)和[安全边界](security.md)。
