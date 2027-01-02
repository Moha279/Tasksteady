use crate::day::week_start;
use crate::db::{Day, Db, refused};
use chrono::{Datelike, Days};
use rusqlite::{Result, Row, params};

pub const EVERY_DAY: u8 = 0b111_1111;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Tick,
    Minutes { target: u32, list_id: Option<i64> },
    Pages { target: u32, book_id: Option<i64> },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Morning,
    Day,
    Evening,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Part::Morning => "morning",
            Part::Day => "day",
            Part::Evening => "evening",
        }
    }
}

/// `weekdays` has one bit per day; bit 0 is Monday.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Routine {
    pub id: i64,
    pub title: String,
    pub part: Part,
    pub kind: Kind,
    pub weekdays: u8,
    pub goal_id: Option<i64>,
    pub stopped: bool,
}

impl Routine {
    fn scheduled(&self, day: Day) -> bool {
        !self.stopped && self.weekdays >> day.weekday().num_days_from_monday() & 1 == 1
    }

    /// Kind, target, list and book as the table stores them.
    fn stored(&self) -> (&'static str, u32, Option<i64>, Option<i64>) {
        match self.kind {
            Kind::Tick => ("tick", 1, None, None),
            Kind::Minutes { target, list_id } => ("minutes", target, list_id, None),
            Kind::Pages { target, book_id } => ("pages", target, None, book_id),
        }
    }

    fn check(&self) -> Result<()> {
        if self.weekdays & EVERY_DAY == 0 {
            return Err(refused("a routine needs at least one day"));
        }
        if self.stored().1 == 0 {
            return Err(refused("a routine needs a target above zero"));
        }
        Ok(())
    }
}

/// `Open` is today and not reached yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Kept,
    Missed,
    Open,
    Planned,
    Off,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RoutineToday {
    pub routine: Routine,
    pub amount: u32,
    pub target: u32,
    pub done: bool,
}

/// `marks` runs from Monday to Sunday.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WeekRow {
    pub routine: Routine,
    pub marks: [Mark; 7],
}

const COLUMNS: &str = "r.id, r.title, r.part, r.kind, r.target, r.list_id, r.book_id, r.weekdays, r.stopped, r.goal_id";
const ORDER: &str = "ORDER BY CASE r.part WHEN 'morning' THEN 0 WHEN 'day' THEN 1 ELSE 2 END, r.id";

fn read(r: &Row) -> Result<Routine> {
    let target = r.get(4)?;
    Ok(Routine {
        id: r.get(0)?,
        title: r.get(1)?,
        part: match r.get_ref(2)?.as_str()? {
            "morning" => Part::Morning,
            "day" => Part::Day,
            _ => Part::Evening,
        },
        kind: match r.get_ref(3)?.as_str()? {
            "minutes" => Kind::Minutes { target, list_id: r.get(5)? },
            "pages" => Kind::Pages { target, book_id: r.get(6)? },
            _ => Kind::Tick,
        },
        weekdays: r.get(7)?,
        stopped: r.get(8)?,
        goal_id: r.get(9)?,
    })
}

pub fn add(db: &Db, r: &Routine, today: Day) -> Result<i64> {
    r.check()?;
    let (kind, target, list, book) = r.stored();
    db.conn.execute(
        "INSERT INTO routine(title, part, kind, target, weekdays, list_id, book_id, goal_id) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![r.title, r.part.name(), kind, target, r.weekdays, list, book, r.goal_id],
    )?;
    let id = db.conn.last_insert_rowid();
    ensure_day(db, today)?;
    Ok(id)
}

