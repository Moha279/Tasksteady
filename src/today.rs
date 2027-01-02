//! What the Today page shows, and how far down each thing stands. The page only draws it.

use crate::view::{day_text, fold, hours, routine_rows, task_row};
use crate::{RoutineRow, TodayGoal, TodayKind, TodayLine, TodayRow};
use rusqlite::Result;
use std::collections::HashMap;
use tasksteady::day::Day;
use tasksteady::db::Db;
use tasksteady::goals::{self, Goal};
use tasksteady::score::{self, DayScore};
use tasksteady::tasks::{self, Task, Why};
use tasksteady::routines;

/// Heights in the units of the screen. `ui/today.slint` draws the rows with the same ones.
const ROW: f32 = 38.0;
const PART: f32 = 34.0;
const GOAL: f32 = 70.0;
/// Due tasks beyond these are behind "Show all".
const DUE: usize = 5;

#[derive(Default)]
pub struct TodayPage {
    pub rows: Vec<TodayRow>,
    pub goals: Vec<TodayGoal>,
    pub lines: Vec<TodayLine>,
    pub height: f32,
    /// The goal and the place of each row that serves one, and whether it is done.
    served: Vec<(i32, i64, f32, bool)>,
}

impl TodayPage {
    fn add(&mut self, row: TodayRow) {
        let tall = if row.kind == TodayKind::Part { PART } else { ROW };
        self.rows.push(TodayRow { y: self.height, ..row });
        self.height += tall;
    }

    fn serving(&mut self, row: TodayRow, goal: Option<i64>, done: bool, names: &HashMap<i64, Goal>) {
        let goal = goal.and_then(|id| names.get(&id));
        let key = if row.kind == TodayKind::Routine { -row.routine.id } else { row.task.id };
        self.served.extend(goal.map(|g| (key, g.id, self.height, done)));
        self.add(TodayRow { goal: goal.map(|g| (&g.title).into()).unwrap_or_default(), ..row });
    }
}

fn words(kind: TodayKind, text: &str) -> TodayRow {
    TodayRow { kind, text: text.into(), ..Default::default() }
}

/// `choosing`: the suggestions are open. `closed` tells which part of the day is folded.
pub fn page(db: &Db, today: Day, choosing: bool, closed: impl Fn(&str) -> bool) -> Result<TodayPage> {
    let names: HashMap<i64, Goal> = goals::all(db)?.into_iter().map(|g| (g.id, g)).collect();
    let mut page = TodayPage::default();
    let task = |t: &Task, note: String, late| TodayRow {
        kind: TodayKind::Task,
        task: task_row(t, today),
        note: note.into(),
        late,
        ..Default::default()
    };

    page.add(words(TodayKind::Section, "Tasks for today"));
    let plan = tasks::starred(db, today)?;
    for t in &plan {
        page.serving(task(t, String::new(), false), t.goal_id, t.done_day.is_some(), &names);
    }
    if choosing {
        let found = tasks::suggestions(db, today)?;
        if found.is_empty() {
            page.add(words(TodayKind::Nothing, "No other open tasks."));
        }
        for (t, why) in found {
            let note = match &why {
                Why::Late => format!("Overdue, {}", t.due.map(|d| day_text(d, today)).unwrap_or_default()),
                Why::Today => "Due today".into(),
                Why::Next(goal) => format!("Next step: {goal}"),
                Why::Open => String::new(),
            };
            page.add(TodayRow { kind: TodayKind::Option, ..task(&t, note, why == Why::Late) });
        }
        page.add(words(TodayKind::ChooserEnd, ""));
    } else {
        page.add(words(TodayKind::Choose, if plan.is_empty() { "Choose tasks" } else { "Choose more tasks" }));
        let due = tasks::due(db, today)?;
        if !due.is_empty() {
            page.add(words(TodayKind::Section, "Due"));
        }
        for t in due.iter().take(DUE) {
            let note = t.due.map(|d| day_text(d, today)).unwrap_or_default();
            page.serving(task(t, note, t.due < Some(today)), t.goal_id, false, &names);
        }
        if due.len() > DUE {
            page.add(words(TodayKind::More, &format!("Show all {}", due.len())));
        }
    }

    page.add(words(TodayKind::Section, "Routines"));
    let goal_of: HashMap<i32, Option<i64>> =
        routines::due_on(db, today)?.into_iter().map(|r| (r.routine.id as i32, r.routine.goal_id)).collect();
    if goal_of.is_empty() {
        page.add(words(TodayKind::Nothing, "No routines today."));
    }
    for r in fold(routine_rows(db, today)?, closed) {
        if !r.heading.is_empty() {
            let head = RoutineRow { title: "".into(), ..r.clone() };
            page.add(TodayRow { routine: head, ..words(TodayKind::Part, &r.heading) });
        }
        if !r.title.is_empty() {
            let goal = goal_of.get(&r.id).copied().flatten();
            let done = r.done;
            let row = TodayRow { kind: TodayKind::Routine, routine: RoutineRow { heading: "".into(), ..r }, ..Default::default() };
            page.serving(row, goal, done, &names);
        }
    }
    place_goals(db, &mut page, &names)?;
    Ok(page)
}

