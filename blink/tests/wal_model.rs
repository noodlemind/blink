#![allow(clippy::unwrap_used)]

use std::collections::{HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ParamId {
    A,
    B,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct OpParams {
    id: ParamId,
    update_old: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum WalSlot {
    Empty,
    Prepared(OpParams),
    NewWritten { params: OpParams, new_rev: u8 },
    Committed { params: OpParams, new_rev: u8 },
    Aborted(OpParams),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum OldStatus {
    Normal,
    SupersededByExpected,
    SupersededByOther,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum OldDoc {
    Missing,
    Present {
        rev: u8,
        status: OldStatus,
        sealed: bool,
    },
}

impl OldDoc {
    fn is_sealed(self) -> bool {
        matches!(self, Self::Present { sealed: true, .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum NewDoc {
    Missing,
    Expected(u8),
    Tampered(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ModelState {
    wal: WalSlot,
    old: OldDoc,
    new: NewDoc,
    trail_count: u8,
    expect_old_rev: u8,
    committed_while_new_valid: bool,
    old_external_edit_after_commit: bool,
}

impl ModelState {
    fn initial() -> Self {
        Self {
            wal: WalSlot::Empty,
            old: OldDoc::Present {
                rev: 1,
                status: OldStatus::Normal,
                sealed: false,
            },
            new: NewDoc::Missing,
            trail_count: 0,
            expect_old_rev: 1,
            committed_while_new_valid: false,
            old_external_edit_after_commit: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CrashAt {
    AfterPrepared,
    AfterNewWriteBeforeWal,
    AfterWalNewWritten,
    AfterOldAmend,
    AfterTrailBeforeCommit,
    Complete,
}

fn check_invariants(s: &ModelState) {
    // Invariant 1: If committed and old_doc was not externally modified after commit, trail >= 1 and old matches update_old.
    if let WalSlot::Committed { params, .. } = s.wal {
        assert!(
            s.trail_count >= 1,
            "committed WAL without trail event: {s:?}"
        );
        assert!(
            s.committed_while_new_valid,
            "committed without verified new target: {s:?}"
        );
        if params.update_old && !s.old_external_edit_after_commit {
            assert!(
                matches!(
                    s.old,
                    OldDoc::Present {
                        status: OldStatus::SupersededByExpected,
                        ..
                    }
                ),
                "committed update_old without updated old_doc: {s:?}"
            );
        }
    }
}

fn step_start_or_retry(state: ModelState, params: OpParams, crash: CrashAt) -> (ModelState, bool) {
    // Bound trail count & rev to keep finite reachable state space.
    let expected_new_rev = match params.id {
        ParamId::A => 10,
        ParamId::B => 20,
    };

    let OldDoc::Present {
        rev: old_rev,
        sealed: old_sealed,
        ..
    } = state.old
    else {
        return match state.wal {
            WalSlot::Prepared(orig) | WalSlot::NewWritten { params: orig, .. } => {
                if orig != params {
                    // Invariant 5: metadata-match guard prevents aborting a live op on mismatched params.
                    (state, false)
                } else {
                    let mut next = state;
                    next.wal = WalSlot::Aborted(orig);
                    (next, true)
                }
            }
            WalSlot::Empty | WalSlot::Committed { .. } | WalSlot::Aborted(_) => (state, false),
        };
    };

    match state.wal {
        WalSlot::Empty => {
            if old_rev != state.expect_old_rev {
                return (state, false);
            }
            if params.update_old && old_sealed {
                // Invariant 2: Sealed old doc prevents update_old start.
                return (state, false);
            }
            let mut next = state;
            next.wal = WalSlot::Prepared(params);
            if crash == CrashAt::AfterPrepared {
                return (next, true);
            }
            // put_file(create_only = true)
            if next.new != NewDoc::Missing {
                next.wal = WalSlot::Aborted(params);
                return (next, true);
            }
            next.new = NewDoc::Expected(expected_new_rev);
            if crash == CrashAt::AfterNewWriteBeforeWal {
                return (next, true);
            }
            next.wal = WalSlot::NewWritten {
                params,
                new_rev: expected_new_rev,
            };
            if crash == CrashAt::AfterWalNewWritten {
                return (next, true);
            }
            if params.update_old {
                if let OldDoc::Present { status, rev, .. } = &mut next.old {
                    *status = OldStatus::SupersededByExpected;
                    *rev = rev.saturating_add(1).min(5);
                }
            }
            if crash == CrashAt::AfterOldAmend {
                return (next, true);
            }
            next.trail_count = next.trail_count.saturating_add(1).min(2);
            if crash == CrashAt::AfterTrailBeforeCommit {
                return (next, true);
            }
            next.wal = WalSlot::Committed {
                params,
                new_rev: expected_new_rev,
            };
            next.committed_while_new_valid = true;
            (next, true)
        }
        WalSlot::Prepared(orig) => {
            if orig != params {
                // Invariant 5: op_id param mismatch must fail without mutating state.
                return (state, false);
            }
            match state.new {
                NewDoc::Missing => {
                    // Fresh attempt after crash before new_rel creation
                    if old_rev != state.expect_old_rev || (params.update_old && old_sealed) {
                        let mut next = state;
                        next.wal = WalSlot::Aborted(orig);
                        return (next, true);
                    }
                    let mut next = state;
                    next.new = NewDoc::Expected(expected_new_rev);
                    if crash == CrashAt::AfterNewWriteBeforeWal {
                        return (next, true);
                    }
                    next.wal = WalSlot::NewWritten {
                        params,
                        new_rev: expected_new_rev,
                    };
                    if crash == CrashAt::AfterWalNewWritten {
                        return (next, true);
                    }
                    if params.update_old {
                        if let OldDoc::Present { status, rev, .. } = &mut next.old {
                            *status = OldStatus::SupersededByExpected;
                            *rev = rev.saturating_add(1).min(5);
                        }
                    }
                    if crash == CrashAt::AfterOldAmend {
                        return (next, true);
                    }
                    next.trail_count = next.trail_count.saturating_add(1).min(2);
                    if crash == CrashAt::AfterTrailBeforeCommit {
                        return (next, true);
                    }
                    next.wal = WalSlot::Committed {
                        params,
                        new_rev: expected_new_rev,
                    };
                    next.committed_while_new_valid = true;
                    (next, true)
                }
                NewDoc::Expected(r) if r == expected_new_rev => {
                    let mut upgraded = state;
                    upgraded.wal = WalSlot::NewWritten {
                        params: orig,
                        new_rev: r,
                    };
                    recover_new_written(upgraded, orig, r, crash)
                }
                _ => {
                    // Existing new_rel has unexpected content -> abort cleanly without commit.
                    let mut next = state;
                    next.wal = WalSlot::Aborted(orig);
                    (next, true)
                }
            }
        }
        WalSlot::NewWritten {
            params: orig,
            new_rev,
        } => {
            if orig != params {
                // Invariant 5: op_id param mismatch rejects cleanly.
                return (state, false);
            }
            recover_new_written(state, orig, new_rev, crash)
        }
        WalSlot::Committed { params: orig, .. } => {
            if orig != params {
                return (state, false);
            }
            // Invariant 4: Committed retry is a pure no-op.
            (state, false)
        }
        WalSlot::Aborted(_) => {
            // Terminal abort stays terminal.
            (state, false)
        }
    }
}

fn recover_new_written(
    state: ModelState,
    params: OpParams,
    recorded_new_rev: u8,
    crash: CrashAt,
) -> (ModelState, bool) {
    let mut next = state;
    // Check new_doc integrity on disk (Invariant 3).
    match next.new {
        NewDoc::Expected(r) if r == recorded_new_rev => {}
        _ => {
            next.wal = WalSlot::Aborted(params);
            return (next, true);
        }
    }

    if params.update_old {
        let OldDoc::Present {
            rev,
            status,
            sealed,
        } = &mut next.old
        else {
            next.wal = WalSlot::Aborted(params);
            return (next, true);
        };
        if *sealed {
            // Invariant 2: Sealed prevents recovery amend -> abort cleanly.
            next.wal = WalSlot::Aborted(params);
            return (next, true);
        }
        if *rev == next.expect_old_rev {
            *status = OldStatus::SupersededByExpected;
            *rev = rev.saturating_add(1).min(5);
            if crash == CrashAt::AfterOldAmend {
                return (next, true);
            }
        } else if *status != OldStatus::SupersededByExpected {
            next.wal = WalSlot::Aborted(params);
            return (next, true);
        }
    }

    next.trail_count = next.trail_count.saturating_add(1).min(2);
    if crash == CrashAt::AfterTrailBeforeCommit {
        return (next, true);
    }
    next.wal = WalSlot::Committed {
        params,
        new_rev: recorded_new_rev,
    };
    next.committed_while_new_valid = true;
    (next, true)
}

#[test]
fn exhaustive_wal_model_check_proves_all_five_invariants() {
    let initial = ModelState::initial();
    let mut visited: HashSet<ModelState> = HashSet::new();
    let mut queue: VecDeque<ModelState> = VecDeque::new();
    visited.insert(initial);
    queue.push_back(initial);

    let param_choices = [
        OpParams {
            id: ParamId::A,
            update_old: true,
        },
        OpParams {
            id: ParamId::A,
            update_old: false,
        },
        OpParams {
            id: ParamId::B,
            update_old: true,
        },
    ];
    let crashes = [
        CrashAt::AfterPrepared,
        CrashAt::AfterNewWriteBeforeWal,
        CrashAt::AfterWalNewWritten,
        CrashAt::AfterOldAmend,
        CrashAt::AfterTrailBeforeCommit,
        CrashAt::Complete,
    ];

    let mut transitions = 0usize;

    while let Some(cur) = queue.pop_front() {
        check_invariants(&cur);

        // 1. Explore protocol start / retry / crash transitions
        for &params in &param_choices {
            for &crash in &crashes {
                let (next, accepted) = step_start_or_retry(cur, params, crash);
                transitions += 1;

                // Explicit transition invariant checks:
                // Invariant 2: Sealed old_doc with update_old never commits.
                if cur.old.is_sealed()
                    && params.update_old
                    && !matches!(cur.wal, WalSlot::Committed { .. })
                {
                    assert!(
                        !matches!(next.wal, WalSlot::Committed { .. }),
                        "sealed doc allowed commit transition: cur={cur:?}, next={next:?}"
                    );
                }
                // Clean abort on new != Missing when starting past WalPhase::Prepared
                if matches!(cur.wal, WalSlot::Empty)
                    && cur.new != NewDoc::Missing
                    && crash != CrashAt::AfterPrepared
                    && matches!(
                        cur.old,
                        OldDoc::Present { rev, sealed, .. }
                        if rev == cur.expect_old_rev && !(params.update_old && sealed)
                    )
                {
                    assert_eq!(next.wal, WalSlot::Aborted(params));
                }
                // Invariant 3: NewWritten recovery on Missing/Tampered new MUST abort and never commit or mutate old.
                if let WalSlot::NewWritten { params: orig, .. } = cur.wal {
                    if orig == params && !matches!(cur.new, NewDoc::Expected(_)) {
                        assert_eq!(next.wal, WalSlot::Aborted(orig));
                        assert_eq!(next.old, cur.old);
                        assert_eq!(next.trail_count, cur.trail_count);
                    }
                }
                // Invariant 4: Committed retry is strictly idempotent.
                if let WalSlot::Committed { .. } = cur.wal {
                    assert_eq!(next, cur);
                    assert!(!accepted);
                }
                // Invariant 5: Param mismatch never mutates WAL or documents.
                let mismatch = match cur.wal {
                    WalSlot::Prepared(p)
                    | WalSlot::NewWritten { params: p, .. }
                    | WalSlot::Committed { params: p, .. }
                    | WalSlot::Aborted(p) => p != params,
                    WalSlot::Empty => false,
                };
                if mismatch {
                    assert_eq!(next, cur);
                    assert!(!accepted);
                }

                if visited.insert(next) {
                    queue.push_back(next);
                }
            }
        }

        // 2. Explore external disk mutations & pre-supersede amends at any state
        let mut ext_candidates = Vec::new();
        if !matches!(cur.new, NewDoc::Expected(10)) {
            let mut s = cur;
            s.new = NewDoc::Expected(10);
            ext_candidates.push(s);
        }
        if !matches!(cur.new, NewDoc::Expected(20)) {
            let mut s = cur;
            s.new = NewDoc::Expected(20);
            ext_candidates.push(s);
        }
        if !matches!(cur.new, NewDoc::Tampered(_)) {
            let mut s = cur;
            s.new = NewDoc::Tampered(99);
            ext_candidates.push(s);
        }
        if cur.new != NewDoc::Missing {
            let mut s = cur;
            s.new = NewDoc::Missing;
            ext_candidates.push(s);
        }
        if !matches!(cur.old, OldDoc::Missing) {
            let mut s = cur;
            s.old = OldDoc::Missing;
            if matches!(cur.wal, WalSlot::Committed { .. }) {
                s.old_external_edit_after_commit = true;
            }
            ext_candidates.push(s);
        }
        if let OldDoc::Present {
            rev,
            status: _,
            sealed,
        } = cur.old
        {
            if !sealed {
                let mut s = cur;
                if let OldDoc::Present { sealed, .. } = &mut s.old {
                    *sealed = true;
                }
                ext_candidates.push(s);
            }
            if rev < 4 {
                let mut s = cur;
                if let OldDoc::Present { rev, status, .. } = &mut s.old {
                    *rev += 1;
                    *status = OldStatus::SupersededByOther;
                }
                if matches!(cur.wal, WalSlot::Committed { .. }) {
                    s.old_external_edit_after_commit = true;
                }
                ext_candidates.push(s);

                if matches!(cur.wal, WalSlot::Empty) {
                    let mut amended = cur;
                    if let OldDoc::Present { rev, .. } = &mut amended.old {
                        *rev += 1;
                        amended.expect_old_rev = *rev;
                    }
                    ext_candidates.push(amended);
                }
            }
        }

        for ext in ext_candidates {
            transitions += 1;
            check_invariants(&ext);
            if visited.insert(ext) {
                queue.push_back(ext);
            }
        }
    }

    assert!(
        visited.len() > 500,
        "state space unexpectedly small: {} states ({transitions} transitions)",
        visited.len()
    );
}
