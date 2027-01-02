use crate::db::{Day, Db};
use crate::{routines, settings, tasks};
use chrono::{Datelike, Days};
use rusqlite::{OptionalExtension, Result, params};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DayScore {
    pub day: Day,
    pub kept: u32,
    pub planned: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Totals {
    pub focus_hours: u32,
    pub pages: u32,
    pub books: u32,
}

/// From this percentage on it was a good day.
pub const GOOD: u32 = 80;

/// Counts today's routines and starred tasks, stores the result and returns it.
pub fn refresh_today(db: &Db, today: Day) -> Result<DayScore> {
    if let Some(stored) = ended(db, today)? {
        return Ok(stored);
    }
    routines::ensure_day(db, today)?;
    let routines = routines::due_on(db, today)?;
    let stars = tasks::starred(db, today)?;
    let kept = routines.iter().filter(|r| r.done).count() + stars.iter().filter(|t| t.done_day.is_some()).count();
    let score = DayScore { day: today, kept: kept as u32, planned: (routines.len() + stars.len()) as u32 };
    db.conn.execute(
        "INSERT INTO day(day, kept, planned) VALUES(?1, ?2, ?3)
         ON CONFLICT DO UPDATE SET kept = excluded.kept, planned = excluded.planned",
        params![score.day, score.kept, score.planned],
    )?;
    Ok(score)
}

/// Everything that happens once when a new day begins, or at the first start in it.
pub fn start_day(db: &Db, today: Day) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;
    let open = settings::get(db, "open_day")?.and_then(|d| d.parse::<Day>().ok());
    // Only a step forward ends a day. One start with a wrong future clock must not end the days until then.
    if let Some(open) = open.filter(|open| *open < today) {
        tx.execute("UPDATE day SET ended = 1 WHERE day = ?1", [open])?;
    }
    settings::set(db, "open_day", &today.to_string())?;
    close_gap(db, today)?;
    if ended(db, today)?.is_none() {
        // A start with the clock set ahead wrote this day already, after the plan of that time.
        tx.execute("DELETE FROM routine_day WHERE day = ?1 AND amount = 0", [today])?;
        routines::ensure_day(db, today)?;
    }
    tasks::drop_finished_stars(db, today)?;
    tasks::purge_trash(db, today)?;
    tx.commit()
}

/// The result of a day that was already left behind. It stays fixed when the clock is set back.
fn ended(db: &Db, day: Day) -> Result<Option<DayScore>> {
    let mut query = db.conn.prepare_cached("SELECT kept, planned FROM day WHERE day = ?1 AND ended = 1")?;
    query.query_row([day], |r| Ok(DayScore { day, kept: r.get(0)?, planned: r.get(1)? })).optional()
}

/// The routines of days on which the app was never opened count as missed.
fn close_gap(db: &Db, today: Day) -> Result<()> {
    // Not the newest of all: one start with a wrong future clock must not end the recording until then.
    let last: Option<Day> = db.conn.query_row("SELECT MAX(day) FROM day WHERE day < ?1", [today], |r| r.get(0))?;
    let Some(last) = last else { return Ok(()) };
    let mut day = last + Days::new(1);
    while day < today {
        routines::ensure_day(db, day)?;
        db.conn.execute(
            "INSERT INTO day(day, kept, planned)
             SELECT ?1, COALESCE(SUM(amount >= target), 0), COUNT(*) FROM routine_day WHERE day = ?1",
            [day],
        )?;
        day = day + Days::new(1);
    }
    Ok(())
}

/// For a session of an earlier day that was saved or removed after 04:00: its minutes count for its own day.
pub fn late_minutes(db: &Db, day: Day) -> Result<()> {
    let kept = || Ok::<_, rusqlite::Error>(routines::due_on(db, day)?.iter().filter(|r| r.done).count());
    let tx = db.conn.unchecked_transaction()?;
    let before = kept()?;
    routines::sync_minutes(db, day)?;
    let change = kept()? as i64 - before as i64;
    tx.execute("UPDATE day SET kept = MAX(kept + ?2, 0) WHERE day = ?1", params![day, change])?;
    tx.commit()
}

pub fn days(db: &Db, from: Day, to: Day) -> Result<Vec<DayScore>> {
    let mut query =
        db.conn.prepare_cached("SELECT day, kept, planned FROM day WHERE day BETWEEN ?1 AND ?2 ORDER BY day")?;
    let rows =
        query.query_map([from, to], |r| Ok(DayScore { day: r.get(0)?, kept: r.get(1)?, planned: r.get(2)? }))?;
    rows.collect()
}