/// Changes the routine from today on. Past days keep the target they had. Whether it is stopped follows from the
/// book, not from `r.stopped`: with another book or another measure it goes on.
pub fn update(db: &Db, r: &Routine, today: Day) -> Result<()> {
    r.check()?;
    let (kind, target, list, book) = r.stored();
    let tx = db.conn.unchecked_transaction()?;
    // A tick means nothing once the routine is measured in minutes or pages, and the other way round.
    tx.execute(
        "UPDATE routine_day SET amount = 0 WHERE routine_id = ?1 AND day = ?2
         AND (SELECT kind FROM routine WHERE id = ?1) <> ?3",
        params![r.id, today, kind],
    )?;
    tx.execute(
        "UPDATE routine SET title = ?2, part = ?3, kind = ?4, target = ?5, weekdays = ?6, list_id = ?7, book_id = ?8, goal_id = ?9,
             stopped = EXISTS(SELECT 1 FROM book WHERE id = ?8 AND finished_day IS NOT NULL)
         WHERE id = ?1",
        params![r.id, r.title, r.part.name(), kind, target, r.weekdays, list, book, r.goal_id],
    )?;
    let stopped = tx.query_row("SELECT stopped FROM routine WHERE id = ?1", [r.id], |row| row.get(0))?;
    // While it is stopped, today may be the day its book was finished, and that stays done.
    if !stopped {
        if (Routine { stopped, ..r.clone() }).scheduled(today) {
            tx.execute(
                "UPDATE routine_day SET target = ?3 WHERE routine_id = ?1 AND day = ?2",
                params![r.id, today, target],
            )?;
        } else {
            tx.execute("DELETE FROM routine_day WHERE routine_id = ?1 AND day = ?2", params![r.id, today])?;
        }
    }
    ensure_day(db, today)?;
    tx.commit()
}

pub fn delete(db: &Db, id: i64) -> Result<()> {
    db.conn.execute("DELETE FROM routine WHERE id = ?1", [id])?;
    Ok(())
}

pub fn get(db: &Db, id: i64) -> Result<Routine> {
    db.conn.query_row(&format!("SELECT {COLUMNS} FROM routine r WHERE r.id = ?1"), [id], read)
}

/// Adds the missing entries for `day` and brings its minutes and pages up to date.
pub fn ensure_day(db: &Db, day: Day) -> Result<()> {
    db.conn.execute(
        "INSERT OR IGNORE INTO routine_day(routine_id, day, target)
         SELECT id, ?1, target FROM routine WHERE stopped = 0 AND weekdays & ?2",
        params![day, 1 << day.weekday().num_days_from_monday()],
    )?;
    sync_minutes(db, day)?;
    sync_pages(db, day)
}

/// Every routine that belongs to `day`, by part of the day.
pub fn due_on(db: &Db, day: Day) -> Result<Vec<RoutineToday>> {
    let mut query = db.conn.prepare_cached(&format!(
        "SELECT {COLUMNS}, d.amount, d.target FROM routine_day d JOIN routine r ON r.id = d.routine_id WHERE d.day = ?1 {ORDER}"
    ))?;
    let rows = query.query_map([day], |r| {
        let (amount, target) = (r.get(10)?, r.get(11)?);
        Ok(RoutineToday { routine: read(r)?, amount, target, done: amount >= target })
    })?;
    rows.collect()
}

/// The week `today` is in. A stopped routine stays until the week is over.
pub fn week(db: &Db, today: Day) -> Result<Vec<WeekRow>> {
    let monday = week_start(today);
    let mut query = db.conn.prepare_cached(&format!("SELECT {COLUMNS} FROM routine r {ORDER}"))?;
    let routines: Vec<Routine> = query.query_map([], read)?.collect::<Result<_>>()?;
    let mut days = db.conn.prepare_cached(
        "SELECT day, amount >= target FROM routine_day WHERE routine_id = ?1 AND day BETWEEN ?2 AND ?3",
    )?;
    let mut rows = Vec::new();
    for routine in routines {
        let stored: Vec<(Day, bool)> = days
            .query_map(params![routine.id, monday, today], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        if routine.stopped && stored.is_empty() {
            continue;
        }
        let marks = std::array::from_fn(|i| {
            let day = monday + Days::new(i as u64);
            if day > today {
                return if routine.scheduled(day) { Mark::Planned } else { Mark::Off };
            }
            match stored.iter().find(|(d, _)| *d == day) {
                None => Mark::Off,
                Some((_, true)) => Mark::Kept,
                Some(_) if day == today => Mark::Open,
                Some(_) => Mark::Missed,
            }
        });
        rows.push(WeekRow { routine, marks });
    }
    Ok(rows)
}

pub fn set_tick(db: &Db, id: i64, day: Day, on: bool) -> Result<()> {
    db.conn.execute("UPDATE routine_day SET amount = ?3 WHERE routine_id = ?1 AND day = ?2", params![id, day, on])?;
    Ok(())
}

/// Minutes come from that day's sessions on the routine or on its linked list, but not from those on another routine.
pub fn sync_minutes(db: &Db, day: Day) -> Result<()> {
    db.conn.execute(
        "UPDATE routine_day SET amount = (
             SELECT COALESCE(SUM(s.seconds), 0) / 60 FROM session s, routine r
             WHERE r.id = routine_day.routine_id AND s.day = ?1 AND (s.routine_id = r.id OR (s.routine_id IS NULL AND s.list_id = r.list_id)))
         WHERE day = ?1 AND routine_id IN (SELECT id FROM routine WHERE kind = 'minutes')",
        [day],
    )?;
    Ok(())
}