/// Each goal stands beside its first row, or below the goal before it.
fn place_goals(db: &Db, page: &mut TodayPage, names: &HashMap<i64, Goal>) -> Result<()> {
    let focus = goals::focus_seconds(db)?;
    let mut free = 0.0;
    for (row, id, y, done) in std::mem::take(&mut page.served) {
        let goal = &names[&id];
        let at = match page.goals.iter().find(|g| g.id == id as i32) {
            Some(placed) => placed.y,
            None => {
                let y = y.max(free);
                free = y + GOAL;
                page.goals.push(goal_row(db, goal, y, focus.get(&id).map_or(0, |s| s / 60))?);
                y
            }
        };
        page.lines.push(TodayLine { row, from: y + ROW / 2.0, to: at + ROW / 2.0, tint: goal.color as i32, done });
    }
    page.height = page.height.max(free);
    Ok(())
}

pub fn goal_row(db: &Db, goal: &Goal, y: f32, minutes: u32) -> Result<TodayGoal> {
    let progress = goals::progress(db, goal)?;
    let reached = goal.done_day.is_some();
    let measure = match progress {
        _ if reached => Some("Reached".into()),
        Some((page, all)) if goal.book_id.is_some() => Some(format!("Page {page} of {all}")),
        Some((done, all)) => Some(format!("{done} of {all} task{}", if all == 1 { "" } else { "s" })),
        None => None,
    };
    let focus = (minutes > 0).then(|| format!("{} focus", hours(minutes)));
    Ok(TodayGoal {
        id: goal.id as i32,
        y,
        title: (&goal.title).into(),
        words: measure.into_iter().chain(focus).collect::<Vec<String>>().join(", ").into(),
        bar: reached || progress.is_some(),
        value: if reached { 1.0 } else { progress.map_or(0.0, |(part, all)| part as f32 / all as f32) },
        tint: goal.color as i32,
    })
}

