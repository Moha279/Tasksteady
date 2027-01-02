//! Looking back at a week: what was done, which goals moved, and what the user noted. A week is named by its Monday.

use crate::day::{Quarter, week_start};
use crate::db::{Day, Db};
use crate::goals::{self, Goal, WeekGoal};
use crate::score;
use chrono::Days;
use rusqlite::{OptionalExtension, Result, params};

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Week {
    pub good: u32,
    pub minutes: u32,
    pub tasks: u32,
    pub pages: u32,
}

/// What moved a goal in one week. `routines` counts each day on which one reached its target.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Progress {
    pub goal: Goal,
    pub tasks: u32,
    pub routines: u32,
    pub pages: u32,
    pub minutes: u32,
    pub reached: bool,
}

fn sunday(monday: Day) -> Day {
    monday + Days::new(6)
}

pub fn week(db: &Db, monday: Day) -> Result<Week> {
    let good = score::days(db, monday, sunday(monday))?.iter().filter(|d| score::band(d.kept, d.planned) == Some(3)).count() as u32;
    db.conn.query_row(
        "SELECT (SELECT COALESCE(SUM(seconds), 0) / 60 FROM session WHERE day BETWEEN ?1 AND ?2),
                (SELECT COUNT(*) FROM task WHERE done_day BETWEEN ?1 AND ?2 AND deleted_day IS NULL),
                (SELECT COALESCE(SUM(pages), 0) FROM book_day WHERE day BETWEEN ?1 AND ?2)",
        [monday, sunday(monday)],
        |r| Ok(Week { good, minutes: r.get(0)?, tasks: r.get(1)?, pages: r.get(2)? }),
    )
}

/// The goals that moved in this week or were reached in it. Links are read as they are now.
pub fn progress(db: &Db, monday: Day) -> Result<Vec<Progress>> {
    let mut query = db.conn.prepare_cached(
        "SELECT (SELECT COUNT(*) FROM task WHERE goal_id = ?1 AND done_day BETWEEN ?2 AND ?3 AND deleted_day IS NULL),
                (SELECT COUNT(*) FROM routine_day d JOIN routine r ON r.id = d.routine_id
                 WHERE r.goal_id = ?1 AND d.day BETWEEN ?2 AND ?3 AND d.amount >= d.target),
                (SELECT COALESCE(SUM(pages), 0) FROM book_day WHERE book_id = ?4 AND day BETWEEN ?2 AND ?3),
                (SELECT COALESCE(SUM(seconds), 0) / 60 FROM session WHERE goal_id = ?1 AND day BETWEEN ?2 AND ?3)",
    )?;
    let mut all = Vec::new();
    for goal in goals::all(db)? {
        let reached = goal.done_day.is_some_and(|d| (monday..=sunday(monday)).contains(&d));
        let [tasks, routines, pages, minutes] = query
            .query_row(params![goal.id, monday, sunday(monday), goal.book_id], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))?;
        if reached || tasks + routines + pages + minutes > 0 {
            all.push(Progress { goal, tasks, routines, pages, minutes, reached });
        }
    }
    Ok(all)
}

/// The open goals of this quarter and this year that have not moved in this week.
pub fn still(db: &Db, today: Day) -> Result<Vec<Goal>> {
    let moved = progress(db, week_start(today))?;
    let quarter = Quarter::of(today);
    let mut open = goals::in_quarter(db, quarter)?;
    open.extend(goals::in_quarter(db, Quarter { q: 0, ..quarter })?);
    open.retain(|g| g.done_day.is_none() && moved.iter().all(|p| p.goal.id != g.id));
    Ok(open)
}

/// What worked, and what to change.
pub fn notes(db: &Db, monday: Day) -> Result<(String, String)> {
    let row = db.conn.query_row("SELECT worked, change FROM review WHERE week = ?1", [monday], |r| Ok((r.get(0)?, r.get(1)?)));
    Ok(row.optional()?.unwrap_or_default())
}

pub fn set_notes(db: &Db, monday: Day, worked: &str, change: &str) -> Result<()> {
    if worked.trim().is_empty() && change.trim().is_empty() {
        db.conn.execute("DELETE FROM review WHERE week = ?1", [monday])?;
        return Ok(());
    }
    // Pasted text brings Windows line ends.
    db.conn.execute(
        "INSERT INTO review(week, worked, change) VALUES(?1, ?2, ?3)
         ON CONFLICT DO UPDATE SET worked = excluded.worked, change = excluded.change",
        params![monday, worked.replace('\r', ""), change.replace('\r', "")],
    )?;
    Ok(())
}

