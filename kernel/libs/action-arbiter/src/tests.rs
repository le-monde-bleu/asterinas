// SPDX-License-Identifier: MPL-2.0

use crate::{
    Arbiter, Authority, Candidate, Cycle, Execution, Mode, Output, Progress, ProgressWatchdog,
    Rejection, Validation, wire,
};

fn fixture() -> (Execution, Arbiter) {
    let mut execution = Execution::new(
        Authority {
            epoch: 20,
            policy_session: 1,
        },
        Validation::AuthorityFence,
    );
    execution.arm(1).unwrap();
    let mut arbiter = Arbiter::default();
    arbiter.observe(execution.cycle());
    (execution, arbiter)
}

fn candidate(cycle: Cycle, sequence: u64) -> Candidate {
    Candidate::new(
        cycle.authority,
        cycle.tick,
        sequence,
        cycle.tick + 1,
        &[5, 10],
    )
    .unwrap()
}

#[test]
fn restores_the_latest_accepted_segment_at_every_cadence_cut() {
    for cut in 6..=12 {
        let (execution, mut a) = fixture();
        let start = execution.cycle();
        let segment =
            |tick, seq| Candidate::new(start.authority, tick, seq, tick + 1, &[7; 8]).unwrap();
        a.propose(segment(0, 1)).unwrap();
        for tick in 1..=cut {
            assert!(a.observe(Cycle { tick, ..start }));
            if tick == 10 {
                a.propose(segment(10, 3)).unwrap();
            }
            if tick < cut {
                let _ = a.take_command();
            }
        }
        let current = Cycle { tick: cut, ..start };
        let mut restored = Arbiter::restore(a.checkpoint().unwrap(), current).unwrap();
        let delayed = segment(5, 2);
        assert_eq!(restored.propose(delayed), a.propose(delayed));
        let command = restored.take_command().unwrap();
        assert_eq!(command.sequence(), if cut < 10 { 2 } else { 3 });
        assert_eq!(Some(command), a.take_command());
        let mut again = Arbiter::restore(restored.checkpoint().unwrap(), current).unwrap();
        assert!(again.take_command().is_none());
    }
}

#[test]
fn recovery_preserves_holes_and_sequence_after_expiration() {
    let (mut e, mut a) = fixture();
    let start = e.cycle();
    a.propose(candidate(start, 9)).unwrap();
    let current = Cycle { tick: 3, ..start };
    let mut b = Arbiter::restore(a.checkpoint().unwrap(), current).unwrap();
    assert!(b.take_command().is_none());
    assert_eq!(
        b.propose(candidate(Cycle { tick: 2, ..start }, 10)),
        Err(Rejection::UnknownObservation)
    );
    assert_eq!(
        b.propose(candidate(current, 8)),
        Err(Rejection::StaleSequence)
    );
    assert!(b.propose(candidate(current, 10)).is_ok());
    assert!(Arbiter::restore(b.checkpoint().unwrap(), start).is_err());
    e.revoke().unwrap();
    assert!(Arbiter::restore(a.checkpoint().unwrap(), e.cycle()).is_err());
    e.arm(1).unwrap();
    assert!(Arbiter::restore(a.checkpoint().unwrap(), e.cycle()).is_err());
    assert!(b.observe(e.cycle()));
    b.propose(candidate(e.cycle(), 1)).unwrap();
}

#[test]
fn applies_at_most_one_command_for_each_tick() {
    let (mut execution, mut arbiter) = fixture();
    let cycle = execution.cycle();
    arbiter.propose(candidate(cycle, 1)).unwrap();
    let command = arbiter.take_command().unwrap();
    assert!(arbiter.take_command().is_none());
    execution.submit(command).unwrap();
    assert_eq!(execution.submit(command), Err(Rejection::AlreadyQueued));
    assert_eq!(execution.advance(1), Ok(Output::Apply(command)));
    assert_eq!(execution.submit(command), Err(Rejection::WrongTick));
}