/// How the day goes, in the line beside the date.
pub fn summary(s: &DayScore) -> String {
    match (s.planned, score::to_good(s)) {
        (0, _) => "Nothing planned yet".into(),
        (all, 0) => format!("{} of {all} done. A good day", s.kept),
        (all, more) => format!("{} of {all} done, {more} more for a good day", s.kept),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasksteady::day::Quarter;
    use tasksteady::db::open_memory;
    use tasksteady::focus::{self, Session, Source, Target};
    use tasksteady::reading::{self, NewBook};
    use tasksteady::routines::{EVERY_DAY, Kind, Part, Routine};
    use tasksteady::tasks::TaskInput;

    fn feb(d: u32) -> Day {
        Day::from_ymd_opt(2027, 2, d).unwrap()
    }

    fn goal(db: &Db, title: &str) -> i64 {
        goals::add(db, title, Quarter { year: 2027, q: 1 }, None).unwrap()
    }

    fn task(db: &Db, title: &str, due: Option<Day>, goal_id: Option<i64>, star: bool) -> i64 {
        let t = TaskInput { title: title.into(), quadrant: 2, list_id: None, due, goal_id };
        let id = tasks::add(db, &t).unwrap();
        tasks::set_star(db, id, star).unwrap();
        id
    }

    fn routine(db: &Db, title: &str, part: Part, kind: Kind, goal_id: Option<i64>) -> i64 {
        let r = Routine { id: 0, title: title.into(), part, kind, weekdays: EVERY_DAY, goal_id, stopped: false };
        routines::add(db, &r, feb(11)).unwrap()
    }

    fn open(db: &Db) -> TodayPage {
        page(db, feb(11), false, |_| false).unwrap()
    }

    /// A row in short: its kind and its words.
    fn short(page: &TodayPage) -> Vec<(TodayKind, String)> {
        let text = |r: &TodayRow| [&r.text, &r.task.title, &r.routine.title].into_iter().map(|t| t.as_str()).collect::<String>();
        page.rows.iter().map(|r| (r.kind, text(r))).collect()
    }

    #[test]
    fn the_rows_follow_each_other() {
        use TodayKind::*;
        let db = open_memory();
        task(&db, "Hand in the lab report", None, None, true);
        task(&db, "Return the library books", Some(feb(9)), None, false);
        routine(&db, "Plan the day", routines::Part::Morning, Kind::Tick, None);
        let page = open(&db);
        let rows = [
            (Section, "Tasks for today"), (Task, "Hand in the lab report"), (Choose, "Choose more tasks"),
            (Section, "Due"), (Task, "Return the library books"), (Section, "Routines"), (Part, "Morning"), (Routine, "Plan the day"),
        ];
        assert_eq!(short(&page), rows.map(|(kind, text)| (kind, text.to_string())));
        let tall = |kind| if kind == Part { PART } else { ROW };
        let mut y = 0.0;
        for row in &page.rows {
            assert_eq!(row.y, y);
            y += tall(row.kind);
        }
        assert_eq!(page.height, y);
        assert_eq!((page.rows[4].note.as_str(), page.rows[4].late), ("9 Feb", true));
    }

    #[test]
    fn an_empty_day_says_so() {
        use TodayKind::*;
        let rows = [(Section, "Tasks for today"), (Choose, "Choose tasks"), (Section, "Routines"), (Nothing, "No routines today.")];
        assert_eq!(short(&open(&open_memory())), rows.map(|(kind, text)| (kind, text.to_string())));
    }

    #[test]
    fn the_suggestions_take_the_place_of_due_tasks() {
        let db = open_memory();
        let run = goal(&db, "Run a half marathon");
        task(&db, "Return the library books", Some(feb(9)), None, false);
        task(&db, "Buy running shoes", None, Some(run), false);
        let page = page(&db, feb(11), true, |_| false).unwrap();
        let notes: Vec<_> = page.rows.iter().filter(|r| r.kind == TodayKind::Option).map(|r| (r.note.as_str(), r.late)).collect();
        assert_eq!(notes, [("Overdue, 9 Feb", true), ("Next step: Run a half marathon", false)]);
        assert!(page.rows.iter().all(|r| r.text != "Due"));
        assert!(page.lines.is_empty(), "a suggestion is not part of the day yet");
    }

    #[test]
    fn more_than_five_due_tasks_are_behind_a_button() {
        let db = open_memory();
        let count = |kind| open(&db).rows.iter().filter(|r| r.kind == kind).count();
        (0..5).for_each(|_| _ = task(&db, "t", Some(feb(11)), None, false));
        assert_eq!((count(TodayKind::Task), count(TodayKind::More)), (5, 0));
        task(&db, "t", Some(feb(11)), None, false);
        assert_eq!((count(TodayKind::Task), count(TodayKind::More)), (5, 1));
    }

    #[test]
    fn a_line_joins_each_row_to_its_goal() {
        let db = open_memory();
        let (exam, run) = (goal(&db, "Pass the exam"), goal(&db, "Run a half marathon"));
        let lab = task(&db, "Hand in the lab report", None, Some(exam), true);
        task(&db, "Sort old photos", None, None, true);
        task(&db, "Buy running shoes", None, Some(run), true);
        routine(&db, "Study", Part::Morning, Kind::Tick, Some(exam));
        tasks::set_done(&db, lab, Some(feb(11))).unwrap();
        let page = open(&db);
        assert_eq!(page.goals.iter().map(|g| (g.title.as_str(), g.tint)).collect::<Vec<_>>(), [("Pass the exam", 0), ("Run a half marathon", 1)]);
        let row = |title: &str| page.rows.iter().find(|r| r.task.title == title || r.routine.title == title).unwrap();
        let line = |title: &str, g: usize, done| TodayLine {
            row: row(title).task.id - row(title).routine.id,
            from: row(title).y + ROW / 2.0,
            to: page.goals[g].y + ROW / 2.0,
            tint: g as i32,
            done,
        };
        assert_eq!(page.lines, [line("Hand in the lab report", 0, true), line("Buy running shoes", 1, false), line("Study", 0, false)]);
        assert_eq!(page.goals[0].y, row("Hand in the lab report").y, "beside its first row");
        assert_eq!((row("Study").goal.as_str(), row("Sort old photos").goal.as_str()), ("Pass the exam", ""));
    }

    #[test]
    fn goals_never_overlap() {
        let db = open_memory();
        for n in 0..8 {
            let id = goal(&db, &format!("Goal {n}"));
            task(&db, "t", None, Some(id), true);
        }
        let page = open(&db);
        assert_eq!(page.goals.len(), 8);
        assert!(page.goals.windows(2).all(|g| g[1].y - g[0].y >= GOAL));
        assert!(page.height >= page.goals[7].y + GOAL, "the last one fits on the page");
    }

    #[test]
    fn a_closed_part_hides_its_rows_and_lines() {
        let db = open_memory();
        let run = goal(&db, "Run a half marathon");
        routine(&db, "Exercise", Part::Morning, Kind::Tick, Some(run));
        routine(&db, "Stretch", Part::Evening, Kind::Tick, None);
        let page = page(&db, feb(11), false, |part| part == "Morning").unwrap();
        assert!(page.lines.is_empty() && page.goals.is_empty());
        let part = page.rows.iter().find(|r| r.text == "Morning").unwrap();
        assert!(part.routine.folded && part.routine.inside == 1);
        assert!(page.rows.iter().any(|r| r.routine.title == "Stretch"));
    }

    #[test]
    fn a_goal_says_how_far_it_is() {
        let db = open_memory();
        let words = |db: &Db, id: i64| {
            let minutes = goals::focus_seconds(db).unwrap().get(&id).map_or(0, |s| s / 60);
            let row = goal_row(db, &goals::get(db, id).unwrap(), 0.0, minutes).unwrap();
            (row.words.to_string(), row.bar, row.value)
        };
        let focus = |goal, minutes: u32| {
            let target = Target { source: Source::Free, list_id: None, goal_id: Some(goal), title: "s".into() };
            let s = Session { row: None, target, started: 0, ended: 0, seconds: minutes * 60, note: String::new() };
            focus::save(&db, &s, feb(11)).unwrap();
        };
        let exam = goal(&db, "Pass the exam");
        assert_eq!(words(&db, exam), (String::new(), false, 0.0));
        focus(exam, 200);
        assert_eq!(words(&db, exam), ("3:20 focus".into(), false, 0.0));
        let done = task(&db, "a", None, Some(exam), false);
        assert_eq!(words(&db, exam).0, "0 of 1 task, 3:20 focus");
        task(&db, "b", None, Some(exam), false);
        tasks::set_done(&db, done, Some(feb(11))).unwrap();
        assert_eq!(words(&db, exam), ("1 of 2 tasks, 3:20 focus".into(), true, 0.5));
        goals::set_done(&db, exam, Some(feb(11))).unwrap();
        assert_eq!(words(&db, exam), ("Reached, 3:20 focus".into(), true, 1.0));
        let book = NewBook { title: "Walden".into(), total: 300, page: 75, per_day: None };
        let book = reading::add_book(&db, &book, feb(11)).unwrap();
        let read = goals::add(&db, "Finish Walden", Quarter { year: 2027, q: 1 }, Some(book)).unwrap();
        assert_eq!(words(&db, read), ("Page 75 of 300".into(), true, 0.25));
    }

    #[test]
    fn the_line_beside_the_date() {
        let text = |kept, planned| summary(&DayScore { day: feb(11), kept, planned });
        assert_eq!(text(1, 6), "1 of 6 done, 4 more for a good day");
        assert_eq!(text(5, 6), "5 of 6 done. A good day");
        assert_eq!(text(0, 0), "Nothing planned yet");
    }
}
