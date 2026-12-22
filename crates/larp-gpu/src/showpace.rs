//! When each picture of frame generation is shown, where the window has a
//! queue of its own ([`crate::apart`]).
//!
//! The card makes a frame's generated pictures and our copy of its own in one
//! go, once to each of the title's frames, and they are to be seen at even
//! steps. So a picture is due one step after the one shown before it, and
//! never before it is made. The step is what the title's last frames took
//! ([`Pace::frame`]), shared between a frame's pictures, and a little short of
//! that, so that what is late catches up. A title whose frames take long and
//! short turns is spread out by the same rule: after its longest frames the
//! pictures wait for nothing, after its short ones they wait for their step.
//!
//! Waiting adds to the time between the title's frame and the screen, so
//! there is an end to it: past half a step, the steps are shortened by half of
//! what is over ([`Pace::begin`]), and where the line grows to whole frames
//! the generated pictures are let go ([`Line::turn`]).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::dlssfg::Shown;

/// The frames of the title's the step is taken from.
const FRAMES: usize = 8;

/// The title's frame time before there are two frames to take it from, and the
/// least and the most one frame counts for.
const UNKNOWN: Duration = Duration::from_micros(33_333);
const LEAST: Duration = Duration::from_millis(4);
const MOST: Duration = Duration::from_millis(100);

/// The frames that wait, the one being shown with them, from which on the
/// generated pictures of the first are let go: the card is a whole frame ahead
/// of what is shown.
const TOO_MANY: usize = 3;

/// The even steps between pictures.
#[derive(Default)]
pub(crate) struct Pace {
    /// From one frame's pictures being made to the next's, the latest last.
    frames: VecDeque<Duration>,
    made: Option<Instant>,
    shown: Option<Instant>,
    /// The step between the pictures of the frame being shown.
    step: Duration,
}

impl Pace {
    /// A frame's pictures were seen made at `at`.
    pub(crate) fn made(&mut self, at: Instant) {
        if let Some(before) = self.made.replace(at) {
            if self.frames.len() == FRAMES {
                self.frames.pop_front();
            }
            self.frames
                .push_back(at.saturating_duration_since(before).clamp(LEAST, MOST));
        }
    }

    /// The title's frame time: its last frames' without the longest and the
    /// shortest, so that one long frame does not stretch the next ones' steps.
    fn frame(&self) -> Duration {
        let mut frames: Vec<Duration> = self.frames.iter().copied().collect();
        frames.sort_unstable();
        let alike = if frames.len() >= 5 {
            &frames[1..frames.len() - 1]
        } else {
            &frames[..]
        };
        if alike.is_empty() {
            UNKNOWN
        } else {
            alike.iter().sum::<Duration>() / alike.len() as u32
        }
    }

    /// The next to show are a frame's `pictures` pictures, made at `made`.
    pub(crate) fn begin(&mut self, made: Instant, pictures: u32) {
        let even = self.frame() / pictures.max(1) * 31 / 32;
        let late = self.shown.map_or(Duration::ZERO, |last| {
            (last + even).saturating_duration_since(made)
        });
        let over = late.saturating_sub(even / 2);
        self.step = even.saturating_sub(over / 2).max(even / 3);
    }

    /// When the next picture of the frame made at `made` is due.
    pub(crate) fn due(&self, made: Instant) -> Instant {
        self.shown.map_or(made, |last| made.max(last + self.step))
    }

    /// A picture was shown at `at`.
    pub(crate) fn shown(&mut self, at: Instant) {
        self.shown = Some(at);
    }

    /// The title's frames went to the window in another way meanwhile: the
    /// time from the last one made to the next is no frame time.
    pub(crate) fn interrupted(&mut self) {
        self.made = None;
    }
}

struct Frame<P> {
    pictures: P,
    /// The fence's value behind the list that makes them, and when it was
    /// seen reached.
    value: u64,
    made: Option<Instant>,
    /// Whether its first picture is next or shown.
    begun: bool,
    left: VecDeque<Shown>,
}

/// What the thread that shows the pictures has to do.
#[derive(Debug, PartialEq)]
pub(crate) enum Turn<P> {
    /// Nothing waits.
    Idle,
    /// Nothing can be shown before the fence reaches this value.
    Made(u64),
    /// The next picture is due then. Meanwhile the fence may reach this value:
    /// when it does is to be seen at once.
    At(Instant, Option<u64>),
    /// This one now; [`Line::shown`] says when it was.
    Show(P, Shown),
}

/// The frames whose pictures wait to be shown, in their order.
pub(crate) struct Line<P> {
    frames: VecDeque<Frame<P>>,
    pace: Pace,
    /// Generated pictures let go.
    let_go: u64,
}

impl<P> Default for Line<P> {
    fn default() -> Self {
        Line {
            frames: VecDeque::new(),
            pace: Pace::default(),
            let_go: 0,
        }
    }
}

