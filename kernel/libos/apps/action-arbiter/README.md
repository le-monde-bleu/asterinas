# Simulated action arbiter

See [M3 host recovery experiments](M3.md) for deterministic replacement and
logical-time availability tests.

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
The execution endpoint accepts only that tick, checks the policy session and fixed observation age, and retains one command slot.
L1 also checks the control epoch and the start of the current authorization.
L0+ uses cancellation and queue flush with the same upstream arbiter, without the additional execution-side authority fence.
Backup holds the last simulated position.
A skipped tick drops its command, and three missed slots cause the local command watchdog to revoke authority.
Both groups also watch inference completions reported directly by the policy.
The progress watchdog expires after ten control ticks without a new accepted completion, even if buffered commands still arrive.
An action, repeated progress report or expired report cannot refresh it.
`invalidate` and `revoke` clear the execution slot synchronously and enter backup.
The controller retries cancellation on subsequent cycles until the arbiter acknowledges clearing its cached proposal.
Rearming requires the acknowledgement for the current cancellation.

## Selective recovery and execution receipts

Wire v2 requires matching binaries for policy, execution, host or guest arbiter,
and the relay. Rebuild the G1 image and U1 application before using them.
The scalar endpoint and MuJoCo share an action ID composed of epoch, policy
session, observation tick, proposal sequence, zero-based segment offset and
scheduled tick. The colon-delimited decimal string is independent of position.
The controller initializes the epoch from wall time. Use a fresh, unique epoch
namespace for each execution instance. Wall clock rollback is outside the model.

An owner can save the latest `Arbiter::checkpoint()` between events, then
consume the record with `Arbiter::restore(record, current_cycle)`. Keep the
record outside the replaceable object. Publish the latest state before
exposing a decision to another component. The caller must supply the surviving
endpoint's current cycle and invalidate state on cancellation or a session
change. The record tracks actual observation holes, the accepted sequence,
the remaining candidate and whether this cycle already emitted a command.
Restore rechecks candidate coverage. It never resets the execution clock,
renews progress, or grants authority. This API assumes a trusted, current
in-memory record. The process restart scenario still starts cold. Durable
storage, VM crash recovery and automatic checkpoint publication are out of scope.

`submit` only queues a command. `advance` selects it for a tick. Call
`commit` immediately after successful backend application and before the
next tick or transition. Only then does the endpoint send `Applied`.
The MuJoCo child echoes the action ID after stepping and writing its trace.
A receipt confirms a setpoint step, not a completed task. Keep the transport's
`ReceiptTracker` alive across object replacements. A missing receipt triggers
a read-only query on the following cycle. The endpoint keeps nine ticks of
receipts and matches the entire command. Missing queries or replies leave
the outcome unknown. Never resubmit an action based on silence.

Use `--scenario lost_receipt` to drop one applied receipt and check that
the relay sees a matching query and reply without duplicate application.
The relay expands each proposal into slots before applying network delays.
It checks command identity and setpoint against that proposal, then verifies
the controller's applications and the MuJoCo trace when enabled.
Join driver, controller and physics traces by `action_id`. Receipt forwarding
does not certify delivery to the arbiter. Cancellation acknowledgements
remain separate from execution receipts.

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
(cd kernel/libos/apps/action-arbiter/host && cargo run --locked -- controller l0+)
```

Use `controller l1` to select the execution-side authority fence.
L1 is the default when the group is omitted.

Type `arm 1` on the controller's input once the three processes are ready.
The controller writes JSON Lines to stdout and status to stderr.
Use `invalidate` for observation loss, `revoke` to select backup, and `quit` to flush and close the trace.
After `cancel_confirmed`, explicitly arm again when the test calls for resuming.
After restarting the scripted policy, start it with a new session ID and arm that ID.
Start a fresh arbiter when restarting the controller, because the arbiter binds the execution peer for the lifetime of the instance.

By default, the execution and policy channels reach the arbiter on loopback ports 18090 and 18091.
The policy receives observations on loopback port 18092.
In the guest, QEMU forwards the first two ports to 8000 and 8001.
The host CLI also accepts explicit endpoints, as shown by `--help`.
The UDP transport assumes an isolated local lab network and statically provisioned peers.
For the guest topology, confirm the attached host forwarding preserves the reply endpoint expected by the controller.

The protocol-only prototype supplies the shared arbiter core and trace boundary for later physics and timing work.
Both modes use one trace schema and controller clock.
`action_applied` records sequence, observation tick, command epoch and application tick.
`command_queued` and `command_rejected` record the same command identifiers for arriving commands.
`cancel_requested`, `execution_queue_cleared`, `takeover` and `cancel_confirmed` share the new epoch as `cancel_id`.
Queue flush reports the cleared slot count and includes the affected command if one was present.
The takeover record describes entry into simulated backup, independent of the subsequent peer confirmation.
Epochs, policy sessions and cancellation IDs are decimal strings so a JSON reader preserves all bits.
The event index increases even when the trace channel drops a record.
Treat controller runs with dropped trace records as incomplete when counting applied commands.
The host polling adapter is a functional baseline.
A tuned real-time comparison needs a separate CPU and I/O budget configuration.

## Prepare the conventional Linux guest (G1)

Use a trusted, checksum-verified Debian amd64 generic cloud qcow2 image that supports
OVMF and cloud-init NoCloud. The G1 launcher creates a copy-on-write overlay and
a NoCloud seed in a new directory. It provisions the unmodified host arbiter
binary as a systemd service and exposes only the two loopback UDP forwards.
The host needs QEMU, OVMF, qemu-img, readelf and cloud-localds.
The commands below assume the matching Rust toolchain and Linux musl target.

```sh
app="$PWD/kernel/libos/apps/action-arbiter"
rustup target add x86_64-unknown-linux-musl
cargo build --locked --release --manifest-path "$app/host/Cargo.toml" \
  --target x86_64-unknown-linux-musl --target-dir "$PWD/target/arbiter-host"
