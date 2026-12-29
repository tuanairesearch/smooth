//! When an open panel leaves because the pointer has gone away from it.
use std::time::{Duration, Instant};

/// Long enough to cut a corner on the way to something else in the panel.
const REST: Duration = Duration::from_millis(300);
/// Until then a panel may still be on its way to its place.
const ARRIVE: Duration = Duration::from_millis(500);

/// One per open panel. A panel opened with the keyboard may be far from the pointer, so nothing
/// counts until the pointer has been there once.
#[derive(Clone, Copy, Debug, Default)]
pub struct Leaving {
    been: bool,
    since: Option<Instant>,
    /// Opened with a key: where the pointer lay then, and when that was.
    lay: Option<((i32, i32), Instant)>,
}
impl Leaving {
    /// For a panel opened with a key. It may open right under a pointer that nobody is holding, and
    /// that has not come to it: only one that moves counts.
    pub fn by_key(pointer: (i32, i32), now: Instant) -> Leaving {
        Leaving { lay: Some((pointer, now)), ..Default::default() }
    }
    /// Is it time to close? `gap`: from the pointer to the panel. `busy`: it is still in use.
    pub fn look(&mut self, pointer: (i32, i32), gap: f32, limit: f32, busy: bool, now: Instant) -> bool {
        if self.lay.is_some_and(|(at, t)| pointer == at || now.duration_since(t) < ARRIVE) {
            return false;
        }
        self.lay = None;
        self.been |= gap <= 0.0;
        if !self.been || busy || gap <= limit {
            self.since = None;
            return false;
        }
        now.duration_since(*self.since.get_or_insert(now)) >= REST
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_only_after_the_pointer_was_there_and_stayed_away() {
        let (t, ms) = (Instant::now(), Duration::from_millis);
        let mut l = Leaving::default();
        assert!(!l.look((0, 0), 500.0, 90.0, false, t));
        assert!(!l.look((0, 0), 500.0, 90.0, false, t + ms(5000)), "opened with the keyboard");
        assert!(!l.look((0, 0), 0.0, 90.0, false, t + ms(5100)));
        assert!(!l.look((0, 0), 80.0, 90.0, false, t + ms(9000)), "still close by");
        assert!(!l.look((0, 0), 200.0, 90.0, false, t + ms(9100)));
        assert!(!l.look((0, 0), 10.0, 90.0, false, t + ms(9200)), "came back");
        assert!(!l.look((0, 0), 200.0, 90.0, false, t + ms(9300)));
        assert!(l.look((0, 0), 200.0, 90.0, false, t + ms(9600)));
    }
    #[test]
    fn a_key_does_not_count_a_pointer_that_only_lies_there() {
        let (t, ms) = (Instant::now(), Duration::from_millis);
        let mut l = Leaving::by_key((5, 5), t);
        assert!(!l.look((5, 5), 0.0, 90.0, false, t + ms(100)), "it opened under the pointer");
        assert!(!l.look((5, 5), 400.0, 90.0, false, t + ms(200)), "and moved on to its place");
        assert!(!l.look((5, 5), 400.0, 90.0, false, t + ms(9000)));
        assert!(!l.look((9, 5), 300.0, 90.0, false, t + ms(9100)), "it has not come there yet");
        assert!(!l.look((9, 5), 300.0, 90.0, false, t + ms(9900)));
        assert!(!l.look((300, 5), 0.0, 90.0, false, t + ms(10000)));
        assert!(!l.look((9, 5), 300.0, 90.0, false, t + ms(10100)));
        assert!(l.look((9, 5), 300.0, 90.0, false, t + ms(10400)));
    }
    #[test]
    fn stays_while_it_is_used() {
        let (t, ms) = (Instant::now(), Duration::from_millis);
        let mut l = Leaving::default();
        l.look((0, 0), 0.0, 90.0, false, t);
        assert!(!l.look((0, 0), 200.0, 90.0, true, t + ms(1000)));
        assert!(!l.look((0, 0), 200.0, 90.0, true, t + ms(9000)));
        assert!(!l.look((0, 0), 200.0, 90.0, false, t + ms(9100)), "counts from when it was let go");
        assert!(l.look((0, 0), 200.0, 90.0, false, t + ms(9400)));
    }
}
