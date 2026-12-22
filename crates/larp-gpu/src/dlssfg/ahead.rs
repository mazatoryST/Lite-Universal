//! FSR's context, made on a thread of its own and kept for when generation
//! is on again.
//!
//! AMD's runtime takes its time to make one: 0.15 s where its library and
//! the driver's shaders are in memory, and in one game with both on slow
//! disks 2.0 s the first time and 6.0 s the second. It was made at the
//! title's present and let go as generation went off, so that is how long
//! the picture stood still at each press of the key that turns it on. Here
//! nobody waits for it: until it is there the title's frames are presented
//! as they are.

use std::sync::Mutex;

/// What is made of a `K`: one at a time, and the last one kept.
pub(super) struct Ahead<K, T>(Mutex<State<K, T>>);

enum State<K, T> {
    Nothing,
    Making,
    Made(K, T),
    /// It could not be made: not asked for until [`Ahead::again`].
    Refused(K),
}

/// What there is for a key.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Found<T> {
    There(T),
    /// Not yet: to be asked for again at a later frame.
    Making,
    Refused,
}

impl<K: Copy + PartialEq + Send + 'static, T: Clone + Send + 'static> Ahead<K, T> {
    pub(super) const fn new() -> Self {
        Self(Mutex::new(State::Nothing))
    }

    /// What there is for `key`. Where nothing is, `make` starts on a thread of
    /// its own, which lets go of what was made for another key first.
    pub(super) fn find(&'static self, key: K, make: fn(K) -> Option<T>) -> Found<T> {
        let mut state = super::held(&self.0);
        match &*state {
            State::Made(of, made) if *of == key => return Found::There(made.clone()),
            State::Refused(of) if *of == key => return Found::Refused,
            State::Making => return Found::Making,
            _ => {}
        }
        let old = std::mem::replace(&mut *state, State::Making);
        let spawned = std::thread::Builder::new().name("larp-generation".into()).spawn(move || {
            drop(old);
            let made = make(key).map_or(State::Refused(key), |made| State::Made(key, made));
            *super::held(&self.0) = made;
        });
        if spawned.is_err() {
            *state = State::Nothing;
        }
        Found::Making
    }

    /// Generation is turned on: what could not be made may be by now.
    pub(super) fn again(&self) {
        let mut state = super::held(&self.0);
        if matches!(*state, State::Refused(_)) {
            *state = State::Nothing;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Ahead, Found};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};

    /// Asks as the title's presents do, until it is there or refused.
    fn wait<T>(ahead: &'static Ahead<u32, T>, key: u32, make: fn(u32) -> Option<T>) -> Found<T>
    where
        T: Clone + Send + 'static,
    {
        let started = Instant::now();
        loop {
            match ahead.find(key, make) {
                Found::Making => assert!(started.elapsed() < Duration::from_secs(10), "it never came"),
                found => return found,
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn it_is_made_once_and_on_another_thread() {
        static AHEAD: Ahead<u32, (u32, ThreadId)> = Ahead::new();
        static TIMES: AtomicUsize = AtomicUsize::new(0);
        fn make(key: u32) -> Option<(u32, ThreadId)> {
            TIMES.fetch_add(1, SeqCst);
            std::thread::sleep(Duration::from_millis(50));
            Some((key, std::thread::current().id()))
        }
        assert_eq!(AHEAD.find(7, make), Found::Making);
        let Found::There((key, by)) = wait(&AHEAD, 7, make) else { panic!("refused") };
        assert_eq!(key, 7);
        assert_ne!(by, std::thread::current().id());
        // Generation went off and is on again.
        assert_eq!(AHEAD.find(7, make), Found::There((key, by)));
        assert_eq!(TIMES.load(SeqCst), 1);
    }

    #[test]
    fn the_last_one_is_let_go_before_another_is_made() {
        static ALIVE: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        struct One;
        impl Drop for One {
            fn drop(&mut self) {
                ALIVE.fetch_sub(1, SeqCst);
            }
        }
        static AHEAD: Ahead<u32, Arc<One>> = Ahead::new();
        fn make(_: u32) -> Option<Arc<One>> {
            MOST.fetch_max(ALIVE.fetch_add(1, SeqCst) + 1, SeqCst);
            Some(Arc::new(One))
        }
        assert!(matches!(wait(&AHEAD, 1, make), Found::There(_)));
        assert!(matches!(AHEAD.find(2, make), Found::Making));
        assert!(matches!(wait(&AHEAD, 2, make), Found::There(_)));
        assert_eq!((ALIVE.load(SeqCst), MOST.load(SeqCst)), (1, 1));
    }

    #[test]
    fn one_that_cannot_be_made_is_not_asked_for_again() {
        static AHEAD: Ahead<u32, u32> = Ahead::new();
        static TIMES: AtomicUsize = AtomicUsize::new(0);
        fn make(key: u32) -> Option<u32> {
            TIMES.fetch_add(1, SeqCst);
            (key == 2).then_some(key)
        }
        assert_eq!(wait(&AHEAD, 1, make), Found::Refused);
        assert_eq!(AHEAD.find(1, make), Found::Refused);
        assert_eq!(TIMES.load(SeqCst), 1);
        assert_eq!(wait(&AHEAD, 2, make), Found::There(2));
    }

    #[test]
    fn one_that_cannot_be_made_is_tried_again_when_turned_on_again() {
        static AHEAD: Ahead<u32, u32> = Ahead::new();
        static TIMES: AtomicUsize = AtomicUsize::new(0);
        fn make(key: u32) -> Option<u32> {
            // There was no memory for the first.
            (TIMES.fetch_add(1, SeqCst) != 0).then_some(key)
        }
        assert_eq!(wait(&AHEAD, 1, make), Found::Refused);
        AHEAD.again();
        assert_eq!(wait(&AHEAD, 1, make), Found::There(1));
        AHEAD.again();
        assert_eq!(AHEAD.find(1, make), Found::There(1));
        assert_eq!(TIMES.load(SeqCst), 2);
    }

    #[test]
    fn another_asked_for_meanwhile_waits_its_turn() {
        static AHEAD: Ahead<u32, u32> = Ahead::new();
        static NOW: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        fn make(key: u32) -> Option<u32> {
            MOST.fetch_max(NOW.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(Duration::from_millis(30));
            NOW.fetch_sub(1, SeqCst);
            Some(key)
        }
        assert_eq!(AHEAD.find(1, make), Found::Making);
        assert_eq!(AHEAD.find(2, make), Found::Making);
        assert_eq!(wait(&AHEAD, 2, make), Found::There(2));
        assert_eq!(MOST.load(SeqCst), 1);
    }
}
