use crate::db::{Day, Db};
use crate::goals;
use chrono::Days;
use rusqlite::{OptionalExtension, Params, Result, Row, params};
use std::collections::HashSet;

pub const DONE_LIMIT: usize = 500;
/// A short list is easier to choose from.
const SUGGESTIONS: usize = 5;
const TRASH_DAYS: u64 = 30;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub quadrant: u8,
    /// None means Inbox.
    pub list_id: Option<i64>,
    pub due: Option<Day>,
    pub goal_id: Option<i64>,
    pub star: bool,
    pub done_day: Option<Day>,
    pub deleted_day: Option<Day>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TaskInput {
    pub title: String,
    pub quadrant: u8,
    pub list_id: Option<i64>,
    pub due: Option<Day>,
    pub goal_id: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListRef {
    Inbox,
    Next7,
    Own(i64),
    Done,
    Trash,
}

/// Trims and turns line breaks into spaces. None if nothing is left.
pub fn clean_title(s: &str) -> Option<String> {
    let title = s.trim().replace("\r\n", " ").replace(char::is_control, " ");
    (!title.trim().is_empty()).then_some(title)
}

/// Splits "Call the bank !1" into title and quadrant. Without a mark it is quadrant 4.
pub fn parse_quick(s: &str) -> Option<(String, u8)> {
    let s = clean_title(s)?;
    for (mark, quadrant) in [("!1", 1), ("!2", 2), ("!3", 3), ("!4", 4)] {
        if let Some(rest) = s.strip_suffix(mark)
            && (rest.is_empty() || rest.ends_with(char::is_whitespace))
        {
            return clean_title(rest).map(|title| (title, quadrant));
        }
    }
    Some((s, 4))
}

const COLUMNS: &str = "SELECT id, title, quadrant, list_id, due, goal_id, star, done_day, deleted_day FROM task WHERE ";
const ORDER: &str = " ORDER BY quadrant, star DESC, due IS NULL, due, id";

fn read(r: &Row) -> Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        title: r.get(1)?,
        quadrant: r.get(2)?,
        list_id: r.get(3)?,
        due: r.get(4)?,
        goal_id: r.get(5)?,
        star: r.get(6)?,
        done_day: r.get(7)?,
        deleted_day: r.get(8)?,
    })
}

fn select(db: &Db, condition: &str, order: &str, params: impl Params) -> Result<Vec<Task>> {
    db.conn.prepare_cached(&format!("{COLUMNS}{condition}{order}"))?.query_map(params, read)?.collect()
}

pub fn add(db: &Db, t: &TaskInput) -> Result<i64> {
    db.conn.execute(
        "INSERT INTO task(title, quadrant, list_id, due, goal_id) VALUES(?1, ?2, ?3, ?4, ?5)",
        params![t.title, t.quadrant, t.list_id, t.due, t.goal_id],
    )?;
    Ok(db.conn.last_insert_rowid())
}

pub fn update(db: &Db, id: i64, t: &TaskInput) -> Result<()> {
    db.conn.execute(
        "UPDATE task SET title = ?2, quadrant = ?3, list_id = ?4, due = ?5, goal_id = ?6 WHERE id = ?1",
        params![id, t.title, t.quadrant, t.list_id, t.due, t.goal_id],
    )?;
    Ok(())
}

pub fn get(db: &Db, id: i64) -> Result<Option<Task>> {
    db.conn.query_row(&format!("{COLUMNS}id = ?1"), [id], read).optional()
}

pub fn set_done(db: &Db, id: i64, day: Option<Day>) -> Result<()> {
    db.conn.execute("UPDATE task SET done_day = ?2 WHERE id = ?1", params![id, day])?;
    Ok(())
}

pub fn set_quadrant(db: &Db, id: i64, q: u8) -> Result<()> {
    db.conn.execute("UPDATE task SET quadrant = ?2 WHERE id = ?1", params![id, q])?;
    Ok(())
}

pub fn set_due(db: &Db, id: i64, due: Option<Day>) -> Result<()> {
    db.conn.execute("UPDATE task SET due = ?2 WHERE id = ?1", params![id, due])?;
    Ok(())
}

