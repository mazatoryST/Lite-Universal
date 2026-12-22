//! What the top banner says of textures being loaded, beside the pipelines
//! being made (`pipeline::make`): two slots, the start's read ahead and the
//! zone the camera heads for, each how much is done of how much. The kept
//! reads fill them (`larp_hle::modules::keptreads`). Under them, for a
//! moment, a notice of what a key did ([`notice`]).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// The notice under the bars, and when it was given.
static NOTICE: Mutex<Option<(&'static str, Instant)>> = Mutex::new(None);
/// How long a notice shows.
const NOTICE_MS: u64 = 2_500;

/// Shows `text` at the top for a moment (what a key did).
pub fn notice(text: &'static str) {
    *NOTICE.lock().unwrap_or_else(|e| e.into_inner()) = Some((text, Instant::now()));
}

/// The notice to show now, if one was given less than [`NOTICE_MS`] ago.
pub(crate) fn notice_now() -> Option<&'static str> {
    let notice = *NOTICE.lock().unwrap_or_else(|e| e.into_inner());
    notice.filter(|(_, at)| notice_shows(at.elapsed().as_millis() as u64)).map(|(text, _)| text)
}

/// Whether a notice given `since_ms` ago still shows.
fn notice_shows(since_ms: u64) -> bool {
    since_ms < NOTICE_MS
}

static STARTUP: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static ZONE: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// The start's read ahead has `done` of `of` bytes (none: `of` 0).
pub fn startup(done: u64, of: u64) {
    STARTUP[0].store(done, Relaxed);
    STARTUP[1].store(of, Relaxed);
}

/// The zone ahead has `done` of `of` bytes read (none: `of` 0).
pub fn zone(done: u64, of: u64) {
    ZONE[0].store(done, Relaxed);
    ZONE[1].store(of, Relaxed);
}

/// What the banner shows of textures now: done and of, in bytes.
pub(crate) fn textures_now() -> Option<(u64, u64)> {
    let load = |slot: &[AtomicU64; 2]| (slot[0].load(Relaxed), slot[1].load(Relaxed));
    pick(load(&STARTUP), load(&ZONE))
}

/// The start's while it goes, else the zone's while it goes.
fn pick(startup: (u64, u64), zone: (u64, u64)) -> Option<(u64, u64)> {
    let going = |(done, of): (u64, u64)| of > 0 && done < of;
    [startup, zone].into_iter().find(|&slot| going(slot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_shows_for_two_and_a_half_seconds() {
        assert!(notice_shows(0));
        assert!(notice_shows(2_499));
        assert!(!notice_shows(2_500));
    }

    #[test]
    fn startup_goes_first_then_the_zone() {
        assert_eq!(pick((1, 4), (1, 2)), Some((1, 4)));
        assert_eq!(pick((4, 4), (1, 2)), Some((1, 2)));
        assert_eq!(pick((0, 0), (2, 2)), None);
        assert_eq!(pick((0, 0), (0, 0)), None);
    }
}