impl<P: Clone> Line<P> {
    /// A frame with `generated` generated pictures and its own, made once the
    /// fence reaches `value`.
    pub(crate) fn push(&mut self, pictures: P, value: u64, generated: usize) {
        let left = (0..generated)
            .map(Shown::Generated)
            .chain([Shown::Kept])
            .collect();
        self.frames.push_back(Frame {
            pictures,
            value,
            made: None,
            begun: false,
            left,
        });
    }

    pub(crate) fn len(&self) -> usize {
        self.frames.len()
    }

    /// What is to do at `now`, with the fence at `done`.
    pub(crate) fn turn(&mut self, done: u64, now: Instant) -> Turn<P> {
        for frame in self.frames.iter_mut().filter(|frame| frame.made.is_none()) {
            if frame.value > done {
                break;
            }
            frame.made = Some(now);
            self.pace.made(now);
        }
        let made = self
            .frames
            .iter()
            .take_while(|frame| frame.made.is_some())
            .count();
        let next = self.frames.get(made).map(|frame| frame.value);
        let Some(first) = self.frames.front_mut() else {
            return Turn::Idle;
        };
        let Some(since) = first.made else {
            return Turn::Made(first.value);
        };
        if made >= TOO_MANY {
            let all = first.left.len();
            first.left.retain(|picture| *picture == Shown::Kept);
            self.let_go += (all - first.left.len()) as u64;
        }
        if !first.begun {
            first.begun = true;
            self.pace.begin(since, first.left.len() as u32);
        }
        let due = self.pace.due(since);
        if now < due {
            return Turn::At(due, next);
        }
        let Some(picture) = first.left.pop_front() else {
            return Turn::Idle;
        };
        let pictures = first.pictures.clone();
        if first.left.is_empty() {
            self.frames.pop_front();
        }
        Turn::Show(pictures, picture)
    }

    /// The picture [`Line::turn`] gave last was shown at `at`.
    pub(crate) fn shown(&mut self, at: Instant) {
        self.pace.shown(at);
    }

    /// Takes every frame out: the pictures of each, for its own one to be
    /// shown at once, and the fence's value they are made at.
    pub(crate) fn flush(&mut self) -> Vec<(P, u64)> {
        self.pace.interrupted();
        self.frames
            .drain(..)
            .map(|frame| {
                self.let_go += frame.left.len() as u64 - 1;
                (frame.pictures, frame.value)
            })
            .collect()
    }

    /// The generated pictures let go since the last call.
    pub(crate) fn take_let_go(&mut self) -> u64 {
        std::mem::take(&mut self.let_go)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: f64) -> Duration {
        Duration::from_secs_f64(ms / 1000.0)
    }

    /// Shows the pictures of frames that take `frames` (ms) each, `generated`
    /// to each, and gives back when each was shown (ms) and how long after it
    /// was made each frame's first picture was.
    fn show(frames: &[f64], generated: usize) -> (Vec<f64>, Vec<f64>) {
        let start = Instant::now();
        let ready: Vec<f64> = frames
            .iter()
            .scan(0.0, |at, frame| {
                *at += frame;
                Some(*at)
            })
            .collect();
        let mut line: Line<usize> = Line::default();
        let (mut shown, mut late) = (Vec::new(), Vec::new());
        let mut pushed = 0;
        let mut now = 0.0;
        while shown.len() < frames.len() * (generated + 1) {
            // The title sends a frame while the card makes the one before.
            while pushed < ready.len() && (pushed == 0 || ready[pushed - 1] <= now) {
                line.push(pushed, pushed as u64 + 1, generated);
                pushed += 1;
            }
            let done = ready.iter().filter(|r| **r <= now).count() as u64;
            match line.turn(done, start + ms(now)) {
                Turn::Idle => break,
                Turn::Made(value) => now = ready[value as usize - 1].max(now),
                Turn::At(due, next) => {
                    let due = due.duration_since(start).as_secs_f64() * 1000.0;
                    let next = next.map_or(f64::MAX, |v| ready[v as usize - 1]);
                    now = due.min(next.max(now)).max(now + 1e-6);
                }
                Turn::Show(frame, picture) => {
                    line.shown(start + ms(now));
                    if picture == Shown::Generated(0) {
                        late.push(now - ready[frame]);
                    }
                    shown.push(now);
                }
            }
        }
        (shown, late)
    }

    fn steps(shown: &[f64]) -> Vec<f64> {
        shown.windows(2).map(|w| w[1] - w[0]).collect()
    }

    #[test]
    fn a_steady_title_has_its_own_picture_half_way() {
        let (shown, late) = show(&[27.0; 40], 1);
        assert_eq!(shown.len(), 80);
        for step in &steps(&shown)[8..] {
            assert!((13.0..14.1).contains(step), "{step}");
        }
        assert!(late.iter().skip(4).all(|late| *late < 0.1), "{late:?}");
    }

    #[test]
    fn three_generated_pictures_share_the_frame() {
        let (shown, _) = show(&[40.0; 30], 3);
        for step in &steps(&shown)[16..] {
            assert!((9.6..11.0).contains(step), "{step}");
        }
    }

