//! Two ways of doing a thing, taken in turns within one run
//! (`LARP_AB=<name>[,<seconds>]`, in `compare` and `diagnostics` builds): what
//! one run has against another (traffic, weather, clocks, what Windows has in
//! memory) is more than most changes are worth.
//!
//! The turns last three seconds (or as many as said) in the order 0 1 1 0 1 0
//! 0 1 ..., so that neither way has the better half of a scene that changes
//! steadily. The first frames of a turn belong to neither. A line every ten
//! turns gives the frames' times of each way since the first.

#[cfg(any(feature = "diagnostics", feature = "compare"))]
pub(crate) use turns::{frame, way};

/// Which way `name` is done: as usual, in a build that compares nothing.
#[cfg(not(any(feature = "diagnostics", feature = "compare")))]
#[inline(always)]
pub(crate) fn way(_: &str, usual: bool) -> bool {
    usual
}

#[cfg(any(feature = "diagnostics", feature = "compare"))]
mod turns {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    /// Frames at the start of a turn that count for neither way.
    const BETWEEN: u32 = 12;
    /// A frame this long is a stutter, and says nothing of either way.
    const LONGEST: Duration = Duration::from_millis(100);

    static SECOND: AtomicBool = AtomicBool::new(false);

    fn asked() -> Option<&'static (String, Duration)> {
        static ASKED: OnceLock<Option<(String, Duration)>> = OnceLock::new();
        ASKED
            .get_or_init(|| {
                let value = std::env::var("LARP_AB").ok()?;
                let (name, seconds) = value.split_once(',').unwrap_or((&value, "3"));
                Some((
                    name.trim().to_owned(),
                    Duration::from_secs_f64(seconds.trim().parse().ok()?),
                ))
            })
            .as_ref()
    }

    /// Which way `name` is done: `usual`, unless the run compares its two ways;
    /// then the second is done in every other turn.
    #[inline]
    pub(crate) fn way(name: &str, usual: bool) -> bool {
        match asked() {
            Some((compared, _)) if compared == name => SECOND.load(Relaxed),
            _ => usual,
        }
    }

    /// Whether turn `n` is the second way's: the parity of its one bits.
    fn second(n: u64) -> bool {
        n.count_ones() % 2 == 1
    }

    struct Times {
        started: Instant,
        last: Instant,
        turn: u64,
        frames: u32,
        ms: [Vec<f32>; 2],
    }

    /// A frame was presented; `busy`: in the world, not in a menu.
    pub(crate) fn frame(busy: bool) {
        let Some((name, long)) = asked() else { return };
        static TIMES: Mutex<Option<Times>> = Mutex::new(None);
        let now = Instant::now();
        let mut times = TIMES.lock().unwrap_or_else(|e| e.into_inner());
        if !busy {
            *times = None;
            SECOND.store(false, Relaxed);
            return;
        }
        let t = times.get_or_insert_with(|| Times {
            started: now,
            last: now,
            turn: 0,
            frames: 0,
            ms: Default::default(),
        });
        let took = now - std::mem::replace(&mut t.last, now);
        let turn = ((now - t.started).as_secs_f64() / long.as_secs_f64()) as u64;
        if turn != t.turn {
            (t.turn, t.frames) = (turn, 0);
            SECOND.store(second(turn), Relaxed);
            if turn % 10 == 0 {
                say(name, turn, &t.ms);
            }
            return;
        }
        t.frames += 1;
        if t.frames > BETWEEN && took < LONGEST {
            t.ms[usize::from(second(turn))].push(took.as_secs_f32() * 1000.0);
        }
    }

    fn say(name: &str, turns: u64, ms: &[Vec<f32>; 2]) {
        let of = |v: &Vec<f32>| {
            let mut v = v.clone();
            v.sort_unstable_by(f32::total_cmp);
            let at = |share: f64| {
                v.get(((v.len().max(1) - 1) as f64 * share) as usize)
                    .copied()
                    .unwrap_or(0.0)
            };
            let mean = v.iter().map(|&ms| f64::from(ms)).sum::<f64>() / v.len().max(1) as f64;
            format!(
                "{} frames, mean {mean:.3} ms, median {:.2}, 95th percentile {:.2}",
                v.len(),
                at(0.5),
                at(0.95)
            )
        };
        tracing::info!(turns, first = of(&ms[0]), second = of(&ms[1]), "ab {name}");
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_turns_are_shared_evenly_from_the_start() {
            let turns: Vec<bool> = (0..8).map(second).collect();
            assert_eq!(turns, [false, true, true, false, true, false, false, true]);
            for end in [4, 8, 16, 64] {
                assert_eq!((0..end).filter(|&n| second(n)).count() as u64, end / 2);
            }
        }
    }
}
