use crate::db::Db;
use crate::tasks::lists;
use rusqlite::{OptionalExtension, Result};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Card,
    Pill,
    Edge,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Floating {
    pub x: i32,
    pub y: i32,
    pub transparency: u8,
    pub mode: Mode,
    pub shown: bool,
}

pub fn get(db: &Db, key: &str) -> Result<Option<String>> {
    db.conn.query_row("SELECT value FROM setting WHERE key = ?1", [key], |r| r.get(0)).optional()
}

pub fn set(db: &Db, key: &str, value: &str) -> Result<()> {
    db.conn.execute("INSERT OR REPLACE INTO setting(key, value) VALUES(?1, ?2)", [key, value])?;
    Ok(())
}

/// A switch. `None` when it was never used.
pub fn flag(db: &Db, key: &str) -> Result<Option<bool>> {
    Ok(match get(db, key)?.as_deref() {
        Some("1") => Some(true),
        Some("0") => Some(false),
        _ => None,
    })
}

pub fn set_flag(db: &Db, key: &str, on: bool) -> Result<()> {
    set(db, key, if on { "1" } else { "0" })
}

/// The closed groups, as "page/heading".
pub fn folded(db: &Db) -> Result<Vec<String>> {
    Ok(get(db, "folded")?.unwrap_or_default().lines().map(String::from).collect())
}

/// Closes an open group and opens a closed one.
pub fn toggle_fold(db: &Db, group: &str) -> Result<()> {
    let mut all = folded(db)?;
    let before = all.len();
    all.retain(|g| g != group);
    if all.len() == before {
        all.push(group.into());
    }
    set(db, "folded", &all.join("\n"))
}

/// Keys are "timer", "pinned" and "note".
pub fn load_floating(db: &Db, key: &str) -> Result<Floating> {
    // Far outside every screen: `place` turns this into the corner of the main one.
    let first = if key == "timer" {
        Floating { x: 1_000_000, y: 1_000_000, transparency: 30, mode: Mode::Card, shown: true }
    } else if key == "note" {
        // Below the place of the list.
        Floating { x: 1_000_000, y: 480, transparency: 0, mode: Mode::Card, shown: false }
    } else {
        // Below the close button of a maximised window.
        Floating { x: 1_000_000, y: 100, transparency: 20, mode: Mode::Card, shown: false }
    };
    Ok(get(db, key)?.and_then(|v| parse(&v)).unwrap_or(first))
}

pub fn save_floating(db: &Db, key: &str, f: &Floating) -> Result<()> {
    let mode = match f.mode {
        Mode::Card => "card",
        Mode::Pill => "pill",
        Mode::Edge => "edge",
    };
    set(db, key, &format!("{} {} {} {mode} {}", f.x, f.y, f.transparency, f.shown))
}

fn parse(value: &str) -> Option<Floating> {
    let mut parts = value.split(' ');
    let mut next = || parts.next();
    Some(Floating {
        x: next()?.parse().ok()?,
        y: next()?.parse().ok()?,
        transparency: clamp_transparency(next()?.parse().ok()?),
        mode: match next()? {
            "card" => Mode::Card,
            "pill" => Mode::Pill,
            "edge" => Mode::Edge,
            _ => return None,
        },
        shown: next()?.parse().ok()?,
    })
}

/// The list that floats above other apps.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PinnedList {
    Today,
    Inbox,
    Next7,
    Own(i64),
}

pub fn pinned_list(db: &Db) -> Result<Option<PinnedList>> {
    read_list(db, "pinned_list")
}

/// The list that was on screen last. At first that is Today.
pub fn last_pinned_list(db: &Db) -> Result<PinnedList> {
    Ok(read_list(db, "last_list")?.unwrap_or(PinnedList::Today))
}

fn read_list(db: &Db, key: &str) -> Result<Option<PinnedList>> {
    let Some(name) = get(db, key)? else { return Ok(None) };
    Ok(match name.as_str() {
        "" => None,
        "inbox" => Some(PinnedList::Inbox),
        "next7" => Some(PinnedList::Next7),
        // Also when its own list was deleted.
        _ => {
            let own = lists(db)?.into_iter().find(|(id, _)| id.to_string() == name);
            Some(own.map_or(PinnedList::Today, |(id, _)| PinnedList::Own(id)))
        }
    })
}