    #[test]
    fn long_and_short_frames_in_turns_are_spread_out() {
        let frames: Vec<f64> = (0..60)
            .map(|i| if i % 2 == 0 { 20.0 } else { 34.0 })
            .collect();
        let (shown, late) = show(&frames, 1);
        for step in &steps(&shown)[20..] {
            assert!((12.5..15.5).contains(step), "{step}");
        }
        // What the long frames are longer by than the mean, once that is known.
        assert!(late[8..].iter().all(|late| *late < 7.0), "{late:?}");
    }

    #[test]
    fn a_title_that_gets_faster_is_caught_up_with() {
        let mut frames = vec![27.0; 30];
        frames.extend([18.0; 30]);
        let (shown, late) = show(&frames, 1);
        assert!(late.iter().all(|late| *late < 14.0), "{late:?}");
        assert!(late[44..].iter().all(|late| *late < 1.0), "{late:?}");
        for step in &steps(&shown)[90..] {
            assert!((8.5..9.5).contains(step), "{step}");
        }
    }

    #[test]
    fn one_long_frame_stretches_no_later_step() {
        let mut frames = vec![27.0; 20];
        frames.push(200.0);
        frames.extend([27.0; 20]);
        let (shown, _) = show(&frames, 1);
        // The one step before the long frame's pictures, and no other.
        let long: Vec<f64> = steps(&shown)[8..]
            .iter()
            .copied()
            .filter(|s| *s > 14.5)
            .collect();
        assert_eq!(long.len(), 1, "{long:?}");
    }

    #[test]
    fn nothing_is_shown_before_it_is_made() {
        let now = Instant::now();
        let mut line = Line::default();
        assert_eq!(line.turn(0, now), Turn::Idle);
        line.push("first", 7, 1);
        assert_eq!(line.turn(6, now), Turn::Made(7));
        assert_eq!(line.turn(7, now), Turn::Show("first", Shown::Generated(0)));
        line.shown(now);
        line.push("second", 9, 1);
        // Its own is not due yet, and the next frame is to be seen meanwhile.
        let Turn::At(due, Some(9)) = line.turn(7, now) else {
            panic!()
        };
        assert!(due > now + ms(8.0) && due < now + ms(17.0));
        assert_eq!(line.turn(7, due), Turn::Show("first", Shown::Kept));
        line.shown(due);
        assert_eq!(line.turn(7, due), Turn::Made(9));
        assert_eq!(line.len(), 1);
    }

    #[test]
    fn a_line_of_whole_frames_lets_generated_pictures_go() {
        let now = Instant::now();
        let mut line = Line::default();
        for (i, frame) in ["a", "b", "c"].into_iter().enumerate() {
            line.push(frame, i as u64 + 1, 1);
        }
        assert_eq!(line.turn(3, now), Turn::Show("a", Shown::Kept));
        line.shown(now);
        assert_eq!(line.take_let_go(), 1);
        // Two wait now: the next one is shown whole.
        let Turn::At(due, None) = line.turn(3, now) else {
            panic!()
        };
        assert_eq!(line.turn(3, due), Turn::Show("b", Shown::Generated(0)));
        assert_eq!(line.take_let_go(), 0);
    }

    #[test]
    fn frames_not_made_yet_are_no_reason_to_let_pictures_go() {
        let now = Instant::now();
        let mut line = Line::default();
        for (i, frame) in ["a", "b", "c"].into_iter().enumerate() {
            line.push(frame, i as u64 + 1, 1);
        }
        assert_eq!(line.turn(1, now), Turn::Show("a", Shown::Generated(0)));
    }

    #[test]
    fn a_flush_gives_each_frame_once_and_leaves_nothing() {
        let now = Instant::now();
        let mut line = Line::default();
        line.push("a", 1, 1);
        line.push("b", 2, 1);
        assert_eq!(line.turn(1, now), Turn::Show("a", Shown::Generated(0)));
        line.shown(now);
        assert_eq!(line.flush(), [("a", 1), ("b", 2)]);
        assert_eq!(line.take_let_go(), 1);
        assert_eq!(line.turn(2, now), Turn::Idle);
    }

    #[test]
    fn a_frame_without_generated_pictures_is_its_own_alone() {
        let now = Instant::now();
        let mut line = Line::default();
        line.push("a", 1, 0);
        assert_eq!(line.turn(1, now), Turn::Show("a", Shown::Kept));
        line.shown(now);
        assert_eq!(line.turn(1, now), Turn::Idle);
    }

    #[test]
    fn time_spent_showing_other_frames_is_no_frame_time() {
        let mut pace = Pace::default();
        let start = Instant::now();
        for i in 0..6 {
            pace.made(start + ms(20.0 * f64::from(i)));
        }
        pace.interrupted();
        pace.made(start + ms(5000.0));
        pace.made(start + ms(5020.0));
        assert!(pace.frame() < ms(20.5), "{:?}", pace.frame());
    }
}
