//! The proven rules again, checked on the compiled program with random event sequences.
//! Lean proves the rules about the source. This would catch a compiler or translation mistake.
//! Each expected answer is worked out from the whole history, not from the core's own state.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use proven_core::{approval, chats, facts, history, memory, modes, project, tools};

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn sequences(mut one: impl FnMut(&mut Rng)) {
    for seed in 1..=20_000u64 {
        let seed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        one(&mut Rng(seed));
    }
}

#[test]
fn approvals() {
    use approval::{step, Action, Event as E};
    let mut allowed = 0;
    sequences(|r| {
        let mut g = approval::new();
        let mut h: Vec<(u64, u64, u64)> = vec![]; // (kind, id, card)
        for _ in 0..30 {
            let (kind, id, card) = (r.below(12), r.below(3), r.below(3));
            let e = match kind {
                0..=3 => E::Request { id, card },
                4..=7 => E::UserAllow { id, card },
                8 => E::UserDeny { id },
                9 => E::Cancel { id },
                10 => E::Crash,
                _ => E::Unknown,
            };
            let last = h.iter().rev().find(|x| x.0 == 10 || (x.0 < 10 && x.1 == id));
            let want = (4..=7).contains(&kind) && last.is_some_and(|x| x.0 <= 3 && x.2 == card);
            let (g2, a) = step(g, e);
            g = g2;
            match a {
                Action::Allow(p) => {
                    assert!(want && p.id() == id && p.card() == card);
                    allowed += 1;
                }
                _ => assert!(!want),
            }
            h.push((kind, id, card));
        }
    });
    assert!(allowed > 10_000, "the test must reach approvals");
}

#[test]
fn threads_and_messages() {
    use project::{step, Action, Event as E};
    sequences(|r| {
        let (limit, cap) = (r.below(4) as u32, r.below(4) as u32);
        let mut p = project::new(limit, cap);
        let (mut trusted, mut stopped, mut running, mut sent) = (false, false, 0, 0);
        for _ in 0..40 {
            let kind = r.below(12);
            let e = match kind {
                0 => E::TrustFolder,
                1 => E::DistrustFolder,
                2..=4 => E::StartThread,
                5 => E::ThreadEnded,
                6..=8 => E::SendMessage,
                9 => E::UserSpoke,
                10 => E::StopAll,
                _ => E::Resume,
            };
            let start = (2..=4).contains(&kind) && trusted && !stopped && running < limit;
            let deliver = (6..=8).contains(&kind) && !stopped && sent < cap;
            let (p2, a) = step(p, e);
            p = p2;
            assert_eq!(matches!(a, Action::Start(_)), start);
            assert_eq!(matches!(a, Action::Deliver(_)), deliver);
            match kind {
                0 => trusted = true,
                1 => trusted = false,
                5 if running > 0 => running -= 1,
                9 => sent = 0,
                10 => stopped = true,
                11 => stopped = false,
                _ => {}
            }
            running += u32::from(start);
            sent += u32::from(deliver);
        }
    });
}

#[test]
fn memory_and_chats() {
    sequences(|r| {
        let (mut g, mut c) = (memory::new(), chats::new());
        let (mut granted, mut held) = (std::collections::HashSet::new(), std::collections::HashMap::new());
        for _ in 0..40 {
            let (kind, a, b) = (r.below(3), r.below(3), r.below(3));
            let (g2, act) = memory::step(
                g,
                match kind {
                    0 => memory::Event::UserGrant { reader: a, owner: b },
                    1 => memory::Event::UserRevoke { reader: a, owner: b },
                    _ => memory::Event::Read { reader: a, owner: b },
                },
            );
            g = g2;
            let want = kind == 2 && (a == b || granted.contains(&(a, b)));
            assert_eq!(matches!(&act, memory::Action::Read(p) if p.owner() == b), want);
            match kind {
                0 => drop(granted.insert((a, b))),
                1 => drop(granted.remove(&(a, b))),
                _ => {}
            }

            let open = r.below(2) == 0;
            let (c2, act) = chats::step(
                c,
                if open {
                    chats::Event::Open { chat: a, holder: b }
                } else {
                    chats::Event::Close { chat: a, holder: b }
                },
            );
            c = c2;
            let want = open && !held.contains_key(&a);
            assert_eq!(matches!(&act, chats::Action::Opened(p) if p.chat() == a && p.holder() == b), want);
            if want {
                held.insert(a, b);
            } else if !open && held.get(&a) == Some(&b) {
                held.remove(&a);
            }
        }
    });
}