pub fn set_pinned_list(db: &Db, list: Option<PinnedList>) -> Result<()> {
    let name = match list {
        None => String::new(),
        Some(PinnedList::Today) => "today".into(),
        Some(PinnedList::Inbox) => "inbox".into(),
        Some(PinnedList::Next7) => "next7".into(),
        Some(PinnedList::Own(id)) => id.to_string(),
    };
    if list.is_some() {
        set(db, "last_list", &name)?;
    }
    set(db, "pinned_list", &name)
}

/// The nearest step of 5, from 0 to 80. More than 80 would make a window impossible to find.
pub fn clamp_transparency(percent: i32) -> u8 {
    ((percent.clamp(0, 80) + 2) / 5 * 5) as u8
}

/// The screen that shows most of a window at `saved`, or else the main one. `screens[0]` is the main screen.
pub fn screen_for(saved: (i32, i32), size: (i32, i32), screens: &[Rect]) -> Option<Rect> {
    let overlap = |s: &Rect| {
        let w = (saved.0 + size.0).min(s.x + s.w) - saved.0.max(s.x);
        let h = (saved.1 + size.1).min(s.y + s.h) - saved.1.max(s.y);
        w.max(0) as i64 * h.max(0) as i64
    };
    screens.iter().filter(|s| overlap(s) > 0).max_by_key(|s| overlap(s)).or(screens.first()).copied()
}

/// Where to put a window so all of it is visible.
pub fn place(saved: (i32, i32), size: (i32, i32), screens: &[Rect]) -> (i32, i32) {
    let Some(screen) = screen_for(saved, size, screens) else { return saved };
    let fit = |at: i32, len: i32, from: i32, room: i32| at.min(from + room - len).max(from);
    (fit(saved.0, size.0, screen.x, screen.w), fit(saved.1, size.1, screen.y, screen.h))
}

/// Where a window of `width` opens: centred below its line of width `line`, `gap` under the top of the screen.
pub fn below_line(screen: Rect, sixths: i32, line: i32, width: i32, corner: i32, gap: i32) -> (i32, i32) {
    (line_place(screen, sixths, line, corner) + (line - width) / 2, screen.y + gap)
}