/// Pages come from what was logged for the routine's book that day.
pub(crate) fn sync_pages(db: &Db, day: Day) -> Result<()> {
    db.conn.execute(
        "UPDATE routine_day SET amount = COALESCE((
             SELECT b.pages FROM book_day b, routine r
             WHERE r.id = routine_day.routine_id AND b.book_id = r.book_id AND b.day = ?1), 0)
         WHERE day = ?1 AND routine_id IN (SELECT id FROM routine WHERE kind = 'pages' AND book_id IS NOT NULL)",
        [day],
    )?;
    Ok(())
}

/// Stops the routines of a book that is finished or deleted.
pub(crate) fn stop_for_book(db: &Db, book: i64) -> Result<()> {
    db.conn.execute("UPDATE routine SET stopped = 1 WHERE book_id = ?1", [book])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory;
    use crate::day::Quarter;
    use crate::{focus, goals, tasks};

    /// 8 February 2027 is a Monday.
    fn feb(d: u32) -> Day {
        Day::from_ymd_opt(2027, 2, d).unwrap()
    }

    fn routine(title: &str, part: Part, kind: Kind, weekdays: u8) -> Routine {
        Routine { id: 0, title: title.into(), part, kind, weekdays, goal_id: None, stopped: false }
    }

    fn tick(title: &str, weekdays: u8) -> Routine {
        routine(title, Part::Morning, Kind::Tick, weekdays)
    }

    fn session(db: &Db, source: focus::Source, list_id: Option<i64>, minutes: u32, day: Day) {
        let target = focus::Target { source, list_id, goal_id: None, title: "s".into() };
        focus::save(db, &focus::Session { row: None, target, started: 0, ended: 0, seconds: minutes * 60, note: String::new() }, day).unwrap();
    }

    #[test]
    fn weekday_routine_is_off_at_weekend() {
        let db = open_memory();
        add(&db, &tick("Study", 0b0011111), feb(8)).unwrap();
        ensure_day(&db, feb(13)).unwrap();
        assert!(due_on(&db, feb(13)).unwrap().is_empty());
        assert_eq!(week(&db, feb(13)).unwrap()[0].marks[5], Mark::Off);
    }

    #[test]
    fn a_routine_keeps_its_goal() {
        let db = open_memory();
        let goal = goals::add(&db, "Run a half marathon", Quarter { year: 2027, q: 1 }, None).unwrap();
        let id = add(&db, &Routine { goal_id: Some(goal), ..tick("Exercise", EVERY_DAY) }, feb(8)).unwrap();
        assert_eq!(get(&db, id).unwrap().goal_id, Some(goal));
        assert_eq!(due_on(&db, feb(8)).unwrap()[0].routine.goal_id, Some(goal));
        update(&db, &Routine { goal_id: None, ..get(&db, id).unwrap() }, feb(8)).unwrap();
        assert_eq!(get(&db, id).unwrap().goal_id, None);
    }

    #[test]
    fn week_marks() {
        let db = open_memory();
        let id = add(&db, &tick("Exercise", 0b0101011), feb(8)).unwrap();
        set_tick(&db, id, feb(8), true).unwrap();
        for d in 9..=11 {
            ensure_day(&db, feb(d)).unwrap();
        }
        use Mark::*;
        assert_eq!(week(&db, feb(11)).unwrap()[0].marks, [Kept, Missed, Off, Open, Off, Planned, Off]);
        set_tick(&db, id, feb(11), true).unwrap();
        assert_eq!(week(&db, feb(11)).unwrap()[0].marks[3], Kept);
        set_tick(&db, id, feb(11), false).unwrap();
        assert_eq!(week(&db, feb(11)).unwrap()[0].marks[3], Open);
    }

    #[test]
    fn new_routine_has_no_missed_days() {
        let db = open_memory();
        add(&db, &tick("Exercise", EVERY_DAY), feb(11)).unwrap();
        use Mark::*;
        assert_eq!(week(&db, feb(11)).unwrap()[0].marks, [Off, Off, Off, Open, Planned, Planned, Planned]);
    }

    #[test]
    fn grouped_by_part() {
        let db = open_memory();
        for (title, part) in [("e", Part::Evening), ("m", Part::Morning), ("d", Part::Day), ("m2", Part::Morning)] {
            add(&db, &routine(title, part, Kind::Tick, EVERY_DAY), feb(11)).unwrap();
        }
        let names: Vec<String> = due_on(&db, feb(11)).unwrap().into_iter().map(|r| r.routine.title).collect();
        assert_eq!(names, ["m", "m2", "d", "e"]);
        let names: Vec<String> = week(&db, feb(11)).unwrap().into_iter().map(|r| r.routine.title).collect();
        assert_eq!(names, ["m", "m2", "d", "e"]);
    }

    #[test]
    fn routine_without_days_is_refused() {
        let db = open_memory();
        assert!(add(&db, &tick("Never", 0), feb(11)).is_err());
        let id = add(&db, &tick("Daily", EVERY_DAY), feb(11)).unwrap();
        assert!(update(&db, &Routine { id, ..tick("Never", 0) }, feb(11)).is_err());
    }

    #[test]
    fn changing_target_keeps_past_days() {
        let db = open_memory();
        let minutes = |target| routine("Study", Part::Day, Kind::Minutes { target, list_id: None }, EVERY_DAY);
        let id = add(&db, &minutes(40), feb(10)).unwrap();
        session(&db, focus::Source::Routine(id), None, 40, feb(10));
        sync_minutes(&db, feb(10)).unwrap();
        ensure_day(&db, feb(11)).unwrap();
        update(&db, &Routine { id, ..minutes(120) }, feb(11)).unwrap();
        assert_eq!(week(&db, feb(11)).unwrap()[0].marks[2], Mark::Kept);
        assert_eq!(due_on(&db, feb(11)).unwrap()[0].target, 120);
        assert_eq!(due_on(&db, feb(10)).unwrap()[0].target, 40);
    }

    #[test]
    fn changing_days_changes_today() {
        let db = open_memory();
        let id = add(&db, &tick("Exercise", EVERY_DAY), feb(11)).unwrap();
        update(&db, &Routine { id, ..tick("Exercise", 0b0000001) }, feb(11)).unwrap();
        assert!(due_on(&db, feb(11)).unwrap().is_empty());
        update(&db, &Routine { id, ..tick("Exercise", 0b0001000) }, feb(11)).unwrap();
        assert_eq!(due_on(&db, feb(11)).unwrap().len(), 1);
    }

    #[test]
    fn minutes_from_routine_and_linked_list() {
        let db = open_memory();
        let study = tasks::add_list(&db, "Study").unwrap();
        let other = tasks::add_list(&db, "Other").unwrap();
        let kind = Kind::Minutes { target: 120, list_id: Some(study) };
        let id = add(&db, &routine("Study", Part::Day, kind, EVERY_DAY), feb(11)).unwrap();
        session(&db, focus::Source::Routine(id), None, 40, feb(11));
        session(&db, focus::Source::Free, Some(study), 30, feb(11));
        session(&db, focus::Source::Free, Some(other), 25, feb(11));
        session(&db, focus::Source::Routine(id), None, 15, feb(10));
        for _ in 0..2 {
            sync_minutes(&db, feb(11)).unwrap();
            let r = &due_on(&db, feb(11)).unwrap()[0];
            assert_eq!((r.amount, r.done), (70, false));
        }
        session(&db, focus::Source::Routine(id), None, 50, feb(11));
        sync_minutes(&db, feb(11)).unwrap();
        assert!(due_on(&db, feb(11)).unwrap()[0].done);
    }

    #[test]
    fn deleting_a_routine_removes_it() {
        let db = open_memory();
        let id = add(&db, &tick("Exercise", EVERY_DAY), feb(11)).unwrap();
        delete(&db, id).unwrap();
        assert!(due_on(&db, feb(11)).unwrap().is_empty() && week(&db, feb(11)).unwrap().is_empty());
    }
}