/// A star puts the task into the plan of today.
pub fn set_star(db: &Db, id: i64, on: bool) -> Result<()> {
    db.conn.execute("UPDATE task SET star = ?2 WHERE id = ?1", params![id, on])?;
    Ok(())
}

/// Starred tasks that are open or were finished on `today`.
pub fn starred(db: &Db, today: Day) -> Result<Vec<Task>> {
    select(db, "star = 1 AND deleted_day IS NULL AND (done_day IS NULL OR done_day = ?1)", ORDER, [today])
}

/// Finished tasks lose their star when the day ends.
pub fn drop_finished_stars(db: &Db, today: Day) -> Result<()> {
    db.conn.execute("UPDATE task SET star = 0 WHERE star = 1 AND done_day < ?1", [today])?;
    Ok(())
}

/// Moves a task to the trash.
pub fn delete(db: &Db, id: i64, today: Day) -> Result<()> {
    db.conn.execute("UPDATE task SET deleted_day = ?2, star = 0 WHERE id = ?1", params![id, today])?;
    Ok(())
}

pub fn restore(db: &Db, id: i64) -> Result<()> {
    db.conn.execute("UPDATE task SET deleted_day = NULL WHERE id = ?1", [id])?;
    Ok(())
}

/// Removes tasks for good after 30 days in the trash.
pub fn purge_trash(db: &Db, today: Day) -> Result<usize> {
    db.conn.execute("DELETE FROM task WHERE deleted_day < ?1", [today - Days::new(TRASH_DAYS)])
}

pub fn in_list(db: &Db, l: &ListRef, today: Day) -> Result<Vec<Task>> {
    match l {
        ListRef::Inbox => select(db, "list_id IS NULL AND done_day IS NULL AND deleted_day IS NULL", ORDER, []),
        ListRef::Own(id) => select(db, "list_id = ?1 AND done_day IS NULL AND deleted_day IS NULL", ORDER, [id]),
        ListRef::Next7 => {
            select(db, "due <= ?1 AND done_day IS NULL AND deleted_day IS NULL", ORDER, [today + Days::new(6)])
        }
        ListRef::Done => {
            // shortcut: cap at 500 done rows to keep memory within the 25 MB budget; paginate or raise if older history is needed.
            select(db, "done_day IS NOT NULL AND deleted_day IS NULL", &format!(" ORDER BY done_day DESC, id DESC LIMIT {DONE_LIMIT}"), [])
        }
        ListRef::Trash => select(db, "deleted_day IS NOT NULL", " ORDER BY deleted_day DESC, id DESC", []),
    }
}

/// Every open task, by quadrant.
pub fn matrix(db: &Db) -> Result<[Vec<Task>; 4]> {
    let mut boxes: [Vec<Task>; 4] = Default::default();
    for t in select(db, "done_day IS NULL AND deleted_day IS NULL", ORDER, [])? {
        boxes[t.quadrant as usize - 1].push(t);
    }
    Ok(boxes)
}

/// Open tasks that are starred, due today or overdue.
pub fn pinned_today(db: &Db, today: Day) -> Result<Vec<Task>> {
    select(db, "(star = 1 OR due <= ?1) AND done_day IS NULL AND deleted_day IS NULL", ORDER, [today])
}

/// Open tasks that are late or due today and not in the plan of today, the oldest first.
pub fn due(db: &Db, today: Day) -> Result<Vec<Task>> {
    select(db, "due <= ?1 AND star = 0 AND done_day IS NULL AND deleted_day IS NULL", " ORDER BY due, quadrant, id", [today])
}

/// Why a task is suggested for today.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Why {
    Late,
    Today,
    /// The next step of a goal, by its title.
    Next(String),
    Open,
}

