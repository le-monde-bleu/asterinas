# 独立开发者验收的复现方法

只想开发应用时按[上手指南](../../docs/getting-started.md)操作。此目录可整体复制到仓库外。create.py 与 public.py 走公开接口。bench.py、replay.py 与 report.py 供维护者复测，使用内部审计、板级模块或抓包校验器。所有 Python 脚本均打开断言运行。

## 从只读副本启动

使用[工具链环境](../../docs/P11.md)，准备干净 Linux 工作树，已构建 cargo-osdk、离线依赖及 QEMU。以下命令从仓库根目录执行，每个平台使用新目录。原始 iot-os、只读副本和 P10 副本需要能按相对路径找到同一份 OSTD、OSDK。只更改临时副本的模式。示例按普通用户执行，容器 root 在运行验收脚本时用 setpriv 去除绕过权限检查的能力。

```bash
set -euo pipefail
ROOT=$PWD
arch=riscv64  # 另两端为 x86_64、aarch64
export PATH="$ROOT/osdk/target/debug:$PATH"
export OSDK_LOCAL_DEV=1 CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
export CARGO_NET_OFFLINE=true OSTD_TASK_STACK_SIZE_IN_PAGES=128
F=$(mktemp -d "$ROOT/frozen.XXXXXX")
M=$(mktemp -d "$ROOT/manual.XXXXXX")
W=$(mktemp -d)
cp -r iot-os/{Cargo.toml,Cargo.lock,OSDK.toml,rust-toolchain.toml,budget.ld,*.sh,*.py,src,crates,applications,examples,tests,tools} "$F/"
chmod -R a-w "$F"
git -c core.autocrlf=false archive dec847edd:iot-os | tar xf - -C "$M"
cp -r iot-os/developer/p13 "$W/client"
mkdir "$W/out" "$W/reg"
B="$ROOT/iot-os/results/pre13"
sed 's/\r$//' "$B/$arch/pre/boot.lock" > "$W/out/base.lock"
sed 's/\r$//' "$B/composition/$arch/reverse-boot.lock" > "$W/out/memory.lock"
cd "$W"
run=(python3 -B)
if [[ $EUID == 0 ]]; then
    run=(setpriv --bounding-set=-dac_override,-dac_read_search python3 -B)
fi
"${run[@]}" client/gates.py "$F/tools/iot-build"
"${run[@]}" client/public.py "$F/tools/iot-build" public
```

最后一项固定在 RV64 做一次即可。试用者可以从 new 开始自行实现两个应用，不使用示例源文件，逐项记录用时、失败、查阅位置和需要维护者介入的操作。保留原始记录与匿名反馈的工作尚待真人试用。

## 完整矩阵和手动对照

在独立的干净工作树中逐平台执行。已有 regression 脚本把编译产物写入工作树的 target。测量部分的输出在工作树外。

```bash
(cd "$ROOT/iot-os"
 export IOT_ARM_ICOUNT=1
 bash cross.sh "$arch"
 bash acceptance.sh "$arch"
 python3 -B tests/external.py host
 python3 -B tests/external.py "$arch" "$W/reg"
 python3 -B tests/mix.py "$arch" "$W/reg"
 python3 -B tests/bridge.py "$arch" "$W/reg")
(cd "$M" && bash "$W/client/manual.sh" "$arch" "$W/out/base.lock")
cp -r "$M/report" out/manual
case $arch in
  aarch64) ext=qemu_bin ;;
  x86_64) ext=iso ;;
  riscv64) ext=elf ;;
esac
cp "out/manual/priority-gateway.$ext" "out/manual/kernel.$ext"
"${run[@]}" client/bench.py "$arch" out "$F"
"${run[@]}" client/bench.py "$arch" out "$F" --warm reg/kernel switch
python3 -B client/replay.py "$arch" out "$F" manual S6 custom temperature industry extensions standard S1 S2 S3 S4 S5 S7 S8 switch
for i in 1 2 3; do
  python3 -B client/replay.py "$arch" out "$F" cooperative quantum
  for k in cooperative quantum; do cp "out/$k/run.uart" "out/$k/attempt$i.uart"; done
done
cmp out/before.json out/after.json
python3 -B client/replay.py "$arch" out "$F" manual S6 custom temperature industry switch --wall
```

性能回放等待编译停止后逐平台执行。x86-64 先发一条非业务短报文完成地址学习，记录中的 74 条均为有效长度的业务请求。不要把 ARM 指令计时样本和普通 TCG 样本合并。时间片的三次重复只改变 hooks，固定 FIFO 和同一应用。

## 复算归档

从仓库内 iot-os 目录运行以下命令。report.py 会重建 systems.csv 和 performance.csv。也可以把三个 out 复制为新结果目录下的 developer/架构名，将 gates.py 标准输出保存为 gates.txt，再传入新目录。

```bash
r=results/p13
python3 -B developer/p13/report.py "$r"
python3 -B developer/p13/inventory.py
python3 -B tests/accept.py "$r"
python3 -B tests/extension_report.py "$r/extensions"
python3 -B tests/refactor.py results/pre13 "$r"
python3 -B tests/delta.py results/pre13 "$r" REF P13
```

原始系统配置、配方、依赖与客户端指纹、筛选符号、镜像尺寸和串口输出按架构和案例归档。内核二进制和 target 缓存未归档。首次失败见 failures 和各平台 cases.txt，修正后核对 slice.txt、attempt*.uart、retest.txt、retryS6.txt 或 more.txt。各文件中绝对路径、随机端口、计数器和计时依赖运行环境。
