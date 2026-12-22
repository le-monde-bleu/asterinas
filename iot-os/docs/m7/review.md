# 关键构件审查 · 调度和内存

应用作者提供需求。部署方维护独立审核目录和目标平台白名单。目录不得位于应用中，应用也不得位于审核目录中。不要直接接受应用随附的审批声明。示例 [review.json](../../developer/m7/review.json) 固定本轮六份实现的审核输入，仅供复现实验。

1. 审查 [RT 接口](../../critical/api/src/lib.rs)和[内存接口](../../critical/memory/api/src/lib.rs)。一个包只含 Cargo.toml、component.toml 和 src/lib.rs。禁用构建脚本、符号链接、额外依赖、unsafe 和任意主机输入。接口包只含清单与库。审核目标包括上下文、队列归属、容量、状态上界和堆尺寸分类。
2. 逐路径检查。rotate 与 line 在 IRQ 受限区运行，必须有界且不睡眠。list 与 states 不拥有任务本身，必须维护代次与退出。cells 只处理 256 B 池中的 16 个单元。bytes 按字节记账，只请求整页 Large，不能递归分配、等待或持有 OSTD 原始对象。核心仍须检查队列、身份与最终归还。
3. 在独立目录复现审核。下例使用已核准的测试摘要和冻结接口构建部署副本。真实部署须由审核者先审读源文件、组件描述和依赖，按 [critical.package](../../tools/critical.py) 和 [memory.package](../../tools/memory.py) 规则核准规范化内容与适用平台，独立保管审批文件。

```bash
export M7_ROOT="$IOT"
export PYTHONPATH="$work/client"
cd "$work"
python3 -B -c 'from fixture import *; print(deploy(Path("approved")))'
```

4. 在 rolling 的 `[modules]` 中增加以下选择。只在使用服务暂存或 Gateway 帧池的工程中加入 `pool = "mem.cells"`。统计应用不申请这类资源。

```toml
scheduler = "rt.rotate"
ready_queue = "rt.line"
task_record = "rt.list"
controller = "rt.states"
global_heap = "mem.bytes"
```

```bash
python3 -B "$IOT/tools/iot-build" check rolling/system.toml --review "$work/approved/approval.json"
python3 -B "$IOT/tools/iot-build" build rolling/system.toml --review "$work/approved/approval.json"
```

5. 复核 [实际依赖](../../results/m7/m7/riscv64/stats-all/clients.json)、[任务和服务轨迹](../../results/m7/m7/riscv64/stats-all/run.uart)、资源开销和失败回滚。改变源文件后应先得到摘要不匹配。不要自动更新摘要使测试变绿。恢复旧包及原审批文件，再以相同向量复测。安全责任见[台账](../../OSTD_INVARIANTS.md)。