/// A few open tasks to choose from for today, the most pressing first.
pub fn suggestions(db: &Db, today: Day) -> Result<Vec<(Task, Why)>> {
    let mut all: Vec<(Task, Why)> = due(db, today)?
        .into_iter()
        .map(|t| if t.due < Some(today) { (t, Why::Late) } else { (t, Why::Today) })
        .collect();
    let open = select(db, "star = 0 AND done_day IS NULL AND deleted_day IS NULL", ORDER, [])?;
    for goal in goals::open_goals(db)? {
        all.extend(open.iter().find(|t| t.goal_id == Some(goal.id)).map(|t| (t.clone(), Why::Next(goal.title))));
    }
    all.extend(open.into_iter().map(|t| (t, Why::Open)));
    let mut seen = HashSet::new();
    all.retain(|(t, _)| seen.insert(t.id));
    all.truncate(SUGGESTIONS);
    Ok(all)
}

/// Open tasks to choose from for a focus session.
pub fn to_focus(db: &Db) -> Result<Vec<Task>> {
    // shortcut: a longer list to choose from helps nobody. Every task can also be started from its own row.
    select(db, "done_day IS NULL AND deleted_day IS NULL", " ORDER BY star DESC, quadrant, due IS NULL, due, id LIMIT 40", [])
}

pub fn lists(db: &Db) -> Result<Vec<(i64, String)>> {
    let mut query = db.conn.prepare_cached("SELECT id, name FROM list ORDER BY id")?;
    query.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
}

pub fn add_list(db: &Db, name: &str) -> Result<i64> {
    db.conn.execute("INSERT INTO list(name) VALUES(?1)", [name])?;
    Ok(db.conn.last_insert_rowid())
}

pub fn rename_list(db: &Db, id: i64, name: &str) -> Result<()> {
    db.conn.execute("UPDATE list SET name = ?2 WHERE id = ?1", params![id, name])?;
    Ok(())
}