#[test]
fn fences_queued_and_late_commands_across_rearming() {
    let (mut execution, mut arbiter) = fixture();
    let old_cycle = execution.cycle();
    let old_candidate = candidate(old_cycle, 1);
    arbiter.propose(old_candidate).unwrap();
    let old_command = arbiter.take_command().unwrap();
    execution.submit(old_command).unwrap();
    execution.revoke().unwrap();
    execution.arm(2).unwrap();
    assert!(arbiter.observe(execution.cycle()));
    assert!(!arbiter.observe(old_cycle));
    assert_eq!(
        arbiter.propose(old_candidate),
        Err(Rejection::WrongAuthority)
    );
    assert_eq!(
        execution.submit(old_command),
        Err(Rejection::WrongAuthority)
    );
    assert_eq!(execution.advance(1), Ok(Output::Hold));
}

#[test]
fn independent_watchdog_revokes_after_three_missed_slots() {
    let (mut execution, _) = fixture();
    assert_eq!(execution.advance(3), Ok(Output::Watchdog));
    assert_eq!(execution.cycle().mode, Mode::Backup);
}

#[test]
fn skips_missed_ticks_without_reapplying_pending_commands() {
    let (mut execution, mut arbiter) = fixture();
    arbiter.propose(candidate(execution.cycle(), 1)).unwrap();
    execution.submit(arbiter.take_command().unwrap()).unwrap();
    assert_eq!(execution.advance(2), Ok(Output::Hold));
    assert_eq!(execution.advance(3), Ok(Output::Watchdog));
}

#[test]
fn cancellation_flushes_both_queues_and_confirmation_is_idempotent() {
    let (mut execution, mut arbiter) = fixture();
    let old_cycle = execution.cycle();
    let old_candidate = candidate(old_cycle, 1);
    arbiter.propose(old_candidate).unwrap();
    execution.submit(arbiter.take_command().unwrap()).unwrap();
    execution.revoke().unwrap();
    let cancel = execution.cycle();
    assert!(execution.pending().is_none());
    assert_eq!(arbiter.cancel(cancel), Some(cancel.authority));
    assert_eq!(arbiter.cancel(cancel), Some(cancel.authority));
    assert_eq!(arbiter.propose(old_candidate), Err(Rejection::Inactive));
    assert!(arbiter.take_command().is_none());
    execution.arm(1).unwrap();
    arbiter.observe(execution.cycle());
    assert_eq!(arbiter.cancel(cancel), None);
}

#[test]
fn only_final_authority_fence_rejects_an_in_flight_command_for_a_still_valid_tick() {
    for validation in [Validation::CancelAndFlush, Validation::AuthorityFence] {
        let mut execution = Execution::new(
            Authority {
                epoch: 20,
                policy_session: 1,
            },
            validation,
        );
        let mut arbiter = Arbiter::default();
        execution.arm(1).unwrap();
        let cycle = execution.cycle();
        arbiter.observe(cycle);
        arbiter.propose(candidate(cycle, 1)).unwrap();
        let in_flight = arbiter.take_command().unwrap();
        execution.revoke().unwrap();
        arbiter.cancel(execution.cycle()).unwrap();
        execution.arm(1).unwrap();
        let result = execution.submit(in_flight);
        match validation {
            Validation::CancelAndFlush => assert_eq!(result, Ok(())),
            Validation::AuthorityFence => assert_eq!(result, Err(Rejection::WrongAuthority)),
        }
    }
}

#[test]
fn progress_watchdog_is_not_refreshed_by_duplicate_or_old_session_reports() {
    let (execution, _) = fixture();
    let cycle = execution.cycle();
    let mut watchdog = ProgressWatchdog::new(cycle);
    let progress = Progress {
        authority: cycle.authority,
        observation_tick: 1,
        sequence: 1,
    };
    assert!(watchdog.report(Cycle { tick: 2, ..cycle }, progress));
    assert!(!watchdog.report(Cycle { tick: 5, ..cycle }, progress));
    let old = Progress {
        authority: Authority {
            epoch: cycle.authority.epoch - 1,
            ..cycle.authority
        },
        observation_tick: 6,
        sequence: 2,
    };
    assert!(!watchdog.report(Cycle { tick: 6, ..cycle }, old));
    assert!(!watchdog.expired(11));
    assert!(watchdog.expired(12));
}

