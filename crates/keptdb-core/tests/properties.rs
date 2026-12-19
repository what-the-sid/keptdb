//! Property tests: random sequences of writes, checked against invariants.
//! A small fixed-seed generator is used so failures are reproducible and no
//! extra dependency is needed.

use keptdb_core::{Cardinality, NewFact, Resolution, Store, Trust};

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

const SUBJECTS: [&str; 3] = ["Asha", "Ravi", "Project Orion"];
const ONE: [&str; 2] = ["lives_in", "status"];
const VALUES: [&str; 5] = ["a", "b", "c", "d", "e"];
const TRUSTS: [Trust; 4] = [Trust::User, Trust::Document, Trust::Tool, Trust::Web];

fn store() -> Store {
    let s = Store::open_in_memory().unwrap();
    for a in ONE {
        s.define_attribute(a, Cardinality::One, "").unwrap();
    }
    s.define_attribute("tag", Cardinality::Many, "").unwrap();
    s
}

/// `corrections` adds undo, aliases and conflict resolution to the mix.
fn random_writes(s: &mut Store, rng: &mut Rng, n: usize, mixed_trust: bool, corrections: bool) {
    for _ in 0..n {
        if corrections {
            match rng.next(12) {
                0 => {
                    let last = s.last_seq().unwrap().max(1) as u64;
                    let _ = s.undo(rng.next(last) as i64 + 1); // may name a write that cannot be undone
                    continue;
                }
                1 => {
                    let _ = s.alias(["Ash", "A. Menon", "Orion"][rng.next(3) as usize], SUBJECTS[rng.next(3) as usize]);
                    continue;
                }
                2 => {
                    if let Some(c) = s.conflicts().unwrap().first() {
                        let how = if rng.next(2) == 0 { Resolution::AcceptHeld } else { Resolution::KeepCurrent };
                        s.resolve_conflict(c.held, how).unwrap();
                    }
                    continue;
                }
                _ => {}
            }
        }
        let names = ["Asha", "Ravi", "Project Orion", "Ash", "A. Menon", "Orion"];
        let subject = names[rng.next(if corrections { 6 } else { 3 }) as usize];
        let value = VALUES[rng.next(5) as usize];
        let at = rng.next(40) as i64;
        match rng.next(10) {
            0 => {
                s.retract(subject, "tag", value, at).unwrap();
            }
            1..=3 => {
                s.put(subject, "tag", value, at).unwrap();
            }
            _ => {
                let trust = if mixed_trust { TRUSTS[rng.next(4) as usize] } else { Trust::User };
                let attribute = ONE[rng.next(2) as usize];
                s.put_with(NewFact { subject, attribute, value, valid_from: at, trust, source: "" }).unwrap();
            }
        }
    }
}

/// A single-value key never has two believed values at the same time, and
/// never more than one current value.
#[test]
fn single_value_timelines_never_overlap() {
    for seed in 0..200 {
        let mut s = store();
        random_writes(&mut s, &mut Rng(seed), 60, true, seed % 2 == 0);
        for (subject, attribute) in s.keys().unwrap() {
            if attribute == "tag" {
                continue;
            }
            let live: Vec<_> = s.history(&subject, &attribute).unwrap().into_iter().filter(|f| !f.held).collect();
            assert!(live.iter().filter(|f| f.valid_to.is_none()).count() <= 1, "seed {seed}: two current values");
            for w in live.windows(2) {
                let end = w[0].valid_to.unwrap_or(i64::MAX);
                assert!(end <= w[1].valid_from, "seed {seed}: {:?} overlaps {:?}", w[0], w[1]);
            }
            for t in 0..40 {
                assert!(s.fact_at(&subject, &attribute, t).unwrap().facts.len() <= 1, "seed {seed}: two values at {t}");
            }
        }
    }
}

/// Replaying the operation log reproduces the fact tables exactly.
#[test]
fn rebuild_from_log_reproduces_state() {
    for seed in 0..100 {
        let mut s = store();
        random_writes(&mut s, &mut Rng(seed), 80, true, true);
        let (facts, conflicts, keys) = (s.all_facts().unwrap(), s.conflicts().unwrap(), s.keys().unwrap());
        s.rebuild().unwrap();
        assert_eq!(facts, s.all_facts().unwrap(), "seed {seed}");
        assert_eq!(conflicts, s.conflicts().unwrap(), "seed {seed}");
        assert_eq!(keys, s.keys().unwrap(), "seed {seed}");
    }
}

/// With equal trust and distinct valid times, the order in which statements
/// arrive does not change the timeline: valid time decides, not arrival order.
#[test]
fn arrival_order_does_not_change_the_timeline() {
    for seed in 0..200 {
        let mut rng = Rng(seed);
        let mut times: Vec<i64> = (0..30).collect();
        for i in (1..times.len()).rev() {
            times.swap(i, rng.next(i as u64 + 1) as usize);
        }
        let statements: Vec<(i64, &str)> = times[..8].iter().map(|&t| (t, VALUES[rng.next(5) as usize])).collect();

        let timeline = |order: &[(i64, &str)]| {
            let mut s = store();
            for (t, v) in order {
                s.put("Asha", "lives_in", v, *t).unwrap();
            }
            (0..30).map(|t| s.fact_at("Asha", "lives_in", t).unwrap().values().join("")).collect::<Vec<_>>()
        };

        let mut in_time_order = statements.clone();
        in_time_order.sort();
        let mut reversed = in_time_order.clone();
        reversed.reverse();
        let expected = timeline(&in_time_order);
        assert_eq!(expected, timeline(&statements), "seed {seed}: shuffled order");
        assert_eq!(expected, timeline(&reversed), "seed {seed}: newest first");
    }
}

/// A source can never end a fact from a more trusted source.
#[test]
fn lower_trust_never_ends_higher_trust() {
    for seed in 0..200 {
        let mut s = store();
        random_writes(&mut s, &mut Rng(seed), 60, true, seed % 2 == 0);
        for f in s.all_facts().unwrap() {
            if let Some(by) = f.ended_by {
                let ender = s.get(by).unwrap();
                assert!(ender.trust.rank() >= f.trust.rank(), "seed {seed}: {:?} ended {:?}", ender, f);
            }
        }
    }
}

fn summary(a: &keptdb_core::Answer) -> (keptdb_core::Status, Vec<String>) {
    let mut values: Vec<String> = a.values().iter().map(|v| v.to_string()).collect();
    values.sort();
    (a.status, values)
}

/// What the store believed after write n does not change when more is written.
#[test]
fn past_beliefs_are_stable() {
    for seed in 0..100 {
        let mut rng = Rng(seed);
        let mut s = store();
        random_writes(&mut s, &mut rng, 30, true, false);
        let at = s.last_seq().unwrap();
        let before: Vec<_> = SUBJECTS
            .iter()
            .flat_map(|sub| ONE.iter().chain(["tag"].iter()).map(move |a| (*sub, *a)))
            .map(|(sub, a)| (summary(&s.fact(sub, a).unwrap()), sub, a))
            .collect();
        random_writes(&mut s, &mut rng, 30, true, false);
        for (answer, sub, a) in before {
            assert_eq!(answer, summary(&s.believed_at(at, sub, a).unwrap()), "seed {seed}: {sub}/{a}");
        }
    }
}