/// Colour step of a day: 3 from 80%, 2 from 50%, 1 from 25%, otherwise 0. None when nothing was planned.
pub fn band(kept: u32, planned: u32) -> Option<u8> {
    let percent = (kept * 100).checked_div(planned)?;
    Some(match percent {
        GOOD.. => 3,
        50.. => 2,
        25.. => 1,
        _ => 0,
    })
}

/// Days in a row with at least half of the plan done: now, and the best ever. Days without a plan are skipped,
/// and `today` ends nothing before it is over.
pub fn runs(days: &[DayScore], today: Day) -> (u32, u32) {
    let (mut now, mut best) = (0, 0);
    for d in days {
        match band(d.kept, d.planned) {
            Some(2..) => now += 1,
            Some(_) if d.day != today => now = 0,
            _ => {}
        }
        best = best.max(now);
    }
    (now, best)
}

/// How many more things make this a good day.
pub fn to_good(d: &DayScore) -> u32 {
    (d.planned * GOOD).div_ceil(100).saturating_sub(d.kept)
}

/// The first year with a stored day.
pub fn first_year(db: &Db) -> Result<Option<i32>> {
    let first: Option<Day> = db.conn.query_row("SELECT MIN(day) FROM day", [], |r| r.get(0))?;
    Ok(first.map(|d| d.year()))
}