/// Its tasks move to Inbox.
pub fn delete_list(db: &Db, id: i64) -> Result<()> {
    db.conn.execute("DELETE FROM list WHERE id = ?1", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::day::Quarter;
    use crate::db::open_memory;

    fn day(m: u32, d: u32) -> Day {
        Day::from_ymd_opt(2027, m, d).unwrap()
    }

    const NONE: Option<i64> = None;

    fn input(title: &str, quadrant: u8) -> TaskInput {
        TaskInput { title: title.into(), quadrant, list_id: NONE, due: None, goal_id: NONE }
    }

    fn titles(tasks: &[Task]) -> Vec<&str> {
        tasks.iter().map(|t| t.title.as_str()).collect()
    }

    #[test]
    fn quick_text() {
        assert_eq!(parse_quick("Call the bank !1"), Some(("Call the bank".into(), 1)));
        assert_eq!(parse_quick("Buy milk"), Some(("Buy milk".into(), 4)));
        assert_eq!(parse_quick("Pay !5"), Some(("Pay !5".into(), 4)));
        assert_eq!(parse_quick("Say hello!2"), Some(("Say hello!2".into(), 4)));
        assert_eq!(parse_quick("Prüfung ü !3 "), Some(("Prüfung ü".into(), 3)));
        assert_eq!(parse_quick("!2"), None);
        assert_eq!(parse_quick("   "), None);
    }

    #[test]
    fn titles_are_stored_exactly() {
        let db = open_memory();
        for title in ["x".repeat(5000).as_str(), "Read 📖 now", r#"it's "50%" done; --"#] {
            let id = add(&db, &input(&clean_title(title).unwrap(), 1)).unwrap();
            assert_eq!(get(&db, id).unwrap().unwrap().title, title);
        }
        assert_eq!(clean_title(" \n\t "), None);
        assert_eq!(clean_title(" two\r\nlines "), Some("two lines".into()));
    }

    #[test]
    fn sorted_by_quadrant_star_due() {
        let db = open_memory();
        for (title, q, due) in [
            ("q2", 2, None),
            ("q1 no date", 1, None),
            ("q1 later", 1, Some(day(3, 1))),
            ("q1 soon", 1, Some(day(2, 12))),
            ("q1 star", 1, None),
        ] {
            add(&db, &TaskInput { due, ..input(title, q) }).unwrap();
        }
        set_star(&db, 5, true).unwrap();
        let all = in_list(&db, &ListRef::Inbox, day(2, 11)).unwrap();
        assert_eq!(titles(&all), ["q1 star", "q1 soon", "q1 later", "q1 no date", "q2"]);
    }

    #[test]
    fn next7_window() {
        let db = open_memory();
        for (title, due) in [("late", day(2, 1)), ("today", day(2, 11)), ("last", day(2, 17)), ("out", day(2, 18))] {
            add(&db, &TaskInput { due: Some(due), ..input(title, 1) }).unwrap();
        }
        add(&db, &input("no date", 1)).unwrap();
        assert_eq!(titles(&in_list(&db, &ListRef::Next7, day(2, 11)).unwrap()), ["late", "today", "last"]);
    }

    #[test]
    fn any_number_of_tasks_can_be_for_today() {
        let db = open_memory();
        let today = day(2, 11);
        for n in 1..=7 {
            add(&db, &input(&format!("task {n}"), 1)).unwrap();
            set_star(&db, n, true).unwrap();
        }
        set_star(&db, 7, false).unwrap();
        set_done(&db, 1, Some(today)).unwrap();
        assert_eq!(starred(&db, today).unwrap().len(), 6, "a finished one still counts today");

        let tomorrow = day(2, 12);
        assert_eq!(starred(&db, tomorrow).unwrap().len(), 5);
        drop_finished_stars(&db, tomorrow).unwrap();
        set_done(&db, 1, None).unwrap();
        assert_eq!(starred(&db, tomorrow).unwrap().len(), 5, "reopening does not bring its star back");
    }

    #[test]
    fn suggestions_come_in_order() {
        let db = open_memory();
        let q = Quarter { year: 2027, q: 1 };
        let (run, site) = (goals::add(&db, "Run", q, None).unwrap(), goals::add(&db, "Website", q, None).unwrap());
        let over = goals::add(&db, "Over", q, None).unwrap();
        goals::set_done(&db, over, Some(day(2, 1))).unwrap();
        let today = day(2, 11);
        let new = |title: &str, quadrant, due, goal_id| add(&db, &TaskInput { title: title.into(), quadrant, list_id: None, due, goal_id }).unwrap();
        new("other", 4, None, None);
        new("important", 2, None, Some(over));
        new("run later", 4, None, Some(run));
        new("run first", 2, Some(day(2, 20)), Some(run));
        new("site, today", 3, Some(today), Some(site));
        new("late", 4, Some(day(2, 9)), None);
        set_star(&db, new("starred", 1, Some(day(2, 1)), None), true).unwrap();
        set_done(&db, new("done", 1, Some(day(2, 1)), None), Some(today)).unwrap();
        delete(&db, new("deleted", 1, Some(day(2, 1)), None), today).unwrap();
        let found = suggestions(&db, today).unwrap();
        let found: Vec<_> = found.iter().map(|(t, why)| (t.title.as_str(), why.clone())).collect();
        let next = Why::Next("Run".into());
        assert_eq!(
            found,
            [("late", Why::Late), ("site, today", Why::Today), ("run first", next), ("important", Why::Open), ("other", Why::Open)]
        );
        assert_eq!(titles(&due(&db, today).unwrap()), ["late", "site, today"]);
    }

    #[test]
    fn matrix_has_every_open_task() {
        let db = open_memory();
        for q in [1, 2, 2, 4, 4, 4] {
            add(&db, &input("t", q)).unwrap();
        }
        set_star(&db, 1, true).unwrap();
        set_done(&db, 4, Some(day(2, 11))).unwrap();
        delete(&db, 5, day(2, 11)).unwrap();
        assert_eq!(matrix(&db).unwrap().map(|q| q.len()), [1, 2, 0, 1]);
        set_quadrant(&db, 6, 3).unwrap();
        assert_eq!(matrix(&db).unwrap().map(|q| q.len()), [1, 2, 1, 0]);
    }

    #[test]
    fn pinned_today_has_starred_and_due() {
        let db = open_memory();
        add(&db, &input("star", 4)).unwrap();
        add(&db, &TaskInput { due: Some(day(2, 10)), ..input("late", 1) }).unwrap();
        add(&db, &TaskInput { due: Some(day(2, 12)), ..input("tomorrow", 1) }).unwrap();
        add(&db, &input("someday", 1)).unwrap();
        add(&db, &TaskInput { due: Some(day(2, 11)), ..input("done", 1) }).unwrap();
        set_star(&db, 1, true).unwrap();
        set_done(&db, 5, Some(day(2, 11))).unwrap();
        assert_eq!(titles(&pinned_today(&db, day(2, 11)).unwrap()), ["late", "star"]);
    }

    #[test]
    fn trash_purges_after_30_days() {
        let db = open_memory();
        let list = add_list(&db, "Study").unwrap();
        add(&db, &TaskInput { list_id: Some(list), ..input("a", 1) }).unwrap();
        delete(&db, 1, day(1, 1)).unwrap();
        assert!(in_list(&db, &ListRef::Own(list), day(1, 1)).unwrap().is_empty());
        assert_eq!(purge_trash(&db, day(1, 31)).unwrap(), 0);
        assert_eq!(in_list(&db, &ListRef::Trash, day(1, 31)).unwrap().len(), 1);
        restore(&db, 1).unwrap();
        assert_eq!(in_list(&db, &ListRef::Own(list), day(1, 31)).unwrap().len(), 1);
        delete(&db, 1, day(1, 1)).unwrap();
        assert_eq!(purge_trash(&db, day(2, 1)).unwrap(), 1);
        assert!(get(&db, 1).unwrap().is_none());
    }

    #[test]
    fn deleting_list_moves_tasks_to_inbox() {
        let db = open_memory();
        let list = add_list(&db, "Study").unwrap();
        rename_list(&db, list, "Uni").unwrap();
        assert_eq!(lists(&db).unwrap(), [(list, "Uni".to_string())]);
        add(&db, &TaskInput { list_id: Some(list), ..input("a", 1) }).unwrap();
        delete_list(&db, list).unwrap();
        assert!(lists(&db).unwrap().is_empty());
        assert_eq!(in_list(&db, &ListRef::Inbox, day(2, 11)).unwrap().len(), 1);
    }

    #[test]
    fn update_changes_every_field() {
        let db = open_memory();
        let list = add_list(&db, "Study").unwrap();
        let id = add(&db, &input("old", 1)).unwrap();
        let new = TaskInput { title: "new".into(), quadrant: 3, list_id: Some(list), due: Some(day(2, 12)), goal_id: None };
        update(&db, id, &new).unwrap();
        let t = get(&db, id).unwrap().unwrap();
        assert_eq!((t.title.as_str(), t.quadrant, t.list_id, t.due), ("new", 3, Some(list), Some(day(2, 12))));
    }

    #[test]
    fn tasks_to_focus_on() {
        let db = open_memory();
        let add = |title: &str, quadrant| {
            add(&db, &TaskInput { title: title.into(), quadrant, list_id: None, due: None, goal_id: None }).unwrap()
        };
        let (later, urgent, done, starred) = (add("later", 4), add("urgent", 1), add("done", 1), add("starred", 3));
        let today = Day::from_ymd_opt(2027, 2, 11).unwrap();
        set_done(&db, done, Some(today)).unwrap();
        set_star(&db, starred, true).unwrap();
        let ids: Vec<i64> = to_focus(&db).unwrap().iter().map(|t| t.id).collect();
        assert_eq!(ids, [starred, urgent, later]);
        for n in 0..50 {
            add(&format!("{n}"), 2);
        }
        assert_eq!(to_focus(&db).unwrap().len(), 40);
    }

    #[test]
    fn done_list_is_capped_at_500_newest_first() {
        let db = open_memory();
        let today = day(2, 11);
        let earlier = day(2, 10);
        let mut ids = Vec::new();
        for n in 0..505 {
            let id = add(&db, &input(&format!("task {n}"), 1)).unwrap();
            let done_on = if (1..=5).contains(&n) { earlier } else { today };
            set_done(&db, id, Some(done_on)).unwrap();
            ids.push(id);
        }
        let done = in_list(&db, &ListRef::Done, today).unwrap();
        assert_eq!(done.len(), DONE_LIMIT);
        let got: Vec<i64> = done.iter().map(|t| t.id).collect();
        let mut expected: Vec<i64> = ids[6..].iter().copied().rev().collect();
        expected.push(ids[0]);
        assert_eq!(got, expected);
    }
}