/// Left edge of a line at the top of the screen, centred on `sixths` of its width. The buttons in the corner
/// of a maximised window stay free: they take `corner`.
pub fn line_place(screen: Rect, sixths: i32, width: i32, corner: i32) -> i32 {
    (screen.x + screen.w * sixths / 6 - width / 2).min(screen.x + screen.w - corner - width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    const MAIN: Rect = Rect { x: 0, y: 0, w: 1920, h: 1080 };

    #[test]
    fn a_line_and_its_window_stay_on_their_own_screen() {
        let second = Rect { x: 1920, y: 0, w: 1920, h: 1080 };
        let screen = screen_for((2500, 300), (200, 40), &[MAIN, second]).unwrap();
        assert_eq!(screen, second);
        assert_eq!(screen_for((1_000_000, 100), (200, 40), &[MAIN, second]), Some(MAIN));
        // The line's middle is at half of the screen; the window shares it.
        assert_eq!(below_line(screen, 3, 240, 290, 150, 19), (1920 + 960 - 145, 19));
    }
    const SECOND: Rect = Rect { x: 1920, y: 0, w: 1920, h: 1080 };

    #[test]
    fn transparency_is_clamped() {
        assert_eq!([-3, 42, 43, 95].map(clamp_transparency), [0, 40, 45, 80]);
    }

    #[test]
    fn floating_settings_survive() {
        let db = db::open_memory();
        assert_eq!(load_floating(&db, "timer").unwrap().transparency, 30);
        assert_eq!(load_floating(&db, "pinned").unwrap().transparency, 20);
        let f = Floating { x: -40, y: 900, transparency: 55, mode: Mode::Pill, shown: false };
        save_floating(&db, "timer", &f).unwrap();
        assert_eq!(load_floating(&db, "timer").unwrap(), f);
        assert_eq!(load_floating(&db, "pinned").unwrap().transparency, 20);
    }

    #[test]
    fn pinned_list_survives_restart() {
        let db = db::open_memory();
        assert_eq!((pinned_list(&db).unwrap(), last_pinned_list(&db).unwrap()), (None, PinnedList::Today));
        let study = crate::tasks::add_list(&db, "Study").unwrap();
        for list in [PinnedList::Today, PinnedList::Inbox, PinnedList::Next7, PinnedList::Own(study)] {
            set_pinned_list(&db, Some(list)).unwrap();
            assert_eq!(pinned_list(&db).unwrap(), Some(list));
        }
        set_pinned_list(&db, None).unwrap();
        assert_eq!((pinned_list(&db).unwrap(), last_pinned_list(&db).unwrap()), (None, PinnedList::Own(study)));
        set_pinned_list(&db, Some(PinnedList::Own(study))).unwrap();
        crate::tasks::delete_list(&db, study).unwrap();
        assert_eq!(pinned_list(&db).unwrap(), Some(PinnedList::Today), "a deleted list");
        assert_eq!(last_pinned_list(&db).unwrap(), PinnedList::Today);
    }

    #[test]
    fn a_new_list_is_not_the_deleted_one() {
        let db = db::open_memory();
        let study = crate::tasks::add_list(&db, "Study").unwrap();
        set_pinned_list(&db, Some(PinnedList::Own(study))).unwrap();
        crate::tasks::delete_list(&db, study).unwrap();
        crate::tasks::add_list(&db, "Shopping").unwrap();
        assert_eq!(pinned_list(&db).unwrap(), Some(PinnedList::Today));
    }

    #[test]
    fn unreadable_settings_fall_back() {
        let db = db::open_memory();
        set(&db, "timer", "nonsense").unwrap();
        assert_eq!(load_floating(&db, "timer").unwrap().transparency, 30);
    }

    #[test]
    fn visible_position_is_kept() {
        assert_eq!(place((2000, 100), (260, 90), &[MAIN, SECOND]), (2000, 100));
    }

    #[test]
    fn missing_screen_returns_to_main() {
        assert_eq!(place((2000, 100), (260, 90), &[MAIN]), (1660, 100));
    }

    #[test]
    fn half_hidden_is_pulled_in() {
        assert_eq!(place((-100, 1050), (260, 90), &[MAIN, SECOND]), (0, 990));
        assert_eq!(place((3700, 5), (260, 90), &[MAIN, SECOND]), (3580, 5));
    }

    #[test]
    fn lines_share_the_top_and_leave_the_corner_free() {
        assert_eq!([1, 3, 5].map(|at| line_place(SECOND, at, 160, 150)), [2160, 2800, 3440]);
        let small = Rect { x: 0, y: 0, w: 1280, h: 720 };
        assert_eq!(line_place(small, 5, 160, 150), 970);
    }

    #[test]
    fn window_larger_than_screen_shows_its_top_left() {
        assert_eq!(place((50, 50), (4000, 2000), &[MAIN]), (0, 0));
    }

    #[test]
    fn first_start_puts_timer_bottom_right() {
        let f = load_floating(&db::open_memory(), "timer").unwrap();
        assert_eq!(place((f.x, f.y), (260, 90), &[MAIN]), (1660, 990));
    }

    #[test]
    fn groups_stay_closed_until_toggled_again() {
        let db = crate::db::open_memory();
        toggle_fold(&db, "1/My lists").unwrap();
        toggle_fold(&db, "0/Morning").unwrap();
        assert_eq!(folded(&db).unwrap(), ["1/My lists", "0/Morning"]);
        toggle_fold(&db, "1/My lists").unwrap();
        assert_eq!(folded(&db).unwrap(), ["0/Morning"]);
    }

    #[test]
    fn a_flag_survives_and_nonsense_is_no_answer() {
        let db = db::open_memory();
        assert_eq!(flag(&db, "sound").unwrap(), None);
        set_flag(&db, "sound", false).unwrap();
        assert_eq!(flag(&db, "sound").unwrap(), Some(false));
        set_flag(&db, "sound", true).unwrap();
        assert_eq!(flag(&db, "sound").unwrap(), Some(true));
        set(&db, "sound", "maybe").unwrap();
        assert_eq!(flag(&db, "sound").unwrap(), None);
    }
}