/// The weekly goals that were reached in this week.
pub fn reached(db: &Db, monday: Day) -> Result<Vec<WeekGoal>> {
    let mut query =
        db.conn.prepare_cached("SELECT id, title, done_day FROM week_goal WHERE done_day BETWEEN ?1 AND ?2 ORDER BY id")?;
    let rows = query
        .query_map([monday, sunday(monday)], |r| Ok(WeekGoal { id: r.get(0)?, title: r.get(1)?, done_day: r.get(2)? }))?;
    rows.collect()
}

/// The week of the first stored day.
pub fn first_week(db: &Db) -> Result<Option<Day>> {
    let first: Option<Day> = db.conn.query_row("SELECT MIN(day) FROM day", [], |r| r.get(0))?;
    Ok(first.map(week_start))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory;
    use crate::focus::{self, Session, Source, Target};
    use crate::reading::{self, NewBook};
    use crate::routines::{self, EVERY_DAY, Kind, Part, Routine};
    use crate::tasks::{self, TaskInput};

    /// 8 February 2027 is a Monday.
    fn feb(d: u32) -> Day {
        Day::from_ymd_opt(2027, 2, d).unwrap()
    }

    const Q1: Quarter = Quarter { year: 2027, q: 1 };

    fn done_task(db: &Db, goal_id: Option<i64>, day: Day) -> i64 {
        let id = tasks::add(db, &TaskInput { title: "t".into(), quadrant: 2, list_id: None, due: None, goal_id }).unwrap();
        tasks::set_done(db, id, Some(day)).unwrap();
        id
    }

    fn focused(db: &Db, goal_id: Option<i64>, minutes: u32, day: Day) {
        let target = Target { source: Source::Free, list_id: None, goal_id, title: "s".into() };
        focus::save(db, &Session { row: None, target, started: 0, ended: 0, seconds: minutes * 60, note: String::new() }, day).unwrap();
    }

    /// The numbers of each goal that moved: tasks, routines, pages, minutes, reached.
    fn moved(db: &Db, monday: Day) -> Vec<(String, [u32; 4], bool)> {
        progress(db, monday).unwrap().into_iter().map(|p| (p.goal.title, [p.tasks, p.routines, p.pages, p.minutes], p.reached)).collect()
    }

    #[test]
    fn a_week_adds_up() {
        let db = open_memory();
        for (d, kept, planned) in [(7, 1, 1), (8, 4, 5), (9, 79, 100), (10, 0, 0), (14, 1, 1), (15, 1, 1)] {
            db.conn.execute("INSERT INTO day(day, kept, planned) VALUES(?1, ?2, ?3)", params![feb(d), kept, planned]).unwrap();
        }
        [7, 8, 14, 15].into_iter().for_each(|d| _ = done_task(&db, None, feb(d)));
        let trashed = done_task(&db, None, feb(9));
        tasks::delete(&db, trashed, feb(9)).unwrap();
        [7, 9, 14, 15].into_iter().for_each(|d| focused(&db, None, 25, feb(d)));
        let book = NewBook { title: "Walden".into(), total: 300, page: 0, per_day: None };
        let book = reading::add_book(&db, &book, feb(7)).unwrap();
        for (d, pages) in [(7, 3), (8, 5), (14, 7), (15, 9)] {
            reading::log_pages(&db, book, pages, feb(d)).unwrap();
        }
        let expected = Week { good: 2, minutes: 50, tasks: 2, pages: 12 };
        assert_eq!(week(&db, feb(8)).unwrap(), expected);
        reading::delete_book(&db, book, feb(15)).unwrap();
        assert_eq!(week(&db, feb(8)).unwrap(), expected, "the pages were read all the same");
        assert_eq!(week(&db, feb(22)).unwrap(), Week::default());
        assert_eq!(first_week(&db).unwrap(), Some(feb(1)));
        assert_eq!(first_week(&open_memory()).unwrap(), None);
    }

    #[test]
    fn a_goal_moves_by_tasks_routines_pages_and_focus() {
        let db = open_memory();
        let book = NewBook { title: "Walden".into(), total: 300, page: 0, per_day: None };
        let book = reading::add_book(&db, &book, feb(8)).unwrap();
        let add = |title: &str, book| goals::add(&db, title, Q1, book).unwrap();
        let (exam, walden, reached) = (add("Pass the exam", None), add("Finish Walden", Some(book)), add("Learn to swim", None));
        add("Run a half marathon", None);
        let routine = |kind| {
            let r = Routine { id: 0, title: "r".into(), part: Part::Day, kind, weekdays: EVERY_DAY, goal_id: Some(exam), stopped: false };
            routines::add(&db, &r, feb(8)).unwrap()
        };
        let (tick, minutes) = (routine(Kind::Tick), routine(Kind::Minutes { target: 60, list_id: None }));
        for d in [8, 9, 10] {
            routines::ensure_day(&db, feb(d)).unwrap();
        }
        routines::set_tick(&db, tick, feb(8), true).unwrap();
        routines::set_tick(&db, tick, feb(9), true).unwrap();
        db.conn.execute("UPDATE routine_day SET amount = 59 WHERE routine_id = ?1", [minutes]).unwrap();
        done_task(&db, Some(exam), feb(14));
        done_task(&db, Some(exam), feb(15));
        let trashed = done_task(&db, Some(exam), feb(9));
        tasks::delete(&db, trashed, feb(9)).unwrap();
        focused(&db, Some(exam), 200, feb(10));
        focused(&db, Some(exam), 60, feb(11));
        reading::log_pages(&db, book, 38, feb(12)).unwrap();
        goals::set_done(&db, reached, Some(feb(13))).unwrap();
        assert_eq!(
            moved(&db, feb(8)),
            [
                ("Pass the exam".into(), [1, 2, 0, 260], false),
                ("Finish Walden".into(), [0, 0, 38, 0], false),
                ("Learn to swim".into(), [0, 0, 0, 0], true),
            ]
        );
        assert_eq!(moved(&db, feb(15)), [("Pass the exam".into(), [1, 0, 0, 0], false)]);
        goals::delete(&db, exam).unwrap();
        reading::delete_book(&db, book, feb(12)).unwrap();
        assert_eq!(moved(&db, feb(8)), [("Learn to swim".into(), [0; 4], true)], "what is deleted is no error");
        assert_eq!(goals::get(&db, walden).unwrap().book_id, None);
    }

    #[test]
    fn goals_without_progress() {
        let db = open_memory();
        let add = |title: &str, year, q| goals::add(&db, title, Quarter { year, q }, None).unwrap();
        let (moves, reached) = (add("Pass the exam", 2027, 1), add("Learn to swim", 2027, 1));
        for (title, year, q) in [("Run a half marathon", 2027, 1), ("Read 12 books", 2027, 0), ("Sail", 2027, 2), ("Dance", 2026, 0)] {
            add(title, year, q);
        }
        done_task(&db, Some(moves), feb(8));
        goals::set_done(&db, reached, Some(feb(1))).unwrap();
        let titles = |today| still(&db, today).unwrap().into_iter().map(|g| g.title).collect::<Vec<_>>();
        assert_eq!(titles(feb(11)), ["Run a half marathon", "Read 12 books"]);
        assert_eq!(titles(feb(15)), ["Pass the exam", "Run a half marathon", "Read 12 books"], "a new week starts from nothing");
    }

    #[test]
    fn notes_belong_to_their_week() {
        let db = open_memory();
        let both = |d| notes(&db, feb(d)).unwrap();
        let rows = || db.conn.query_row("SELECT COUNT(*) FROM review", [], |r| r.get::<_, u32>(0)).unwrap();
        set_notes(&db, feb(1), "Mornings\r\nwork", "").unwrap();
        set_notes(&db, feb(8), "", "Sleep more").unwrap();
        assert_eq!((both(1), both(8)), (("Mornings\nwork".into(), String::new()), (String::new(), "Sleep more".into())));
        set_notes(&db, feb(8), "", "Sleep").unwrap();
        assert_eq!((both(8).1, rows()), ("Sleep".into(), 2));
        set_notes(&db, feb(8), " ", "\n").unwrap();
        assert_eq!((both(8), rows()), ((String::new(), String::new()), 1));
    }

    #[test]
    fn weekly_goals_stay_in_the_week_they_were_reached() {
        let db = open_memory();
        for (title, day) in [("Call home", Some(feb(7))), ("Run twice", Some(feb(14))), ("Sort notes", None)] {
            let id = goals::add_week(&db, title).unwrap();
            goals::set_week_done(&db, id, day).unwrap();
        }
        let titles = |d| reached(&db, feb(d)).unwrap().into_iter().map(|g| g.title).collect::<Vec<_>>();
        assert_eq!((titles(1), titles(8), titles(15)), (vec!["Call home".to_string()], vec!["Run twice".into()], vec![]));
    }
}
