# Simulated action arbiter

This prototype isolates action proposals from execution authorization.
The script policy produces one segment per five observations.
The execution endpoint publishes a cycle every 20 ms and owns the applied setpoint.
It models one position coordinate for protocol work.
The input and output types use millimeters for that simulated coordinate.

## Components

- [Shared core](../../../libs/action-arbiter) implements the wire format, bounded proposal, execution-side fence and watchdog in `no_std` Rust.
- The native guest uses LibOS background VirtIO UDP and one application task.
- The host binary supplies a Linux arbiter, a scripted policy and the simulated execution endpoint.
  The host and guest arbiters share the core and wire format.

The execution endpoint starts in backup mode.
Arming allocates a new control epoch for the selected policy session.
The controller sends its cycle tick as the observation ID to the policy and to the arbiter.
The arbiter requires an observation it received in the current epoch.
It keeps the newest eligible proposal and issues at most one command for the next tick.
The execution endpoint accepts only that tick, checks the control epoch and policy session, and retains one command slot.
Backup holds the last simulated position.
A skipped tick drops its command, and three missed slots cause the local watchdog to revoke authority.
`invalidate` clears outstanding authority and issues a fresh observation under the existing policy session.
`revoke` enters backup until the operator arms a session.

## Build

From the workspace root inside the project development environment:

```sh
(cd kernel/libos/apps/action-arbiter/host && cargo build --locked)
cargo test --locked -p aster-action-arbiter
(cd kernel/libos/apps/action-arbiter && cargo osdk build)
```

The tests exercise the protocol and state machine directly.
The guest configuration uses the same x86_64 QEMU/OVMF setup as the UDP echo example.

## Start a local session

Use separate terminals for the arbiter, policy and execution endpoint.
For the arbiter, choose one of the following commands:

```sh
(cd kernel/libos/apps/action-arbiter/host && cargo run --locked -- arbiter)
```

```sh
(cd kernel/libos/apps/action-arbiter && cargo osdk run)
```

Start the two host-side endpoints:

```sh
(cd kernel/libos/apps/action-arbiter/host && cargo run --locked -- policy 1)
(cd kernel/libos/apps/action-arbiter/host && cargo run --locked -- controller)
```

Type `arm 1` on the controller's input once the three processes are ready.
The controller writes JSON Lines to stdout and status to stderr.
Use `invalidate` to exercise a fresh control epoch, `revoke` to select backup, and `quit` to flush and close the trace.
After restarting the scripted policy, start it with a new session ID and arm that ID.
Start a fresh arbiter when restarting the controller, because the arbiter binds the execution peer for the lifetime of the instance.

By default, the execution and policy channels reach the arbiter on loopback ports 18090 and 18091.
The policy receives observations on loopback port 18092.
In the guest, QEMU forwards the first two ports to 8000 and 8001.
The host CLI also accepts explicit endpoints, as shown by `--help`.
The UDP transport assumes an isolated local lab network and statically provisioned peers.
For the guest topology, confirm the attached host forwarding preserves the reply endpoint expected by the controller.

The protocol-only prototype supplies the shared arbiter core and trace boundary for later physics and timing work.
The trace uses one controller clock and includes applied command sequence, source observation, control epoch and mode.
Treat controller runs with dropped trace records as incomplete when counting applied commands.
The host polling adapter is a functional baseline.
A tuned real-time comparison and MuJoCo integration belong to the experiment stage.
