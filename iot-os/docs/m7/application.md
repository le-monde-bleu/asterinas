# 应用开发 · 在仓库外计算采样均值

以已有 Linux 构建环境为起点。设置 IOT 为 iot-os 的绝对路径。使用同一版本的 OSTD、OSDK、Rust 和离线缓存。下面在全新的临时目录创建应用，示例程序只调用公开 CLI。

```bash
work=$(mktemp -d)
cp -r "$IOT/developer/m7" "$work/client"
cd "$work"
python3 -B client/create.py "$IOT/tools/iot-build" rolling riscv64
python3 -B "$IOT/tools/iot-build" graph rolling/system.toml
python3 -B "$IOT/tools/iot-build" build rolling/system.toml
```

1. [create.py](../../developer/m7/create.py)调用 `new --example temperature` 取得独立工程、接口副本和 Cargo 锁。入口为应用根目录的 `app/src/lib.rs`，其 Plugin 实现 EventApplication。替换为 [stats.rs](../../developer/m7/stats.rs) 后，累计和与样本数用 u64 保存，适用于当前有界输入。结果取整数部分。
2. `app.toml` 声明模型、状态预算及版本化需求。应用只需要周期、采样、发布能力。`system.toml` 给出平台、许可上限、输入与周期。去掉 sensor.read 许可应在组装阶段失败。允许列表不能代替应用需求。
3. 初次接入可删掉 `[modules]` 整节，验证最小路径。再加入分发器、服务包与执行器，见[普通构件](ordinary.md)。若配置需要 rt 或 mem 包，请阅读[关键模块审核](review.md)。
4. 用 29、30、200、28 验收。预期为 29、29、86、71。即使执行器或队列切换，顺序和结果也应保持不变。示例使用模拟采样，温度模板遗留的说明文件不代表新业务。

## 双向定位

| 需求或异常 | 从工程到运行 | 从记录回查 |
| --- | --- | --- |
| 输入与输出 | app.toml → [需求解析](../../tools/demand.py) → 生成的 SystemRecipe::start → [温度驱动](../../src/thermal.rs) → Plugin::handle | run.uart 的 EXT OUTPUT → vectors.json → app/src/lib.rs |
| 运行的构件 | system.toml → plan.json 的 module.* → recipe.rs 类型别名 | symbols.txt → clients.json → extensions.json 的源码摘要 → 原始实现 |
| 权限与错误 | permissions → bindings.json 的 view → [Gate](../../src/gate.rs) | 先查拒绝发生在组装、编译还是运行，再核对 app.toml 和 review.json |
| 预算 | 应用状态与任务预算 → 链接检查 | size.json 的 iot_image、slack → 同一配置的 text、data、bss 与构件选择 |

三端记录在 [m7](../../results/m7/m7/) 下。stats-min 是最小路径，stats-public 来自公开命令，stats-all 还替换了关键构件。测试工具额外调用内部构建与审计 API 来收集记录。真人试用另填[试用表](../trial.md)。
