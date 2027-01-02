use crate::day::{Quarter, week_start};
use crate::db::{Day, Db};
use crate::focus::Source;
use rusqlite::{OptionalExtension, Result, Row, params};
use std::collections::HashMap;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Goal {
    pub id: i64,
    pub title: String,
    pub quarter: Quarter,
    pub book_id: Option<i64>,
    pub done_day: Option<Day>,
    /// One of six, from 0.
    pub color: u8,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WeekGoal {
    pub id: i64,
    pub title: String,
    pub done_day: Option<Day>,
}

const COLUMNS: &str = "SELECT id, title, year, quarter, book_id, done_day, color FROM goal";

fn read(r: &Row) -> Result<Goal> {
    let quarter = Quarter { year: r.get(2)?, q: r.get(3)? };
    Ok(Goal { id: r.get(0)?, title: r.get(1)?, quarter, book_id: r.get(4)?, done_day: r.get(5)?, color: r.get(6)? })
}

/// The goal gets the colour that the fewest open goals have.
pub fn add(db: &Db, title: &str, q: Quarter, book_id: Option<i64>) -> Result<i64> {
    db.conn.execute(
        "WITH c(color) AS (VALUES(0), (1), (2), (3), (4), (5))
         INSERT INTO goal(title, year, quarter, book_id, color) SELECT ?1, ?2, ?3, ?4, color FROM c
         ORDER BY (SELECT COUNT(*) FROM goal WHERE goal.color = c.color AND done_day IS NULL), color LIMIT 1",
        params![title, q.year, q.q, book_id],
    )?;
    Ok(db.conn.last_insert_rowid())
}

pub fn update(db: &Db, id: i64, title: &str, book_id: Option<i64>) -> Result<()> {
    db.conn.execute("UPDATE goal SET title = ?2, book_id = ?3 WHERE id = ?1", params![id, title, book_id])?;
    Ok(())
}

/// The routines that read this book serve the goal, unless they serve another open one.
pub fn link_book(db: &Db, id: i64, book: i64) -> Result<()> {
    db.conn.execute(
        "UPDATE routine SET goal_id = ?1 WHERE book_id = ?2
         AND (goal_id IS NULL OR goal_id IN (SELECT id FROM goal WHERE done_day IS NOT NULL))",
        [id, book],
    )?;
    Ok(())
}

pub fn delete(db: &Db, id: i64) -> Result<()> {
    db.conn.execute("DELETE FROM goal WHERE id = ?1", [id])?;
    Ok(())
}

pub fn set_done(db: &Db, id: i64, day: Option<Day>) -> Result<()> {
    db.conn.execute("UPDATE goal SET done_day = ?2 WHERE id = ?1", params![id, day])?;
    Ok(())
}

pub fn get(db: &Db, id: i64) -> Result<Goal> {
    db.conn.query_row(&format!("{COLUMNS} WHERE id = ?1"), [id], read)
}

pub fn in_quarter(db: &Db, q: Quarter) -> Result<Vec<Goal>> {
    let mut query = db.conn.prepare_cached(&format!("{COLUMNS} WHERE year = ?1 AND quarter = ?2 ORDER BY id"))?;
    query.query_map(params![q.year, q.q], read)?.collect()
}

pub fn all(db: &Db) -> Result<Vec<Goal>> {
    db.conn.prepare_cached(COLUMNS)?.query_map([], read)?.collect()
}

pub fn open_goals(db: &Db) -> Result<Vec<Goal>> {
    let mut query = db.conn.prepare_cached(&format!("{COLUMNS} WHERE done_day IS NULL ORDER BY year, quarter, id"))?;
    query.query_map([], read)?.collect()
}

/// Pages for a goal tied to a book, otherwise finished linked tasks. None means a plain checkbox.
pub fn progress(db: &Db, g: &Goal) -> Result<Option<(u32, u32)>> {
    if let Some(book) = g.book_id {
        let pages = "SELECT page, total FROM book WHERE id = ?1";
        return db.conn.query_row(pages, [book], |r| Ok((r.get(0)?, r.get(1)?))).optional();
    }
    let (done, all) = db.conn.query_row(
        "SELECT COUNT(done_day), COUNT(*) FROM task WHERE goal_id = ?1 AND deleted_day IS NULL",
        [g.id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok((all > 0).then_some((done, all)))
}

/// Focus time that counts for each goal. A goal without any is not in it.
pub fn focus_seconds(db: &Db) -> Result<HashMap<i64, u32>> {
    let sums = "SELECT goal_id, SUM(seconds) FROM session WHERE goal_id IS NOT NULL GROUP BY goal_id";
    db.conn.prepare_cached(sums)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
}

/// The goal a subject serves: that of the routine its focus time fills.
pub fn of_subject(db: &Db, list: i64) -> Result<Option<i64>> {
    let goal = "SELECT goal_id FROM routine WHERE list_id = ?1 AND kind = 'minutes' AND stopped = 0 AND goal_id IS NOT NULL
                ORDER BY id LIMIT 1";
    db.conn.query_row(goal, [list], |r| r.get(0)).optional()
}

/// Gives a task's or routine's past sessions to its first goal. Those that have a goal keep it.
pub fn claim(db: &Db, source: Source, goal: i64) -> Result<()> {
    let (column, id) = match source {
        Source::Task(id) => ("task_id", id),
        Source::Routine(id) => ("routine_id", id),
        Source::Free => return Ok(()),
    };
    db.conn.execute(&format!("UPDATE session SET goal_id = ?2 WHERE {column} = ?1 AND goal_id IS NULL"), [id, goal])?;
    Ok(())
}

/// To the quarter of `today`. A goal for a whole year moves to this year.
pub fn move_to_now(db: &Db, id: i64, today: Day) -> Result<()> {
    let now = Quarter::of(today);
    let q = if get(db, id)?.quarter.q == 0 { 0 } else { now.q };
    db.conn.execute("UPDATE goal SET year = ?2, quarter = ?3 WHERE id = ?1", params![id, now.year, q])?;
    Ok(())
}

/// Unfinished week goals and those finished this week.
pub fn week_goals(db: &Db, today: Day) -> Result<Vec<WeekGoal>> {
    let mut query = db
        .conn
        .prepare_cached("SELECT id, title, done_day FROM week_goal WHERE done_day IS NULL OR done_day >= ?1 ORDER BY id")?;
    let rows = query
        .query_map([week_start(today)], |r| Ok(WeekGoal { id: r.get(0)?, title: r.get(1)?, done_day: r.get(2)? }))?;
    rows.collect()
}

pub fn week_title(db: &Db, id: i64) -> Result<String> {
    db.conn.query_row("SELECT title FROM week_goal WHERE id = ?1", [id], |r| r.get(0))
}

pub fn add_week(db: &Db, title: &str) -> Result<i64> {
    db.conn.execute("INSERT INTO week_goal(title) VALUES(?1)", [title])?;
    Ok(db.conn.last_insert_rowid())
}

pub fn rename_week(db: &Db, id: i64, title: &str) -> Result<()> {
    db.conn.execute("UPDATE week_goal SET title = ?2 WHERE id = ?1", params![id, title])?;
    Ok(())
}

pub fn set_week_done(db: &Db, id: i64, day: Option<Day>) -> Result<()> {
    db.conn.execute("UPDATE week_goal SET done_day = ?2 WHERE id = ?1", params![id, day])?;
    Ok(())
}

pub fn delete_week(db: &Db, id: i64) -> Result<()> {
    db.conn.execute("DELETE FROM week_goal WHERE id = ?1", [id])?;
    Ok(())
}

pub fn wishes(db: &Db) -> Result<Vec<(i64, String)>> {
    let mut query = db.conn.prepare_cached("SELECT id, title FROM wish ORDER BY id")?;
    query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
}

pub fn add_wish(db: &Db, title: &str) -> Result<i64> {
    db.conn.execute("INSERT INTO wish(title) VALUES(?1)", [title])?;
    Ok(db.conn.last_insert_rowid())
}

pub fn rename_wish(db: &Db, id: i64, title: &str) -> Result<()> {
    db.conn.execute("UPDATE wish SET title = ?2 WHERE id = ?1", params![id, title])?;
    Ok(())
}

pub fn delete_wish(db: &Db, id: i64) -> Result<()> {
    db.conn.execute("DELETE FROM wish WHERE id = ?1", [id])?;
    Ok(())
}

/// Turns a wish into a goal of the current quarter.
pub fn promote_wish(db: &Db, id: i64, today: Day) -> Result<Quarter> {
    let title: String = db.conn.query_row("SELECT title FROM wish WHERE id = ?1", [id], |r| r.get(0))?;
    let quarter = Quarter::of(today);
    let tx = db.conn.unchecked_transaction()?;
    add(db, &title, quarter, None)?;
    delete_wish(db, id)?;
    tx.commit()?;
    Ok(quarter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory;
    use crate::focus::{self, Session, Target};
    use crate::reading::{self, NewBook};
    use crate::routines::{self, Kind, Part, Routine};
    use crate::tasks::{self, TaskInput};

    const Q1: Quarter = Quarter { year: 2027, q: 1 };
    const Q4: Quarter = Quarter { year: 2027, q: 4 };

    fn day(m: u32, d: u32) -> Day {
        Day::from_ymd_opt(2027, m, d).unwrap()
    }

    fn goal(db: &Db, id: i64) -> Goal {
        get(db, id).unwrap()
    }

    #[test]
    fn progress_counts_linked_tasks() {
        let db = open_memory();
        let id = add(&db, "Pass the exam", Q1, None).unwrap();
        assert_eq!(progress(&db, &goal(&db, id)).unwrap(), None);
        for n in 1..=6 {
            let t = TaskInput { title: format!("t{n}"), quadrant: 1, list_id: None, due: None, goal_id: Some(id) };
            tasks::add(&db, &t).unwrap();
        }
        for n in [1, 2, 6] {
            tasks::set_done(&db, n, Some(day(2, 11))).unwrap();
        }
        tasks::delete(&db, 6, day(2, 11)).unwrap();
        assert_eq!(progress(&db, &goal(&db, id)).unwrap(), Some((2, 5)));
    }

    #[test]
    fn progress_of_a_book_uses_pages() {
        let db = open_memory();
        let b = NewBook { title: "Walden".into(), total: 604, page: 215, per_day: None };
        let book = reading::add_book(&db, &b, day(2, 11)).unwrap();
        let id = add(&db, "Finish the Walden", Q1, Some(book)).unwrap();
        assert_eq!(progress(&db, &goal(&db, id)).unwrap(), Some((215, 604)));
        reading::delete_book(&db, book, day(2, 11)).unwrap();
        assert_eq!(progress(&db, &goal(&db, id)).unwrap(), None);
    }

    #[test]
    fn a_quarter_holds_any_number_of_goals() {
        let db = open_memory();
        for _ in 0..12 {
            add(&db, "g", Q1, None).unwrap();
        }
        assert_eq!(in_quarter(&db, Q1).unwrap().len(), 12);
        assert!(in_quarter(&db, Q4).unwrap().is_empty());
    }

    #[test]
    fn a_goal_for_the_whole_year() {
        let db = open_memory();
        let year = Quarter { year: 2027, q: 0 };
        let id = add(&db, "Learn to play the piano", year, None).unwrap();
        add(&db, "g", Q1, None).unwrap();
        assert_eq!(in_quarter(&db, year).unwrap().len(), 1, "it is in no quarter");
        assert_eq!(open_goals(&db).unwrap()[0].id, id, "it comes before the quarters");
        assert_eq!((year.first_day(), year.last_day()), (day(1, 1), day(12, 31)));
        move_to_now(&db, id, Day::from_ymd_opt(2028, 5, 1).unwrap()).unwrap();
        assert_eq!(goal(&db, id).quarter, Quarter { year: 2028, q: 0 });
        assert_eq!(goal(&db, id).quarter.label(), "Whole year 2028");
    }

    #[test]
    fn a_new_goal_takes_the_least_used_color() {
        let db = open_memory();
        let ids: Vec<i64> = (0..3).map(|_| add(&db, "g", Q1, None).unwrap()).collect();
        assert_eq!(ids.iter().map(|id| goal(&db, *id).color).collect::<Vec<_>>(), [0, 1, 2]);
        set_done(&db, ids[1], Some(day(2, 11))).unwrap();
        let next = |db: &Db| goal(db, add(db, "g", Q1, None).unwrap()).color;
        assert_eq!([next(&db), next(&db), next(&db), next(&db), next(&db)], [1, 3, 4, 5, 0]);
    }

    fn page_routine(db: &Db, book: i64, goal_id: Option<i64>) -> i64 {
        let kind = Kind::Pages { target: 5, book_id: Some(book) };
        let r = Routine { id: 0, title: "Read".into(), part: Part::Evening, kind, weekdays: 127, goal_id, stopped: false };
        routines::add(db, &r, day(2, 11)).unwrap()
    }

    #[test]
    fn a_goal_for_a_book_links_its_routines() {
        let db = open_memory();
        let b = NewBook { title: "Walden".into(), total: 300, page: 0, per_day: None };
        let book = reading::add_book(&db, &b, day(2, 11)).unwrap();
        let (over, other) = (add(&db, "over", Q1, Some(book)).unwrap(), add(&db, "other", Q1, None).unwrap());
        set_done(&db, over, Some(day(2, 11))).unwrap();
        let ids = [None, Some(over), Some(other)].map(|goal| page_routine(&db, book, goal));
        let new = add(&db, "again", Q4, Some(book)).unwrap();
        link_book(&db, new, book).unwrap();
        assert_eq!(ids.map(|id| routines::get(&db, id).unwrap().goal_id), [Some(new), Some(new), Some(other)]);
        delete(&db, new).unwrap();
        assert_eq!(routines::get(&db, ids[0]).unwrap().goal_id, None, "the routine stays");
    }

    fn focus(db: &Db, source: Source, goal_id: Option<i64>, seconds: u32) {
        let target = Target { source, list_id: None, goal_id, title: "s".into() };
        focus::save(db, &Session { row: None, target, started: 0, ended: 0, seconds, note: String::new() }, day(2, 11)).unwrap();
    }

    #[test]
    fn focus_time_adds_up_per_goal_and_a_first_goal_takes_what_was_before() {
        let db = open_memory();
        let (a, b) = (add(&db, "a", Q1, None).unwrap(), add(&db, "b", Q1, None).unwrap());
        for n in 1..=2 {
            let t = TaskInput { title: format!("t{n}"), quadrant: 1, list_id: None, due: None, goal_id: None };
            tasks::add(&db, &t).unwrap();
        }
        focus(&db, Source::Task(1), None, 60);
        focus(&db, Source::Task(1), Some(b), 100);
        focus(&db, Source::Task(2), None, 1000);
        focus(&db, Source::Free, None, 1000);
        claim(&db, Source::Task(1), a).unwrap();
        assert_eq!(focus_seconds(&db).unwrap(), HashMap::from([(a, 60), (b, 100)]));
        claim(&db, Source::Free, a).unwrap();
        assert_eq!(focus_seconds(&db).unwrap()[&a], 60, "nobody knows what that was for");
    }

    #[test]
    fn a_subject_serves_the_goal_of_its_routine() {
        let db = open_memory();
        let goal = add(&db, "Pass the exam", Q1, None).unwrap();
        let (math, other) = (tasks::add_list(&db, "Math").unwrap(), tasks::add_list(&db, "Physics").unwrap());
        let study = |goal_id, stopped| {
            let kind = Kind::Minutes { target: 60, list_id: Some(math) };
            let r = Routine { id: 0, title: "Study".into(), part: Part::Day, kind, weekdays: 127, goal_id, stopped: false };
            let id = routines::add(&db, &r, day(2, 11)).unwrap();
            db.conn.execute("UPDATE routine SET stopped = ?2 WHERE id = ?1", params![id, stopped]).unwrap();
        };
        study(None, false);
        study(Some(goal), true);
        assert_eq!(of_subject(&db, math).unwrap(), None);
        study(Some(goal), false);
        assert_eq!((of_subject(&db, math).unwrap(), of_subject(&db, other).unwrap()), (Some(goal), None));
    }

    #[test]
    fn a_goal_moves_past_every_quarter_that_is_over() {
        let db = open_memory();
        let id = add(&db, "g", Q1, None).unwrap();
        move_to_now(&db, id, Day::from_ymd_opt(2028, 5, 1).unwrap()).unwrap();
        assert_eq!(goal(&db, id).quarter, Quarter { year: 2028, q: 2 });
    }

    #[test]
    fn open_goals_leaves_out_finished_ones() {
        let db = open_memory();
        let later = add(&db, "later", Q4, None).unwrap();
        let first = add(&db, "first", Q1, None).unwrap();
        let done = add(&db, "done", Q1, None).unwrap();
        set_done(&db, done, Some(day(2, 11))).unwrap();
        assert_eq!(open_goals(&db).unwrap().iter().map(|g| g.id).collect::<Vec<_>>(), [first, later]);
        update(&db, first, "renamed", None).unwrap();
        delete(&db, later).unwrap();
        assert_eq!(open_goals(&db).unwrap()[0].title, "renamed");
    }

    #[test]
    fn week_goals_leave_on_monday() {
        let db = open_memory();
        for n in 1..=5 {
            add_week(&db, &format!("w{n}")).unwrap();
        }
        set_week_done(&db, 1, Some(day(2, 11))).unwrap();
        assert_eq!(week_goals(&db, day(2, 14)).unwrap().len(), 5);
        let monday = week_goals(&db, day(2, 15)).unwrap();
        assert_eq!(monday.iter().map(|w| w.id).collect::<Vec<_>>(), [2, 3, 4, 5]);
        rename_week(&db, 2, "new name").unwrap();
        delete_week(&db, 3).unwrap();
        assert_eq!(week_goals(&db, day(2, 15)).unwrap()[0].title, "new name");
        assert_eq!(week_goals(&db, day(2, 15)).unwrap().len(), 3);
    }

    #[test]
    fn wish_goes_to_the_current_quarter() {
        let db = open_memory();
        let id = add_wish(&db, "Learn to swim").unwrap();
        rename_wish(&db, id, "Swim 1 km").unwrap();
        assert_eq!(promote_wish(&db, id, day(2, 11)).unwrap(), Q1);
        assert_eq!(in_quarter(&db, Q1).unwrap()[0].title, "Swim 1 km");
        assert!(wishes(&db).unwrap().is_empty());
        let other = add_wish(&db, "See the northern lights").unwrap();
        delete_wish(&db, other).unwrap();
        assert!(wishes(&db).unwrap().is_empty());
    }
}
