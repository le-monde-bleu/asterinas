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