#[test]
fn facts_reach_chats() {
    use facts::{step, Action, Event as E};
    #[derive(Clone, Copy, PartialEq)]
    enum Now {
        Waits(u64),
        InUse(u64),
    }
    let (mut given, mut replaced, mut passed) = (0, 0, 0);
    sequences(|r| {
        let mut s = facts::new();
        let mut outside = std::collections::HashSet::new();
        // (chat, main chat)
        let mut team: Vec<(u64, u64)> = vec![];
        // One state for each number is enough, because saving a number again ends its earlier use.
        let mut now = std::collections::HashMap::new();
        for _ in 0..40 {
            let (kind, chat, fact, other, project) =
                (r.below(17), r.below(3), r.below(3), r.below(3), r.below(2));
            let in_use = |f| now.get(&f) == Some(&Now::InUse(project));
            let (e, want) = match kind {
                0 => (E::ReadOutside { chat }, 0),
                1..=3 => (E::ChatSaves { chat, fact, project }, if outside.contains(&chat) { 2 } else { 1 }),
                4 => (E::UserSaves { fact, project }, 1),
                5 | 6 => {
                    let ok = now.get(&fact) == Some(&Now::Waits(project));
                    (E::UserApproves { fact, project }, if ok { 1 } else { 5 })
                }
                7 => (E::Remove { fact }, 0),
                8 | 9 => {
                    let ok = fact != other && in_use(fact) && in_use(other);
                    (E::Replace { old: fact, new: other, project }, if ok { 3 } else { 5 })
                }
                10 => {
                    let ok = chat != other && !team.iter().any(|t| t.0 == chat || t.0 == other);
                    (E::Starts { main: chat, chat: other }, if ok { 6 } else { 5 })
                }
                11..=14 => (E::Message { from: chat, to: other }, if chat == other { 5 } else { 7 }),
                _ => {
                    let read = memory::Event::Read { reader: project, owner: project };
                    let (_, memory::Action::Read(permit)) = memory::step(memory::new(), read) else {
                        panic!("a project reads its own memory")
                    };
                    (E::Give { fact, permit }, if in_use(fact) { 4 } else { 5 })
                }
            };
            let (s2, a) = step(s, e);
            s = s2;
            let got = match a {
                Action::Nothing => 0,
                Action::Shared => 1,
                Action::Waits => 2,
                Action::Replaced => 3,
                Action::Give(p) => {
                    assert_eq!(p.fact(), fact);
                    4
                }
                Action::Refuse => 5,
                Action::Joined => 6,
                Action::Pass(p) => {
                    assert_eq!((p.from(), p.to()), (chat, other));
                    7
                }
            };
            assert_eq!(got, want);
            match (kind, want) {
                (_, 6) => team.push((other, chat)),
                (_, 7) if outside.contains(&chat) => drop(outside.insert(other)),
                (0, _) => drop(outside.insert(chat)),
                (_, 1) => drop(now.insert(fact, Now::InUse(project))),
                (_, 2) => drop(now.insert(fact, Now::Waits(project))),
                (7, _) | (_, 3) => drop(now.remove(&fact)),
                _ => {}
            }
            given += u32::from(want == 4);
            replaced += u32::from(want == 3);
            passed += u32::from(want == 7);
        }
    });
    assert!(given > 10_000 && replaced > 1_000 && passed > 10_000, "the test must reach these decisions");
}