binary="$PWD/target/arbiter-host/x86_64-unknown-linux-musl/release/aster-action-arbiter-host"
python3 "$app/harness/g1.py" prepare --image /path/to/debian-genericcloud-amd64.qcow2 \
  --arbiter "$binary" --work-dir "$PWD/target/g1"
python3 "$app/harness/g1.py" run --work-dir "$PWD/target/g1" --ovmf /path/to/OVMF.fd
```

Use the same binary for the L0+/L1 host runs. KVM is the G1 default.
`--accel tcg` is available for functional checks. G1 and the current U1
configuration use q35, one vCPU, 512 MiB and the same VirtIO/UDP port layout.
Use one QEMU version and matching host resource controls for timing comparisons.
Keep G1's first cloud-init boot and subsequent boots distinct in results.
First boot includes provisioning work.
After preparation, keep the base image at its recorded path for the overlay.

## Automated fault replay

The harness launches the controller, scripted policy and optionally the
arbiter. A loopback UDP proxy handles the prescribed fault. It writes a
fresh trial directory containing `config.json`, `driver.jsonl`,
`controller.jsonl`, child process output and `summary.json`.
Use distinct output directories and free UDP ports for concurrent trials.
Stop the standalone G1 launcher before starting a host trial on the default ports.

```sh
python3 "$app/harness/replay.py" --binary "$binary" --out /tmp/arbiter-l0plus-check \
  --group l0+ --scenario lost_cancel_ack --duration-ms 2000 \
  --fault-after-ms 500 --fault-ms 150
```

Scenarios include normal execution, withholding observations from the scripted
policy to stall inference progress, delaying candidates while allowing progress,
policy restart, observation invalidation, a lost cancellation acknowledgement,
late delivery of a captured command, arbiter restart, and bounded CPU pressure.
Use `--help` for names and duration controls. The fault trigger is relative to
the first observed action. Driver marker send and receive events give a bracket
for aligning the controller's elapsed clock with the driver clock. Inspect the
captured command's scheduled tick in the late-action case to tell epoch rejection
from natural expiry; the driver cannot guarantee that a wall-clock rearm fits in
the original command's tick.
The default added inference delay is zero for bring-up. Set `--inference-ms`
explicitly for measured runs. The startup check reports a failure if the
command watchdog trips before any action can apply.

With an already booted guest, use `--deployment external --group l1`.
For a managed G1 or U1, use `--deployment g1` or `--deployment u1`
and pass the guest launcher and arguments as a JSON array via `--guest-command`.
`--guest-cwd` sets the launcher directory, useful for U1's `cargo osdk run`.
For U1, pass `--qemu-args=-accel kvm` from the application directory.
Restarting an arbiter requires a driver-managed process.
For CPU pressure, use `--pressure-cpu` to select an allowed Linux CPU and
configure the arbiter's affinity explicitly so the intended resource is shared.

## MuJoCo pick-and-place plant

Install the pinned dependency in the environment that launches the replay driver:

```sh
python3 -m venv /tmp/arbiter-venv
/tmp/arbiter-venv/bin/pip install -r "$app/harness/requirements.txt"
/tmp/arbiter-venv/bin/python "$app/harness/replay.py" --binary "$binary" \
  --out /tmp/arbiter-mujoco-check --group l1 --plant mujoco \
  --scenario normal --duration-ms 4000
```

The headless fixture is a simulated SCARA arm with a parallel gripper.
The existing scalar wire field encodes the phase of a scripted transfer.
Joint actuators track the arm trajectory, fingers grasp through contact, and
the free block is transported between two table locations. There is no weld
or scripted pose update during ordinary grasp and transport. The observation
invalidation scenario can explicitly perturb the block and trigger cancellation.
This plant uses a scripted task policy. Real VLA integration and camera-based
policy adaptation require a model and an action adapter.

Each execution tick drives ten 2 ms physics steps. A missed wall-clock tick is
reported and does not cause catch-up application of a stale command. The
controller records `action_applied` after a successful plant step. The
`takeover` event records the controller transition, and `physics.jsonl`
records the first backup-mode step, measured state, settling, placements and
out-of-zone drops. Join backup events by control tick and keep simulation time separate
from wall-clock time. This adapter uses synchronous local IPC, included in the
control path for all groups using the plant. To attribute scheduling overhead
without that adapter, run the scalar fixture as a separate set of trials.

The functional unit checks can be run with
`python3 -m unittest discover -s "$app/harness" -p 'test_*.py' -v`.
