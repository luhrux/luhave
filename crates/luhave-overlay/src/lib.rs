//! A small status display above other windows: recording time and short messages.
//!
//! It is an ordinary window of Luhave's own: it takes no clicks and no focus, and nothing is
//! loaded into other programs. Windows leaves it out of recordings and screenshots. It cannot be
//! seen above games in exclusive fullscreen.

use std::time::{Duration, Instant};

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::Overlay;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Corner {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Recording,
    Paused,
    Good,
    Bad,
}

/// A running recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recording {
    /// Length at `since`, or now if it is paused.
    pub recorded: Duration,
    /// Since when it has been running. `None` while paused.
    pub since: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub good: bool,
    pub until: Instant,
}

/// What to show. With neither a recording nor a message, the window is hidden.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Content {
    pub corner: Corner,
    pub recording: Option<Recording>,
    pub message: Option<Message>,
}

const MAX_CHARS: usize = 160;

impl Content {
    /// The lines to draw at `now`.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn lines(&self, now: Instant) -> Vec<(Mark, String)> {
        let mut out = Vec::new();
        if let Some(r) = self.recording {
            let running = r
                .since
                .map_or(Duration::ZERO, |s| now.saturating_duration_since(s));
            let time = clock(r.recorded + running);
            out.push(match r.since {
                Some(_) => (Mark::Recording, time),
                None => (Mark::Paused, format!("{time}  Paused")),
            });
        }
        if let Some(m) = self.message.as_ref().filter(|m| m.until > now) {
            let mut text: String = m.text.chars().take(MAX_CHARS).collect();
            if text.len() < m.text.len() {
                text.push('…');
            }
            out.push((if m.good { Mark::Good } else { Mark::Bad }, text));
        }
        out
    }
}

/// `1:05` or `1:02:05`.
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_time_pause_and_messages_until_they_end() {
        let now = Instant::now();
        let later = |s| now + Duration::from_secs(s);
        let mut c = Content::default();
        assert!(c.lines(now).is_empty());
        c.recording = Some(Recording {
            recorded: Duration::from_secs(3600),
            since: Some(now),
        });
        c.message = Some(Message {
            text: "Clip saved".into(),
            good: true,
            until: later(3),
        });
        assert_eq!(
            c.lines(later(2)),
            [
                (Mark::Recording, "1:00:02".into()),
                (Mark::Good, "Clip saved".into())
            ]
        );
        assert_eq!(c.lines(later(3)).len(), 1);
        c.recording = Some(Recording {
            recorded: Duration::from_secs(65),
            since: None,
        });
        assert_eq!(c.lines(later(9)), [(Mark::Paused, "1:05  Paused".into())]);
    }

    #[test]
    fn long_messages_are_shortened() {
        let now = Instant::now();
        let c = Content {
            message: Some(Message {
                text: "ä".repeat(500),
                good: false,
                until: now + Duration::from_secs(1),
            }),
            ..Content::default()
        };
        assert_eq!(c.lines(now)[0].1.chars().count(), MAX_CHARS + 1);
    }
}
