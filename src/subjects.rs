//! How long the user focused, in total and per subject. A subject is one of the user's own lists.

use crate::db::{Day, Db};
use crate::tasks;
use chrono::Days;
use rusqlite::{Result, params};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Subject {
    pub id: i64,
    pub name: String,
    pub time: Time,
}

/// Minutes today and since the beginning, and the number of days with any.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Time {
    pub today: u32,
    pub total: u32,
    pub days: u32,
}

/// `list` is None for all sessions, also those without a subject.
pub fn time(db: &Db, list: Option<i64>, today: Day) -> Result<Time> {
    db.conn
        .prepare_cached(
            "SELECT COALESCE(SUM(CASE WHEN day = ?2 THEN seconds END), 0) / 60, COALESCE(SUM(seconds), 0) / 60, COUNT(DISTINCT day)
             FROM session WHERE ?1 IS NULL OR list_id = ?1",
        )?
        .query_row(params![list, today], |r| Ok(Time { today: r.get(0)?, total: r.get(1)?, days: r.get(2)? }))
}

pub fn subjects(db: &Db, today: Day) -> Result<Vec<Subject>> {
    let lists = tasks::lists(db)?;
    lists.into_iter().map(|(id, name)| Ok(Subject { id, name, time: time(db, Some(id), today)? })).collect()
}

/// Minutes on each day of the week that begins on `monday`.
pub fn week(db: &Db, list: Option<i64>, monday: Day) -> Result<[u32; 7]> {
    let mut query = db.conn.prepare_cached(
        "SELECT COALESCE(SUM(seconds), 0) / 60 FROM session WHERE day = ?2 AND (?1 IS NULL OR list_id = ?1)",
    )?;
    let mut minutes = [0; 7];
    for (i, day) in minutes.iter_mut().enumerate() {
        *day = query.query_row(params![list, monday + Days::new(i as u64)], |r| r.get(0))?;
    }
    Ok(minutes)
}

/// The minutes of several days together. The days of `week` add up to less, because each leaves out its last seconds.
pub fn minutes_between(db: &Db, list: Option<i64>, from: Day, to: Day) -> Result<u32> {
    db.conn.query_row(
        "SELECT COALESCE(SUM(seconds), 0) / 60 FROM session WHERE day BETWEEN ?2 AND ?3 AND (?1 IS NULL OR list_id = ?1)",
        params![list, from, to],
        |r| r.get(0),
    )
}

/// The first day with a session.
pub fn first_day(db: &Db) -> Result<Option<Day>> {
    db.conn.query_row("SELECT MIN(day) FROM session", [], |r| r.get(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory;
    use crate::focus::{self, Session, Source, Target};
    use crate::routines::{self, EVERY_DAY, Kind, Part, Routine};

    /// 8 February 2027 is a Monday.
    fn feb(d: u32) -> Day {
        Day::from_ymd_opt(2027, 2, d).unwrap()
    }

    fn focused(db: &Db, source: Source, list_id: Option<i64>, minutes: u32, day: Day) -> i64 {
        let target = Target { source, list_id, goal_id: None, title: "any".into() };
        focus::save(db, &Session { row: None, target, started: 0, ended: 0, seconds: minutes * 60, note: String::new() }, day).unwrap()
    }

    fn study(db: &Db, title: &str, list_id: Option<i64>) -> i64 {
        let kind = Kind::Minutes { target: 60, list_id };
        let r = Routine { id: 0, title: title.into(), part: Part::Day, kind, weekdays: EVERY_DAY, goal_id: None, stopped: false };
        routines::add(db, &r, feb(11)).unwrap()
    }

    fn amounts(db: &Db) -> Vec<(String, u32, bool)> {
        routines::ensure_day(db, feb(11)).unwrap();
        let due = routines::due_on(db, feb(11)).unwrap();
        due.into_iter().map(|r| (r.routine.title, r.amount, r.done)).collect()
    }

    #[test]
    fn plain_sessions_count_in_the_total_only() {
        let db = open_memory();
        let math = tasks::add_list(&db, "Math").unwrap();
        tasks::add_list(&db, "Physics").unwrap();
        focused(&db, Source::Free, None, 25, feb(11));
        focused(&db, Source::Free, Some(math), 40, feb(11));
        focused(&db, Source::Free, Some(math), 30, feb(9));
        let all = subjects(&db, feb(11)).unwrap();
        assert_eq!((all[0].name.as_str(), all[0].time), ("Math", Time { today: 40, total: 70, days: 2 }));
        assert_eq!((all[1].name.as_str(), all[1].time), ("Physics", Time::default()));
        assert_eq!(time(&db, None, feb(11)).unwrap(), Time { today: 65, total: 95, days: 2 });
        assert_eq!(week(&db, Some(math), feb(8)).unwrap(), [0, 30, 0, 40, 0, 0, 0]);
        assert_eq!(week(&db, None, feb(8)).unwrap(), [0, 30, 0, 65, 0, 0, 0]);
        assert_eq!(minutes_between(&db, None, feb(1), feb(10)).unwrap(), 30);
        assert_eq!(minutes_between(&db, Some(math), feb(8), feb(14)).unwrap(), 70);
        assert_eq!(first_day(&db).unwrap(), Some(feb(9)));
        assert_eq!(first_day(&open_memory()).unwrap(), None);
    }

    #[test]
    fn a_subject_a_task_and_a_routine_all_reach_the_routine() {
        let db = open_memory();
        let math = tasks::add_list(&db, "Math").unwrap();
        let task = tasks::TaskInput { title: "Sheet 4".into(), quadrant: 1, list_id: Some(math), due: None, goal_id: None };
        let task = tasks::add(&db, &task).unwrap();
        let routine = study(&db, "Study math", Some(math));
        focused(&db, Source::Free, Some(math), 20, feb(11));
        focused(&db, Source::Task(task), Some(math), 15, feb(11));
        focused(&db, Source::Free, None, 50, feb(11));
        assert_eq!(amounts(&db), [("Study math".to_string(), 35, false)]);
        focused(&db, Source::Routine(routine), Some(math), 25, feb(11));
        assert_eq!(amounts(&db), [("Study math".to_string(), 60, true)], "it ticks itself at its target");
        assert_eq!(time(&db, Some(math), feb(11)).unwrap().today, 60);
    }

    #[test]
    fn a_routine_session_counts_for_no_other_routine() {
        let db = open_memory();
        let math = tasks::add_list(&db, "Math").unwrap();
        let repeat = study(&db, "Repeat", Some(math));
        study(&db, "Study", Some(math));
        focused(&db, Source::Routine(repeat), Some(math), 25, feb(11));
        assert_eq!(amounts(&db), [("Repeat".to_string(), 25, false), ("Study".to_string(), 0, false)]);
    }

    #[test]
    fn a_session_given_to_something_else_takes_its_minutes_along() {
        let db = open_memory();
        let math = tasks::add_list(&db, "Math").unwrap();
        study(&db, "Study math", Some(math));
        let row = focused(&db, Source::Free, Some(math), 70, feb(11));
        assert!(amounts(&db)[0].2);
        focus::assign(&db, row, &Target::plain()).unwrap();
        assert_eq!(amounts(&db)[0].1, 0);
        assert_eq!(time(&db, None, feb(11)).unwrap().total, 70);
    }
}
