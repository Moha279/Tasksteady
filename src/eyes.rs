//! Eye breaks: every 20 minutes, 20 seconds of looking far away.

use std::time::Duration;

/// From one break to the next.
pub const WAIT: Duration = Duration::from_secs(20 * 60);
/// Until the next look, while nobody is there or an app fills the screen.
pub const AGAIN: Duration = Duration::from_secs(60);
/// Seconds between the warning and the black.
pub const WARNING: u32 = 5;
/// Characters in the user's own sentence.
pub const MOST: usize = 80;
/// Seconds of black, and the number of dots.
pub const BREAK: u32 = 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: i32,
    pub y: i32,
    pub r: i32,
}

/// A row that winds into the distance, for a screen of this size in pixels. The first is the nearest.
pub fn dots(w: i32, h: i32) -> [Dot; BREAK as usize] {
    // Drawn in a field 520 wide and 250 high, which is placed in the lower half of the screen.
    let s = 1.3 * w.min(h) as f32 / 1080.0;
    let (left, top) = (w as f32 / 2.0 - 260.0 * s, h as f32 * 0.77 - 250.0 * s);
    let (mut y, mut near) = (236.0, 1.0_f32);
    std::array::from_fn(|i| {
        let last = i + 1 == BREAK as usize;
        let x = 260.0 + 110.0 * (i as f32 * 0.42).sin() * near;
        let (up, r) = if last { (6.0, 3.0) } else { (0.0, 7.5 * near) };
        let dot = Dot {
            x: (left + x * s).round() as i32,
            y: (top + (y - up) * s).round() as i32,
            r: ((r * s).round() as i32).max(2),
        };
        y -= 26.0 * near;
        near *= 0.9;
        dot
    })
}

/// What is true when the wait is over.
#[derive(Clone, Copy)]
pub struct Seen {
    /// How long after its time the timer ended.
    pub late: Duration,
    pub locked: bool,
    /// An app fills the screen.
    pub full: bool,
    /// Since the last key or mouse.
    pub idle: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Next {
    Wait(Duration),
    Break,
}

const SENTENCES: [&str; 7] = [
    "Look up. The work will still be here.",
    "Find the farthest thing you can see.",
    "Twenty minutes done. Now rest your eyes.",
    "Let your shoulders drop, and look far away.",
    "Blink slowly a few times, then look into the distance.",
    "What is the weather doing outside?",
    "Breathe out. Nothing needs you for twenty seconds.",
];

#[derive(Default)]
pub struct Eyes {
    /// Nobody was there at the last look.
    away: bool,
    /// Built-in sentences used so far.
    used: usize,
}

impl Eyes {
    pub fn look(&mut self, seen: Seen) -> Next {
        let was_away = std::mem::take(&mut self.away);
        if seen.late > AGAIN {
            // The computer slept.
            return Next::Wait(WAIT);
        }
        if seen.locked || seen.idle >= WAIT {
            self.away = true;
            return Next::Wait(AGAIN);
        }
        if was_away {
            return Next::Wait(WAIT);
        }
        if seen.full { Next::Wait(AGAIN) } else { Next::Break }
    }

    /// Another reason begins the 20 minutes, so what was seen before no longer counts.
    pub fn start_anew(&mut self) {
        self.away = false;
    }

    /// The user's own sentence, or the next one of ours.
    pub fn sentence(&mut self, text: &str) -> String {
        let own = own(text);
        if !own.is_empty() {
            return own;
        }
        self.used += 1;
        SENTENCES[(self.used - 1) % SENTENCES.len()].into()
    }
}

/// A sentence as it is stored: one line, not too long.
pub fn own(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(MOST).collect::<String>().trim_end().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dots_run_into_the_distance_and_stay_inside() {
        for (w, h) in [(1920, 1080), (3840, 2160), (1366, 768), (1080, 1920), (3440, 1440)] {
            let all = dots(w, h);
            assert!(all.iter().all(|d| d.x - d.r > 0 && d.x + d.r < w), "{w}x{h}");
            // Above is the text, below the line about the sound.
            assert!(all.iter().all(|d| d.y - d.r > h * 46 / 100 && d.y + d.r < h * 78 / 100), "{w}x{h}");
            assert!(all.windows(2).all(|d| d[1].y < d[0].y), "{w}x{h}");
            // The last one is the goal, and its size is its own.
            assert!(all[..19].windows(2).all(|d| d[1].r <= d[0].r), "{w}x{h}");
            assert!(all.iter().all(|d| d.r >= 2), "{w}x{h}");
        }
    }

    fn seen() -> Seen {
        Seen { late: Duration::ZERO, locked: false, full: false, idle: Duration::from_secs(3) }
    }

    #[test]
    fn a_break_comes_to_somebody_at_the_pc() {
        assert_eq!(Eyes::default().look(seen()), Next::Break);
        // Reading without touching anything for 19 minutes is being there.
        assert_eq!(Eyes::default().look(Seen { idle: WAIT - AGAIN, ..seen() }), Next::Break);
    }

    #[test]
    fn after_sleep_the_count_starts_anew() {
        let late = Seen { late: Duration::from_secs(61), ..seen() };
        assert_eq!(Eyes::default().look(late), Next::Wait(WAIT));
        assert_eq!(Eyes::default().look(Seen { late: AGAIN, ..seen() }), Next::Break);
    }

    #[test]
    fn nobody_there_gets_no_break_and_neither_does_the_return() {
        for away in [Seen { locked: true, ..seen() }, Seen { idle: WAIT, ..seen() }] {
            let mut eyes = Eyes::default();
            assert_eq!(eyes.look(away), Next::Wait(AGAIN));
            assert_eq!(eyes.look(away), Next::Wait(AGAIN));
            assert_eq!(eyes.look(seen()), Next::Wait(WAIT), "back");
            assert_eq!(eyes.look(seen()), Next::Break);
        }
    }

    #[test]
    fn a_full_screen_only_delays_the_break() {
        let mut eyes = Eyes::default();
        assert_eq!(eyes.look(Seen { full: true, ..seen() }), Next::Wait(AGAIN));
        assert_eq!(eyes.look(seen()), Next::Break);
    }

    #[test]
    fn the_users_sentence_or_the_next_of_seven() {
        let mut eyes = Eyes::default();
        assert_eq!(eyes.sentence(" Breathe & blink "), "Breathe & blink");
        let all: Vec<String> = (0..8).map(|_| eyes.sentence("  ")).collect();
        assert_eq!(all[0], "Look up. The work will still be here.");
        assert_eq!(all[6], "Breathe out. Nothing needs you for twenty seconds.");
        assert_eq!(all[7], all[0]);
    }

    #[test]
    fn a_stored_sentence_is_one_short_line() {
        assert_eq!(own("  Look\r\nfar \t away "), "Look far away");
        assert_eq!(own(&"ü".repeat(200)).chars().count(), MOST);
    }
}