#[test]
fn ignores_out_of_order_sequences_and_unknown_observations() {
    let (execution, mut arbiter) = fixture();
    let cycle = execution.cycle();
    let later = Cycle { tick: 2, ..cycle };
    arbiter.observe(later);
    let unknown = candidate(Cycle { tick: 1, ..cycle }, 1);
    assert_eq!(arbiter.propose(unknown), Err(Rejection::UnknownObservation));
    arbiter.propose(candidate(later, 2)).unwrap();
    assert_eq!(
        arbiter.propose(candidate(later, 1)),
        Err(Rejection::StaleSequence)
    );
}

#[test]
fn wire_round_trips_and_rejects_truncated_or_extended_packets() {
    let (execution, mut arbiter) = fixture();
    let cycle = execution.cycle();
    let candidate = Candidate::new(
        cycle.authority,
        cycle.tick,
        1,
        cycle.tick + 1,
        &[5; crate::MAX_ACTIONS],
    )
    .unwrap();
    arbiter.propose(candidate).unwrap();
    let command = arbiter.take_command().unwrap();
    for message in [
        wire::Message::Cycle(cycle),
        wire::Message::Candidate(candidate),
        wire::Message::Command(command),
        wire::Message::Applied(crate::ExecutionReceipt(command)),
        wire::Message::Query(command),
        wire::Message::Progress(Progress {
            authority: cycle.authority,
            observation_tick: cycle.tick,
            sequence: 1,
        }),
        wire::Message::Cancel(Cycle {
            mode: Mode::Backup,
            ..cycle
        }),
        wire::Message::CancelAck(cycle.authority),
    ] {
        let packet = wire::encode(message);
        let bytes = packet.as_bytes();
        assert_eq!(wire::decode(bytes), Some(message));
        for len in 0..bytes.len() {
            assert_eq!(wire::decode(&bytes[..len]), None);
        }
        let mut extended = [0; wire::MAX_PACKET_BYTES + 1];
        extended[..bytes.len()].copy_from_slice(bytes);
        assert_eq!(wire::decode(&extended[..=bytes.len()]), None);
    }
}

#[test]
fn only_the_applied_slot_can_be_confirmed_or_queried() {
    let (mut e, mut a) = fixture();
    a.propose(candidate(e.cycle(), 1)).unwrap();
    let first = a.take_command().unwrap();
    let mut tracker = crate::ReceiptTracker::default();
    tracker.track(first);
    e.submit(first).unwrap();
    assert_eq!(e.commit(first), None);
    assert_eq!(e.advance(1), Ok(Output::Apply(first)));
    assert_eq!(e.receipt_for(first), None);
    let mismatched = crate::Command {
        sequence: 2,
        ..first
    };
    assert_eq!(e.commit(mismatched), None);
    let lost = e.commit(first).unwrap();
    assert_eq!(e.commit(first), None);
    assert_eq!(e.receipt_for(mismatched), None);
    assert!(!tracker.confirm(crate::ExecutionReceipt(mismatched)));
    a.observe(e.cycle());
    let second = a.take_command().unwrap();
    assert_eq!((first.index(), second.index()), (0, 1));
    tracker.track(second);
    e.submit(second).unwrap();
    assert_eq!(e.advance(2), Ok(Output::Apply(second)));
    assert_eq!(tracker.query(e.cycle()), Some(first));
    assert_eq!(e.receipt_for(first), Some(lost));
    assert!(tracker.confirm(lost));
    assert!(!tracker.confirm(lost));
    assert!(tracker.confirm(e.commit(second).unwrap()));
    assert_eq!(e.submit(first), Err(Rejection::WrongTick));
    e.advance(10).unwrap();
    assert_eq!(e.receipt_for(first), None);
}

#[test]
fn malformed_indices_and_unapplied_commands_cannot_produce_receipts() {
    let (mut e, mut a) = fixture();
    a.propose(candidate(e.cycle(), 1)).unwrap();
    let command = a.take_command().unwrap();
    let bad = crate::Command {
        index: 1,
        ..command
    };
    assert_eq!(
        wire::decode(wire::encode(wire::Message::Query(bad)).as_bytes()),
        None
    );
    e.submit(command).unwrap();
    e.advance(1).unwrap();
    e.revoke().unwrap();
    assert!(e.commit(command).is_none());
    assert!(e.receipt_for(command).is_none());
}
