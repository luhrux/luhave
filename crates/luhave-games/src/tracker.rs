use std::time::{Duration, Instant};

use crate::Game;

/// A game counts as closed only after its window has been gone this long. Games recreate their
/// window when the resolution or display mode changes.
const CLOSE_DELAY: Duration = Duration::from_secs(6);

/// Follows the current game across scans: the one in front, or the last one that was while it
/// keeps running (so switching to a browser changes nothing), or any running one.
#[derive(Debug, Default)]
pub struct Tracker {
    /// Each game with the time it was last seen.
    running: Vec<(Game, Instant)>,
    current: Option<String>,
    last_closed: Option<(Game, Instant)>,
}

type Names = (Option<String>, Vec<(String, String)>);

impl Tracker {
    /// Feed the latest scan. Returns whether the current game or the set of games changed.
    pub fn update(&mut self, games: Vec<Game>, now: Instant) -> bool {
        let before = self.names();
        for g in games {
            match self.running.iter_mut().find(|(r, _)| r.key == g.key) {
                Some(r) => *r = (g, now),
                None => self.running.push((g, now)),
            }
        }
        for (g, seen) in &mut self.running {
            g.foreground &= *seen == now;
        }
        let (kept, closed): (Vec<_>, Vec<_>) = std::mem::take(&mut self.running)
            .into_iter()
            .partition(|(_, seen)| now.duration_since(*seen) < CLOSE_DELAY);
        self.running = kept;
        if let Some(c) = closed
            .into_iter()
            .find(|(g, _)| Some(&g.key) == self.current.as_ref())
        {
            self.last_closed = Some(c);
        }
        let pick = self
            .running()
            .find(|g| g.foreground)
            .or_else(|| self.current())
            .or_else(|| self.running().next())
            .map(|g| g.key.clone());
        self.current = pick;
        before != self.names()
    }

    /// Forget everything, e.g. when detection is turned off. Returns whether that is a change.
    pub fn clear(&mut self) -> bool {
        let had = !self.running.is_empty();
        *self = Self::default();
        had
    }

    fn names(&self) -> Names {
        let running = self.running().map(|g| (g.key.clone(), g.name.clone()));
        (self.current.clone(), running.collect())
    }

    pub fn running(&self) -> impl Iterator<Item = &Game> {
        self.running.iter().map(|(g, _)| g)
    }

    pub fn current(&self) -> Option<&Game> {
        let key = self.current.as_ref()?;
        self.running().find(|g| g.key == *key)
    }

    /// The game a clip that began at `since` belongs to: the current one, or the one that was
    /// closed after the clip began.
    pub fn game_since(&self, since: Instant) -> Option<&Game> {
        self.current().or_else(|| {
            let (g, seen) = self.last_closed.as_ref()?;
            (*seen >= since).then_some(g)
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::Source;

    fn g(key: &str, foreground: bool) -> Game {
        Game {
            key: key.into(),
            name: key.into(),
            source: Source::Known,
            executable: key.into(),
            pid: 1,
            foreground,
        }
    }

    fn current(t: &Tracker) -> Option<&str> {
        t.current().map(|g| g.key.as_str())
    }

    #[test]
    fn follows_the_foreground_game_and_sticks() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut t = Tracker::default();
        assert!(t.update(vec![g("a", false), g("b", true)], at(0)));
        assert_eq!(current(&t), Some("b"));
        // Alt-tab to a browser: still b, and nothing to report.
        assert!(!t.update(vec![g("a", false), g("b", false)], at(2)));
        assert_eq!(current(&t), Some("b"));
        assert!(t.update(vec![g("a", true), g("b", false)], at(4)));
        assert_eq!(current(&t), Some("a"));
        assert_eq!(t.running().count(), 2);
    }

    #[test]
    fn short_window_loss_is_not_an_exit() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut t = Tracker::default();
        t.update(vec![g("a", true)], at(0));
        assert!(!t.update(vec![], at(2)));
        assert!(!t.update(vec![g("a", true)], at(4)));
        assert!(!t.update(vec![], at(8)));
        assert!(t.update(vec![], at(10)));
        assert_eq!(current(&t), None);
    }

    #[test]
    fn clip_saved_after_exit_keeps_its_game() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut t = Tracker::default();
        t.update(vec![g("a", true)], at(10));
        t.update(vec![], at(20));
        assert_eq!(t.game_since(at(5)).unwrap().key, "a");
        // The clip began after the game was gone.
        assert!(t.game_since(at(15)).is_none());
        t.update(vec![g("b", false)], at(30));
        assert_eq!(t.game_since(at(5)).unwrap().key, "b");
    }
}