pub fn totals(db: &Db, year: i32) -> Result<Totals> {
    let sum = |sql: &str| -> Result<u32> {
        db.conn.query_row(&format!("{sql} WHERE day BETWEEN ?1 || '-01-01' AND ?1 || '-12-31'"), [year], |r| r.get(0))
    };
    Ok(Totals {
        focus_hours: sum("SELECT COALESCE(SUM(seconds), 0) / 3600 FROM session")?,
        pages: sum("SELECT COALESCE(SUM(pages), 0) FROM book_day")?,
        books: sum("SELECT COUNT(*) FROM book_finish")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory;
    use crate::focus::{self, Session, Source, Target};
    use crate::reading::{self, NewBook};
    use crate::routines::{EVERY_DAY, Kind, Part, Routine};
    use crate::tasks::TaskInput;

    /// 8 February 2027 is a Monday.
    fn feb(d: u32) -> Day {
        Day::from_ymd_opt(2027, 2, d).unwrap()
    }

    fn routine(db: &Db, kind: Kind, weekdays: u8, day: Day) -> i64 {
        let r = Routine { id: 0, title: "r".into(), part: Part::Morning, kind, weekdays, goal_id: None, stopped: false };
        routines::add(db, &r, day).unwrap()
    }

    fn task(db: &Db) -> i64 {
        tasks::add(db, &TaskInput { title: "t".into(), quadrant: 1, list_id: None, due: None, goal_id: None }).unwrap()
    }

    fn session(db: &Db, routine: i64, minutes: u32, day: Day) {
        let target = Target { source: Source::Routine(routine), list_id: None, goal_id: None, title: "s".into() };
        focus::save(db, &Session { row: None, target, started: 0, ended: 0, seconds: minutes * 60, note: String::new() }, day).unwrap();
    }

    fn score(day: u32, kept: u32, planned: u32) -> DayScore {
        DayScore { day: feb(day), kept, planned }
    }

    #[test]
    fn counts_routines_and_stars_only() {
        let db = open_memory();
        for _ in 0..4 {
            routine(&db, Kind::Tick, EVERY_DAY, feb(11));
        }
        routines::set_tick(&db, 1, feb(11), true).unwrap();
        for n in 0..8 {
            let id = task(&db);
            if n < 3 {
                tasks::set_star(&db, id, true).unwrap();
            }
            if n != 0 && n != 1 {
                tasks::set_done(&db, id, Some(feb(11))).unwrap();
            }
        }
        assert_eq!(refresh_today(&db, feb(11)).unwrap(), score(11, 2, 7));
        assert_eq!(days(&db, feb(1), feb(28)).unwrap(), [score(11, 2, 7)]);
    }

    #[test]
    fn band_edges() {
        let of_100 = |kept| band(kept, 100);
        assert_eq!([80, 79, 50, 49, 25, 24, 0].map(of_100), [3, 2, 2, 1, 1, 0, 0].map(Some));
        assert_eq!(band(0, 0), None);
    }

    #[test]
    fn gap_days_count_as_missed() {
        let db = open_memory();
        routine(&db, Kind::Tick, EVERY_DAY, feb(8));
        routine(&db, Kind::Tick, 0b0000010, feb(8));
        let t = task(&db);
        tasks::set_star(&db, t, true).unwrap();
        refresh_today(&db, feb(8)).unwrap();
        start_day(&db, feb(11)).unwrap();
        assert_eq!(days(&db, feb(8), feb(11)).unwrap(), [score(8, 0, 2), score(9, 0, 2), score(10, 0, 1)]);
    }

    #[test]
    fn a_late_session_that_is_deleted_leaves_its_day() {
        let db = open_memory();
        let id = routine(&db, Kind::Minutes { target: 30, list_id: None }, EVERY_DAY, feb(8));
        start_day(&db, feb(8)).unwrap();
        refresh_today(&db, feb(8)).unwrap();
        start_day(&db, feb(9)).unwrap();
        session(&db, id, 30, feb(8));
        late_minutes(&db, feb(8)).unwrap();
        assert_eq!(days(&db, feb(8), feb(8)).unwrap(), [score(8, 1, 1)]);
        db.conn.execute("DELETE FROM session", []).unwrap();
        late_minutes(&db, feb(8)).unwrap();
        assert_eq!(days(&db, feb(8), feb(8)).unwrap(), [score(8, 0, 1)]);
    }

    #[test]
    fn missed_days_are_recorded_although_a_later_day_is_stored() {
        let db = open_memory();
        routine(&db, Kind::Tick, EVERY_DAY, feb(8));
        refresh_today(&db, feb(8)).unwrap();
        refresh_today(&db, feb(20)).unwrap();
        start_day(&db, feb(11)).unwrap();
        assert_eq!(days(&db, feb(9), feb(10)).unwrap(), [score(9, 0, 1), score(10, 0, 1)]);
    }

    #[test]
    fn first_run_fills_nothing() {
        let db = open_memory();
        start_day(&db, feb(11)).unwrap();
        assert!(days(&db, feb(1), feb(28)).unwrap().is_empty());
        assert_eq!(first_year(&db).unwrap(), None);
        refresh_today(&db, feb(11)).unwrap();
        assert_eq!(first_year(&db).unwrap(), Some(2027));
    }

    #[test]
    fn future_day_changes_nothing() {
        let db = open_memory();
        routine(&db, Kind::Tick, EVERY_DAY, feb(20));
        refresh_today(&db, feb(20)).unwrap();
        start_day(&db, feb(11)).unwrap();
        assert_eq!(days(&db, feb(1), feb(28)).unwrap(), [score(20, 0, 1)]);
    }

    #[test]
    fn clock_set_back_keeps_the_stored_day() {
        let db = open_memory();
        let id = routine(&db, Kind::Tick, EVERY_DAY, feb(8));
        start_day(&db, feb(8)).unwrap();
        routines::set_tick(&db, id, feb(8), true).unwrap();
        refresh_today(&db, feb(8)).unwrap();
        start_day(&db, feb(9)).unwrap();
        routine(&db, Kind::Tick, EVERY_DAY, feb(9));
        refresh_today(&db, feb(9)).unwrap();
        start_day(&db, feb(8)).unwrap();
        assert_eq!(refresh_today(&db, feb(8)).unwrap(), score(8, 1, 1));
        assert_eq!(days(&db, feb(8), feb(8)).unwrap(), [score(8, 1, 1)]);
        // Back on the newest day, counting goes on.
        start_day(&db, feb(9)).unwrap();
        routines::set_tick(&db, id, feb(9), true).unwrap();
        assert_eq!(refresh_today(&db, feb(9)).unwrap(), score(9, 1, 2));
    }

    #[test]
    fn one_start_in_the_future_does_not_stop_counting() {
        let db = open_memory();
        let id = routine(&db, Kind::Tick, EVERY_DAY, feb(8));
        for day in [8, 20, 9, 10] {
            start_day(&db, feb(day)).unwrap();
            refresh_today(&db, feb(day)).unwrap();
        }
        routine(&db, Kind::Tick, EVERY_DAY, feb(10));
        routines::set_tick(&db, id, feb(10), true).unwrap();
        assert_eq!(refresh_today(&db, feb(10)).unwrap(), score(10, 1, 2));
    }

    #[test]
    fn days_written_ahead_follow_the_plan_that_holds_when_they_come() {
        let db = open_memory();
        let id = routine(&db, Kind::Minutes { target: 30, list_id: None }, EVERY_DAY, feb(8));
        for day in [8, 20, 9] {
            start_day(&db, feb(day)).unwrap();
            refresh_today(&db, feb(day)).unwrap();
        }
        let change = |target, weekdays| {
            let old = routines::get(&db, id).unwrap();
            routines::update(&db, &routines::Routine { kind: Kind::Minutes { target, list_id: None }, weekdays, ..old }, feb(9)).unwrap();
        };
        change(60, EVERY_DAY);
        start_day(&db, feb(10)).unwrap();
        assert_eq!(routines::due_on(&db, feb(10)).unwrap()[0].target, 60);
        // 11 February is a Thursday.
        change(60, EVERY_DAY & !0b1000);
        start_day(&db, feb(11)).unwrap();
        assert!(routines::due_on(&db, feb(11)).unwrap().is_empty());
    }

    #[test]
    fn past_days_are_fixed() {
        let db = open_memory();
        let id = routine(&db, Kind::Tick, EVERY_DAY, feb(10));
        routines::set_tick(&db, id, feb(10), true).unwrap();
        refresh_today(&db, feb(10)).unwrap();
        start_day(&db, feb(11)).unwrap();
        routines::delete(&db, id).unwrap();
        refresh_today(&db, feb(11)).unwrap();
        assert_eq!(days(&db, feb(10), feb(11)).unwrap(), [score(10, 1, 1), score(11, 0, 0)]);
    }

    #[test]
    fn late_session_updates_its_own_day() {
        let db = open_memory();
        for _ in 0..2 {
            routine(&db, Kind::Tick, EVERY_DAY, feb(10));
        }
        let study = routine(&db, Kind::Minutes { target: 30, list_id: None }, EVERY_DAY, feb(10));
        routines::set_tick(&db, 1, feb(10), true).unwrap();
        let t = task(&db);
        tasks::set_star(&db, t, true).unwrap();
        assert_eq!(refresh_today(&db, feb(10)).unwrap(), score(10, 1, 4));
        start_day(&db, feb(11)).unwrap();
        session(&db, study, 40, feb(10));
        for _ in 0..2 {
            late_minutes(&db, feb(10)).unwrap();
            assert_eq!(days(&db, feb(10), feb(10)).unwrap(), [score(10, 2, 4)]);
        }
    }

    #[test]
    fn a_new_day_drops_finished_stars_and_old_trash() {
        let db = open_memory();
        let (done, old) = (task(&db), task(&db));
        tasks::set_star(&db, done, true).unwrap();
        tasks::set_done(&db, done, Some(feb(10))).unwrap();
        tasks::delete(&db, old, feb(1) - chrono::Days::new(30)).unwrap();
        routine(&db, Kind::Tick, EVERY_DAY, feb(10));
        start_day(&db, feb(11)).unwrap();
        assert!(!tasks::get(&db, done).unwrap().unwrap().star);
        assert!(tasks::get(&db, old).unwrap().is_none());
        assert_eq!(routines::due_on(&db, feb(11)).unwrap().len(), 1);
    }

    #[test]
    fn totals_of_a_year() {
        let db = open_memory();
        let id = routine(&db, Kind::Tick, EVERY_DAY, feb(10));
        session(&db, id, 90, feb(10));
        session(&db, id, 40, feb(11));
        session(&db, id, 600, Day::from_ymd_opt(2026, 12, 31).unwrap());
        let book = NewBook { title: "b".into(), total: 20, page: 5, per_day: None };
        let b = reading::add_book(&db, &book, feb(11)).unwrap();
        reading::log_pages(&db, b, 15, feb(11)).unwrap();
        assert_eq!(totals(&db, 2027).unwrap(), Totals { focus_hours: 2, pages: 15, books: 1 });
        assert_eq!(totals(&db, 2026).unwrap(), Totals { focus_hours: 10, pages: 0, books: 0 });
    }

    fn scores(all: &[(u32, u32)]) -> Vec<DayScore> {
        all.iter().enumerate().map(|(i, (kept, planned))| DayScore { day: feb(i as u32 + 1), kept: *kept, planned: *planned }).collect()
    }

    #[test]
    fn runs_skip_days_without_a_plan() {
        let days = scores(&[(2, 4), (4, 4), (3, 4), (1, 4), (4, 4), (0, 0), (2, 4)]);
        assert_eq!(runs(&days, feb(8)), (2, 3));
        assert_eq!(runs(&[], feb(8)), (0, 0));
    }

    #[test]
    fn an_unfinished_today_does_not_end_a_run() {
        let days = scores(&[(4, 4), (4, 4), (0, 4)]);
        assert_eq!(runs(&days, feb(3)), (2, 2));
        assert_eq!(runs(&days, feb(4)), (0, 2));
        assert_eq!(runs(&scores(&[(4, 4), (4, 4), (2, 4)]), feb(3)), (3, 3));
    }

    #[test]
    fn how_many_more_make_a_good_day() {
        for planned in 1..30 {
            for kept in 0..=planned {
                let d = DayScore { day: feb(1), kept, planned };
                let more = to_good(&d);
                assert!(band(kept + more, planned) == Some(3), "{kept} of {planned}");
                assert!(more == 0 || band(kept + more - 1, planned) != Some(3), "{kept} of {planned}");
            }
        }
        assert_eq!(to_good(&DayScore { day: feb(1), kept: 0, planned: 0 }), 0);
    }
}