#[test]
fn saving_and_deleting() {
    use history::{step, Action, Event as E};
    let mut permits = [0, 0];
    sequences(|r| {
        let mut g = history::new();
        let (mut running, mut deleted) = (std::collections::HashMap::new(), std::collections::HashSet::new());
        for _ in 0..40 {
            let (kind, chat, thread) = (r.below(10), r.below(3), r.below(3));
            let e = match kind {
                0..=2 => E::Begin { chat, thread },
                3..=5 => E::Save { chat, thread },
                6..=8 => E::End { chat, thread },
                _ => E::UserDelete { chat },
            };
            let free = !running.contains_key(&chat);
            let mine = running.get(&chat) == Some(&thread);
            let (g2, a) = step(g, e);
            g = g2;
            match kind {
                0..=2 => {
                    let ok = free && !deleted.contains(&chat);
                    assert_eq!(matches!(a, Action::Nothing), ok);
                    if ok {
                        running.insert(chat, thread);
                    }
                }
                3..=5 => {
                    let got = matches!(&a, Action::Save(p) if p.chat() == chat && p.thread() == thread);
                    assert_eq!(got, mine);
                    assert!(!got || !deleted.contains(&chat));
                    permits[0] += u32::from(got);
                }
                6..=8 if mine => drop(running.remove(&chat)),
                6..=8 => {}
                _ => {
                    assert_eq!(matches!(&a, Action::Delete(p) if p.chat() == chat), free);
                    if free {
                        deleted.insert(chat);
                        permits[1] += 1;
                    }
                }
            }
            assert!(!matches!(a, Action::Save(_)) || (3..=5).contains(&kind));
            assert!(!matches!(a, Action::Delete(_)) || kind == 9);
        }
    });
    assert!(permits.iter().all(|n| *n > 10_000), "the test must reach both permits");
}

#[test]
fn a_started_chat_does_no_more_than_the_person_chose() {
    use modes::{new, step, Action, Event as E, Mode};
    // From the least to the most.
    let all = [Mode::Plan, Mode::Ask, Mode::Edits];
    for (most, main) in all.into_iter().enumerate() {
        for last in [None, Some(0), Some(1), Some(2)] {
            let (m, _) = step(new(), E::UserChose { mode: main, change: 1 });
            let (_, Action::Share(permit)) = step(m, E::StartsChat) else { panic!("nothing shared") };
            let (_, action) =
                step(new(), E::StartedBy { permit, last: last.map(|n: usize| all[n]), change: 0 });
            let Action::Use(permit) = action else { panic!("no mode") };
            assert_eq!(permit.mode(), all[last.map_or(most, |n| n.min(most))]);
        }
    }
}

#[test]
fn tools_are_guarded() {
    use modes::Mode;
    use tools::{step, Action, Event as E, Kind};
    let (mut went, mut ended) = (0, 0);
    sequences(|r| {
        let mut t = tools::new();
        let mut may = std::collections::HashSet::new();
        for _ in 0..30 {
            let (what, id) = (r.below(8), r.below(3));
            let (kind, mode) = (r.below(3), [Mode::Plan, Mode::Ask, Mode::Edits][r.below(3) as usize]);
            let free = kind == 0 || (kind == 1 && mode == Mode::Edits);
            let ran = r.below(3) > 0;
            let (e, want) = match what {
                0..=3 => {
                    let (m, _) = modes::step(modes::new(), modes::Event::UserChose { mode, change: 1 });
                    let (_, modes::Action::Share(permit)) = modes::step(m, modes::Event::StartsChat) else {
                        panic!("a chat always passes on its mode");
                    };
                    let kind =
                        [Kind::Looks, Kind::Edits, Kind::Other].into_iter().nth(kind as usize).unwrap();
                    (E::Uses { id, kind, permit }, if free { 1 } else { 2 })
                }
                4 => (E::UserAllowed { id }, 0),
                _ => (E::Finished { id, ran }, if ran && !may.contains(&id) { 3 } else { 0 }),
            };
            let (t2, a) = step(t, e);
            t = t2;
            let got = match a {
                Action::Nothing => 0,
                Action::Go(p) => {
                    assert_eq!(p.id(), id);
                    1
                }
                Action::Ask => 2,
                Action::End => 3,
            };
            assert_eq!(got, want);
            if want == 1 || what == 4 {
                may.insert(id);
            } else {
                may.remove(&id);
            }
            went += u32::from(want == 1);
            ended += u32::from(want == 3);
        }
    });
    assert!(went > 10_000 && ended > 10_000, "the test must reach these decisions");
}
