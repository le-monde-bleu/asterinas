# Rolling mean

Run iot-build check, graph and build with system.toml. The event handler
publishes the integer mean of the last three sensor readings, including
partial windows during startup. Append the following to system.toml to
increase each sample by ten before computing the mean.

```toml
[bindings]
"sensor.read@1" = "offset-sensor"
```

See vectors.json for both expected traces. The state bound covers Plugin,
not the stack, the core's output buffer or any heap allocations.

## Task and scheduler modules

From the iot-os directory, run the following against the deployment review
provided with the [M4 examples](../../docs/M4.md).

```bash
python3 -B tools/iot-build graph applications/window/edf.toml --review critical/approval.json
python3 -B tools/iot-build run applications/window/edf.toml --review critical/approval.json
```

Use fifo.toml or bitmap.toml to change the ready queue under the same
scheduler. EDF owns a heap and does not accept an external queue. All
three deployments use the same app and publish [3, 6, 8, 9].
