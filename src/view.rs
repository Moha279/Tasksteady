//! Turns stored data into the rows the windows show.

use crate::{Bar, BookRow, CheckRow, CopyRow, Date, Figure, GoalRow, HomeDay, ListRow, Mark, NoteRow, PinRow, RoutineRow, SessionRow, SubjectRow, TaskRow, TodayGoal, WeekLine};
use chrono::{Datelike, Days, Months, NaiveDateTime, TimeDelta};
use tasksteady::day::{Day, Quarter, logical_day, week_start};
use tasksteady::db::Db;
use tasksteady::focus::{Source, Target};
use tasksteady::routines::{Kind, Part, Routine, RoutineToday};
use tasksteady::score::DayScore;
use tasksteady::settings::PinnedList;
use tasksteady::shortcut::Keys;
use tasksteady::tasks::{ListRef, Task};
use tasksteady::{focus, goals, notes, reading, routines, score, subjects, tasks};
use rusqlite::Result;
use slint::{Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};

pub const INBOX: i32 = 0;
pub const NEXT7: i32 = -1;
pub const DONE: i32 = -2;
pub const TRASH: i32 = -3;
/// The four boxes.
pub const PRIORITIES: i32 = -4;

pub fn to_date(day: Day) -> Date {
    Date { year: day.year(), month: day.month() as i32, day: day.day() as i32 }
}

/// Every date in the form comes from `to_date` or from one of its months, so it exists.
pub fn from_date(date: Date) -> Day {
    Day::from_ymd_opt(date.year, date.month as u32, date.day as u32).unwrap_or_default()
}

pub fn moved(day: Day, months: i32, days: i32) -> Day {
    let step = Months::new(months.unsigned_abs());
    let month = if months < 0 { day.checked_sub_months(step) } else { day.checked_add_months(step) };
    month.and_then(|d| d.checked_add_signed(TimeDelta::days(days as i64))).unwrap_or(day)
}

pub fn long_date(day: Day) -> String {
    day.format("%A, %-d %B").to_string()
}

/// "Today", "Tomorrow", a weekday within the next 7 days, otherwise a date.
pub fn day_text(day: Day, today: Day) -> String {
    match (day - today).num_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        2..=6 => day.format("%a").to_string(),
        _ if day.year() == today.year() => day.format("%-d %b").to_string(),
        _ => day.format("%-d %b %Y").to_string(),
    }
}

pub fn task_row(t: &Task, today: Day) -> TaskRow {
    let done = t.done_day.is_some();
    let due = |d| if d < today && !done { format!("Overdue, {}", day_text(d, today)) } else { day_text(d, today) };
    TaskRow {
        id: t.id as i32,
        title: (&t.title).into(),
        quadrant: t.quadrant as i32,
        due: t.due.map(due).unwrap_or_default().into(),
        late: t.due.is_some_and(|d| d < today),
        done,
        star: t.star,
    }
}

/// `key` as in `Data.list`: the constants above, or the number of an own list.
pub fn list_ref(key: i32) -> ListRef {
    match key {
        INBOX => ListRef::Inbox,
        NEXT7 => ListRef::Next7,
        DONE => ListRef::Done,
        TRASH => ListRef::Trash,
        own => ListRef::Own(own as i64),
    }
}

pub fn task_rows(db: &Db, key: i32, today: Day) -> Result<Vec<TaskRow>> {
    Ok(tasks::in_list(db, &list_ref(key), today)?.iter().map(|t| task_row(t, today)).collect())
}

pub fn list_rows(db: &Db, today: Day) -> Result<Vec<ListRow>> {
    let row = |key: i32, title: &str, heading: &str| -> Result<ListRow> {
        let count = if key >= NEXT7 { tasks::in_list(db, &list_ref(key), today)?.len() as i32 } else { 0 };
        Ok(ListRow { key, title: title.into(), heading: heading.into(), count, ..Default::default() })
    };
    let mut rows = vec![row(PRIORITIES, "Priorities", "")?, row(INBOX, "Inbox", "")?, row(NEXT7, "Next 7 days", "")?];
    let own = tasks::lists(db)?;
    if own.is_empty() {
        rows.push(ListRow { heading: "My lists".into(), ..Default::default() });
    }
    for (i, (id, name)) in own.iter().enumerate() {
        rows.push(row(*id as i32, name, if i == 0 { "My lists" } else { "" })?);
    }
    rows.push(row(DONE, "Done", "Finished")?);
    rows.push(row(TRASH, "Trash", "")?);
    Ok(rows)
}

pub fn boxes(db: &Db, today: Day) -> Result<[Vec<TaskRow>; 4]> {
    Ok(tasks::matrix(db)?.map(|tasks| tasks.iter().map(|t| task_row(t, today)).collect()))
}

pub fn pin_rows(db: &Db, list: PinnedList, today: Day) -> Result<Vec<PinRow>> {
    let (tasks, routines) = match list {
        PinnedList::Today => (tasks::pinned_today(db, today)?, routines::due_on(db, today)?),
        other => (tasks::in_list(db, &list_ref(pin_key(Some(other))), today)?, Vec::new()),
    };
    Ok(tasks.iter().map(|t| task_pin(t, today)).chain(routines.iter().filter(|r| !r.done).map(routine_pin)).collect())
}

fn task_pin(t: &Task, today: Day) -> PinRow {
    PinRow { is_task: true, task: task_row(t, today), routine: RoutineRow::default() }
}

fn routine_pin(r: &RoutineToday) -> PinRow {
    PinRow { is_task: false, task: TaskRow::default(), routine: routine_row(r, "".into()) }
}

/// The lists that can be pinned, with their names.
pub fn pin_choices(db: &Db) -> Result<(Vec<String>, Vec<PinnedList>)> {
    let first = [("Today", PinnedList::Today), ("Inbox", PinnedList::Inbox), ("Next 7 days", PinnedList::Next7)];
    let own = tasks::lists(db)?.into_iter().map(|(id, name)| (name, PinnedList::Own(id)));
    Ok(first.into_iter().map(|(name, list)| (name.to_string(), list)).chain(own).unzip())
}

/// As in `Data.pinned`.
pub fn pin_key(list: Option<PinnedList>) -> i32 {
    match list {
        None => -100,
        Some(PinnedList::Today) => -9,
        Some(PinnedList::Inbox) => INBOX,
        Some(PinnedList::Next7) => NEXT7,
        Some(PinnedList::Own(id)) => id as i32,
    }
}

fn part_name(part: Part) -> SharedString {
    match part {
        Part::Morning => "Morning",
        Part::Day => "Day",
        Part::Evening => "Evening",
    }
    .into()
}

fn routine_row(r: &RoutineToday, heading: SharedString) -> RoutineRow {
    let (kind, book) = match r.routine.kind {
        Kind::Tick => (0, None),
        Kind::Minutes { .. } => (1, None),
        Kind::Pages { book_id, .. } => (2, book_id),
    };
    RoutineRow {
        id: r.routine.id as i32,
        title: (&r.routine.title).into(),
        heading,
        kind,
        amount: r.amount as i32,
        target: r.target as i32,
        done: r.done,
        book: book.unwrap_or_default() as i32,
        ..Default::default()
    }
}

pub fn routine_rows(db: &Db, today: Day) -> Result<Vec<RoutineRow>> {
    let mut last = None;
    let rows = routines::due_on(db, today)?;
    Ok(rows
        .iter()
        .map(|r| {
            let part = r.routine.part;
            let heading = if last.replace(part) == Some(part) { "".into() } else { part_name(part) };
            routine_row(r, heading)
        })
        .collect())
}

/// The parts of a row that `fold` needs.
pub struct Head<'a> {
    heading: &'a SharedString,
    title: &'a mut SharedString,
    folded: &'a mut bool,
    inside: &'a mut i32,
}

pub trait Grouped {
    fn head(&mut self) -> Head<'_>;
}

macro_rules! grouped {
    ($($row:ty),*) => {$(
        impl Grouped for $row {
            fn head(&mut self) -> Head<'_> {
                Head { heading: &self.heading, title: &mut self.title, folded: &mut self.folded, inside: &mut self.inside }
            }
        }
    )*};
}
grouped!(ListRow, RoutineRow, WeekLine);

/// Counts the rows of each group and leaves only the heading of the closed ones.
pub fn fold<T: Grouped>(rows: Vec<T>, closed: impl Fn(&str) -> bool) -> Vec<T> {
    let mut shown: Vec<T> = Vec::with_capacity(rows.len());
    let mut group = None;
    for mut row in rows {
        let head = row.head();
        if !head.heading.is_empty() {
            *head.inside = !head.title.is_empty() as i32;
            *head.folded = closed(head.heading);
            if *head.folded {
                *head.title = SharedString::default();
            }
            group = Some(shown.len());
        } else if let Some(first) = group {
            let first: Head = shown[first].head();
            *first.inside += 1;
            if *first.folded {
                continue;
            }
        }
        shown.push(row);
    }
    shown
}

pub fn week_lines(db: &Db, today: Day) -> Result<Vec<WeekLine>> {
    let due = routines::due_on(db, today)?;
    let mut last = None;
    let rows = routines::week(db, today)?;
    Ok(rows
        .iter()
        .map(|row| {
            let r = &row.routine;
            let marks: Vec<Mark> = row
                .marks
                .iter()
                .map(|m| match m {
                    routines::Mark::Kept => Mark::Kept,
                    routines::Mark::Missed => Mark::Missed,
                    routines::Mark::Open => Mark::Open,
                    routines::Mark::Planned => Mark::Planned,
                    routines::Mark::Off => Mark::Off,
                })
                .collect();
            WeekLine {
                id: r.id as i32,
                title: (&r.title).into(),
                heading: if last.replace(r.part) == Some(r.part) { "".into() } else { part_name(r.part) },
                note: match r.kind {
                    Kind::Tick => "".into(),
                    Kind::Minutes { target, .. } => format!("{target} min").into(),
                    Kind::Pages { target, .. } => format!("{target} pages").into(),
                },
                tick: r.kind == Kind::Tick,
                amount: due
                    .iter()
                    .find(|d| d.routine.id == r.id)
                    .map(|d| format!("{}/{}", d.amount, d.target))
                    .unwrap_or_default()
                    .into(),
                marks: ModelRc::new(VecModel::from(marks)),
                ..Default::default()
            }
        })
        .collect())
}

pub fn weekday(today: Day) -> i32 {
    (today - week_start(today)).num_days() as i32
}

pub fn book_rows(db: &Db, finished: bool) -> Result<Vec<BookRow>> {
    let row = |b: reading::Book| BookRow {
        id: b.id as i32,
        title: b.title.into(),
        page: b.page as i32,
        total: b.total as i32,
    };
    Ok(reading::books(db, finished)?.into_iter().map(row).collect())
}

pub fn week_goal_rows(db: &Db, today: Day) -> Result<Vec<CheckRow>> {
    Ok(check_rows(goals::week_goals(db, today)?))
}

pub fn check_rows(goals: Vec<goals::WeekGoal>) -> Vec<CheckRow> {
    goals.into_iter().map(|g| CheckRow { id: g.id as i32, title: g.title.into(), done: g.done_day.is_some() }).collect()
}

pub fn wish_rows(db: &Db) -> Result<Vec<CheckRow>> {
    let row = |(id, title): (i64, String)| CheckRow { id: id as i32, title: title.into(), done: false };
    Ok(goals::wishes(db)?.into_iter().map(row).collect())
}

pub fn goal_rows(db: &Db, q: Quarter, today: Day) -> Result<Vec<GoalRow>> {
    let focus = goals::focus_seconds(db)?;
    let row = |g: goals::Goal| {
        let progress = goals::progress(db, &g)?;
        let minutes = focus.get(&g.id).map_or(0, |seconds| seconds / 60);
        let done = g.done_day.is_some();
        let over = !done && q.last_day() < today;
        Ok(GoalRow {
            id: g.id as i32,
            title: g.title.into(),
            done,
            bar: done || progress.is_some(),
            value: if done { 1.0 } else { progress.map_or(0.0, |(part, all)| part as f32 / all as f32) },
            note: match progress {
                _ if done => "Reached".into(),
                Some((page, all)) if g.book_id.is_some() => format!("{page} of {all} pages").into(),
                Some((done, all)) => format!("{done} of {all} task{}", if all == 1 { "" } else { "s" }).into(),
                None if minutes > 0 => format!("{} focus", hours(minutes)).into(),
                None => "No tasks linked yet".into(),
            },
            r#move: match q.q {
                _ if !over => "",
                0 => "Move to this year",
                _ => "Move to this quarter",
            }
            .into(),
        })
    };
    goals::in_quarter(db, q)?.into_iter().map(row).collect()
}

/// One square of the year. Seven in a row make one column, Monday on top.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cell {
    Blank,
    Future,
    Empty,
    Band(u8),
}

pub fn quarter_cells(q: Quarter, days: &[score::DayScore], today: Day) -> Vec<Cell> {
    let before = std::iter::repeat_n(Cell::Blank, weekday(q.first_day()) as usize);
    let cell = |day: Day| match days.binary_search_by_key(&day, |s| s.day) {
        _ if day > today => Cell::Future,
        Ok(i) => score::band(days[i].kept, days[i].planned).map_or(Cell::Empty, Cell::Band),
        Err(_) => Cell::Empty,
    };
    before.chain(q.first_day().iter_days().take_while(|d| *d <= q.last_day()).map(cell)).collect()
}

/// The day drawn at a place in the squares of a quarter.
pub fn day_at(q: Quarter, column: i32, row: i32) -> Option<Day> {
    let offset = column * 7 + row - weekday(q.first_day());
    let day = q.first_day() + Days::new(u64::try_from(offset).ok()?);
    ((0..7).contains(&row) && day <= q.last_day()).then_some(day)
}

/// The columns in which the second and the third month of a quarter begin.
pub fn month_columns(q: Quarter) -> (i32, i32) {
    let first = q.first_day();
    let column = |months| {
        let day = first + chrono::Months::new(months);
        ((day - first).num_days() as i32 + weekday(first)) / 7
    };
    (column(1), column(2))
}

/// Draws the squares: 11 units per square including its gap, 14 columns by 7 rows.
/// One picture costs far less memory than 90 elements per quarter.
pub fn paint(q: Quarter, cells: &[Cell], marked: &[(Day, [u8; 3])], scale: f32) -> Image {
    let at = |v: f32| (v * scale).round() as u32;
    let (width, height) = (at(154.0), at(77.0));
    let mut picture = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    let pixels = picture.make_mut_slice();
    pixels.fill(Rgba8Pixel::new(0, 0, 0, 0));
    let mut fill = |x: u32, y: u32, w: u32, h: u32, [r, g, b]: [u8; 3]| {
        for line in y..(y + h).min(height) {
            let start = (line * width + x) as usize;
            pixels[start..start + (w.min(width - x)) as usize].fill(Rgba8Pixel::new(r, g, b, 255));
        }
    };
    const PAPER: [u8; 3] = [255, 255, 255];
    let line = at(1.0).max(1);
    for (i, cell) in cells.iter().enumerate() {
        let (x, y) = (at((i / 7) as f32 * 11.0 + 1.0), at((i % 7) as f32 * 11.0 + 1.0));
        let size = at(9.0);
        let colour = match cell {
            Cell::Blank => continue,
            Cell::Future => {
                fill(x, y, size, size, [0xcd, 0xd8, 0xd8]);
                PAPER
            }
            Cell::Empty => [0xe6, 0xec, 0xec],
            Cell::Band(0) => [0xd0, 0xdd, 0xdd],
            Cell::Band(1) => [0xb3, 0xcf, 0xcf],
            Cell::Band(2) => [0x5e, 0x9a, 0x9b],
            Cell::Band(_) => [0x0e, 0x5a, 0x5e],
        };
        let edge = if *cell == Cell::Future { line } else { 0 };
        fill(x + edge, y + edge, size - 2 * edge, size - 2 * edge, colour);
        let day = day_at(q, (i / 7) as i32, (i % 7) as i32);
        for (_, ring) in marked.iter().filter(|(d, _)| Some(*d) == day) {
            let (left, top, outer) = (x - line, y - line, size + 2 * line);
            fill(left, top, outer, line * 2, *ring);
            fill(left, top + outer - line * 2, outer, line * 2, *ring);
            fill(left, top, line * 2, outer, *ring);
            fill(left + outer - line * 2, top, line * 2, outer, *ring);
        }
    }
    Image::from_rgba8(picture)
}

/// What happened on one day: the result and the focus sessions, added up by name.
pub fn day_line(db: &Db, day: Day) -> Result<String> {
    let result = match score::days(db, day, day)?.first() {
        Some(s) if s.planned > 0 => format!("{} of {} done", s.kept, s.planned),
        _ => "nothing planned".into(),
    };
    let mut focused: Vec<(String, u32)> = Vec::new();
    for s in focus::sessions_on(db, day)? {
        match focused.iter_mut().find(|(title, _)| *title == s.target.title) {
            Some((_, seconds)) => *seconds += s.seconds,
            None => focused.push((s.target.title, s.seconds)),
        }
    }
    let focused: Vec<String> = focused.iter().map(|(title, seconds)| format!("{title} {} min", seconds / 60)).collect();
    let focused = if focused.is_empty() { String::new() } else { format!(" Focus: {}.", focused.join(", ")) };
    Ok(format!("{}: {result}.{focused}", long_date(day)))
}

pub fn totals_line(db: &Db, year: i32) -> Result<String> {
    let t = score::totals(db, year)?;
    let count = |n: u32, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    Ok(format!("{} focused, {} read, {} finished", count(t.focus_hours, "hour"), count(t.pages, "page"), count(t.books, "book")))
}

// ---- Focus

/// "40 min", "2 h" or "1 h 5 min".
pub fn time_text(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// Hours and minutes in the narrow space above a bar: 2:05.
pub fn hours(minutes: u32) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

pub fn clock(seconds: u32) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

pub fn saved_text(s: &focus::Session) -> String {
    let time = time_text(s.seconds / 60);
    if s.target.same_as(&Target::plain()) { format!("{time} saved") } else { format!("{time} saved to {}", s.target.title) }
}

pub fn task_target(t: &Task) -> Target {
    Target { source: Source::Task(t.id), list_id: t.list_id, goal_id: t.goal_id, title: t.title.clone() }
}

/// The time also counts for the list the routine is linked to.
pub fn routine_target(r: &Routine) -> Target {
    let list_id = if let Kind::Minutes { list_id, .. } = r.kind { list_id } else { None };
    Target { source: Source::Routine(r.id), list_id, goal_id: r.goal_id, title: r.title.clone() }
}

pub fn subject_target(db: &Db, id: i64, title: String) -> Result<Target> {
    Ok(Target { source: Source::Free, list_id: Some(id), goal_id: goals::of_subject(db, id)?, title })
}

fn choice_text(t: &Target) -> String {
    match t.source {
        Source::Free if t.list_id.is_none() => "No subject".into(),
        Source::Free => t.title.clone(),
        Source::Routine(_) => format!("Routine: {}", t.title),
        Source::Task(_) => format!("Task: {}", t.title),
    }
}

/// What a session can be for: nothing, a subject, a routine measured in minutes, or an open task.
/// `used` are targets that must be there as well, for example a task that is finished by now.
pub fn focus_choices(db: &Db, today: Day, used: &[Target]) -> Result<(Vec<SharedString>, Vec<Target>)> {
    let mut all = vec![Target::plain()];
    for (id, title) in tasks::lists(db)? {
        all.push(subject_target(db, id, title)?);
    }
    let due = routines::due_on(db, today)?;
    all.extend(due.iter().filter(|r| matches!(r.routine.kind, Kind::Minutes { .. })).map(|r| routine_target(&r.routine)));
    all.extend(tasks::to_focus(db)?.iter().map(task_target));
    for t in used {
        if place_of(&all, t).is_none() {
            all.push(t.clone());
        }
    }
    Ok((all.iter().map(|t| choice_text(t).into()).collect(), all))
}

pub fn place_of(choices: &[Target], t: &Target) -> Option<usize> {
    choices.iter().position(|c| c.same_as(t))
}

/// Newest first. `running` is the one on the clock.
pub fn session_rows(sessions: &[focus::Session], choices: &[Target], running: Option<i64>, local: impl Fn(i64) -> NaiveDateTime) -> Vec<SessionRow> {
    let row = |s: &focus::Session| SessionRow {
        id: s.row.unwrap_or_default() as i32,
        at: local(s.started).format("%H:%M").to_string().into(),
        minutes: time_text(s.seconds / 60).into(),
        pick: place_of(choices, &s.target).unwrap_or(0) as i32,
        note: s.note.as_str().into(),
        running: s.row == running,
    };
    sessions.iter().rev().map(row).collect()
}

/// All focus time first, then every subject.
pub fn subject_rows(db: &Db, today: Day) -> Result<Vec<SubjectRow>> {
    let row = |key: i64, title: &str, time: subjects::Time| SubjectRow {
        key: key as i32,
        title: title.into(),
        today: time_text(time.today).into(),
        total: time_text(time.total).into(),
    };
    let mut rows = vec![row(0, "All focus", subjects::time(db, None, today)?)];
    rows.extend(subjects::subjects(db, today)?.iter().map(|s| row(s.id, &s.name, s.time)));
    Ok(rows)
}

/// One bar per day. An hour is the lowest that a full bar stands for.
pub fn bars(minutes: [u32; 7], monday: Day, today: Day) -> Vec<Bar> {
    let most = minutes.into_iter().max().unwrap_or(0).max(60) as f32;
    let bar = |(i, minutes): (usize, u32)| {
        let day = monday + Days::new(i as u64);
        Bar { label: day.format("%a").to_string().into(), minutes: minutes as i32, hours: hours(minutes).into(), part: minutes as f32 / most, now: day == today }
    };
    minutes.into_iter().enumerate().map(bar).collect()
}

/// The filled part of the ring, as an arc in a box of 200 by 200 that starts at the top. It touches the sides of the
/// box: Slint makes room for the thickness of the line by itself.
pub fn ring(part: f32) -> String {
    if part <= 0.0 {
        return String::new();
    }
    // A whole circle would begin where it ends, and nothing would be drawn.
    let angle = part.min(0.9999) * std::f32::consts::TAU;
    let (x, y) = (100.0 + 100.0 * angle.sin(), 100.0 - 100.0 * angle.cos());
    format!("M100 0 A100 100 0 {} 1 {x:.2} {y:.2}", (part > 0.5) as u8)
}

// ---- Home

/// `count` days from `from` on, one ring each. `minutes` of focus are known for a week, which also names its days.
pub fn home_days(days: &[DayScore], minutes: &[u32], from: Day, count: usize, today: Day) -> Vec<HomeDay> {
    let day = |(i, day): (usize, Day)| {
        let plan = days.iter().find(|d| d.day == day && d.planned > 0);
        let focus = minutes.get(i).filter(|m| **m > 0).map(|m| format!("{} focus", hours(*m)));
        let date = day.format(if day == today { "Today, %-d %B" } else { "%a, %-d %B" });
        let result = match plan {
            _ if day > today => String::new(),
            Some(d) => format!(": {} of {} done", d.kept, d.planned),
            None => ": nothing planned".into(),
        };
        HomeDay {
            name: if count > 7 { day.format("%-d").to_string() } else if day == today { "Today".into() } else { day.format("%a").to_string() }.into(),
            count: plan.map(|d| format!("{} of {}", d.kept, d.planned)).unwrap_or_default().into(),
            part: plan.map_or(0.0, |d| d.kept as f32 / d.planned as f32),
            band: plan.and_then(|d| score::band(d.kept, d.planned)).map_or(-1, i32::from),
            now: day == today,
            future: day > today,
            words: format!("{date}{result}{}", focus.as_ref().map(|f| format!(", {f}")).unwrap_or_default()).into(),
            focus: focus.unwrap_or_default().into(),
        }
    };
    from.iter_days().take(count).enumerate().map(day).collect()
}

fn is_good(d: &DayScore) -> bool {
    score::band(d.kept, d.planned) == Some(3)
}

fn good_days(count: usize) -> String {
    format!("{count} good day{}", if count == 1 { "" } else { "s" })
}

/// The bold sentence above the rings and the one behind it. `all` are the results of every day until `today`.
pub fn week_text(all: &[DayScore], today: Day) -> (String, String) {
    let now = all.iter().find(|d| d.day == today && d.planned > 0);
    let today_good = now.is_some_and(is_good);
    if !today_good && !all.iter().any(|d| d.day < today && d.planned > 0) {
        return ("Your first ring fills today.".into(), String::new());
    }
    let good = all.iter().filter(|d| d.day >= week_start(today) && is_good(d)).count();
    let bold = if good == 0 { "No good day yet this week.".into() } else { format!("{} so far.", good_days(good)) };
    let rest = match now.map(score::to_good) {
        None => String::new(),
        Some(0) if good == 1 => "It is today.".into(),
        Some(0) => "Today is one of them.".into(),
        Some(more) => format!("{more} more and today is {}.", if good == 0 { "the first" } else { "one too" }),
    };
    (bold, rest)
}

/// The same for the calendar that begins with `from`.
pub fn weeks_text(all: &[DayScore], from: Day) -> (String, String) {
    let good = all.iter().filter(|d| d.day >= from && is_good(d)).count();
    let bold = if good == 0 { "No good day yet.".into() } else { format!("{}.", good_days(good)) };
    (bold, "The darker a day, the more of its plan you did.".into())
}

/// The open part of what the day's count is made of: starred tasks, then routines.
pub fn next_rows(db: &Db, today: Day) -> Result<Vec<PinRow>> {
    let tasks = tasks::starred(db, today)?.into_iter().filter(|t| t.done_day.is_none()).map(|t| task_pin(&t, today));
    let routines = routines::due_on(db, today)?.into_iter().filter(|r| !r.done).map(|r| routine_pin(&r));
    Ok(tasks.chain(routines).collect())
}

/// The goals of this quarter that are not reached yet.
pub fn home_goals(db: &Db, today: Day) -> Result<Vec<TodayGoal>> {
    let focus = goals::focus_seconds(db)?;
    let open = goals::in_quarter(db, Quarter::of(today))?.into_iter().filter(|g| g.done_day.is_none());
    open.map(|g| crate::today::goal_row(db, &g, 0.0, focus.get(&g.id).map_or(0, |s| s / 60))).collect()
}

/// `all` are the results of every day until `today`.
pub fn figures(db: &Db, all: &[DayScore], week_minutes: u32, today: Day) -> Result<Vec<Figure>> {
    let figure = |value: String, words: String| Figure { value: value.into(), words: words.into() };
    let first = today.with_day(1).expect("every month has a first day");
    let (run, best) = score::runs(all, today);
    let goals = goals::week_goals(db, today)?;
    let reached = goals.iter().filter(|g| g.done_day.is_some()).count();
    Ok(vec![
        figure(format!("{run} day{} in a row", if run == 1 { "" } else { "s" }), format!("half the plan or more. Best: {best}")),
        figure(time_text(week_minutes), "focus this week".into()),
        figure(time_text(subjects::minutes_between(db, None, first, today)?), today.format("focus in %B").to_string()),
        if goals.is_empty() {
            figure("0".into(), "No goals for this week yet".into())
        } else {
            figure(format!("{reached} of {}", goals.len()), "weekly goals reached".into())
        },
    ])
}

// ---- Notes

pub fn note_rows(all: &[notes::Note], today: Day, local: impl Fn(i64) -> NaiveDateTime) -> Vec<NoteRow> {
    let row = |n: &notes::Note| {
        let (title, text) = notes::cut(&n.text);
        let at = local(n.changed);
        let at = match (today - logical_day(at)).num_days() {
            0 => at.format("Today, %H:%M").to_string(),
            1 => "Yesterday".into(),
            _ => day_text(logical_day(at), today),
        };
        NoteRow { id: n.id as i32, title: title.into(), text: text.into(), at: at.into() }
    };
    all.iter().map(row).collect()
}

/// When a copy was written. The same day of an earlier year could be meant after a long time.
pub fn copy_text(at: NaiveDateTime, today: Day) -> String {
    let long_ago = today - at.date() > TimeDelta::days(300);
    at.format(if long_ago { "%-d %B %Y, %H:%M" } else { "%-d %B, %H:%M" }).to_string()
}

pub fn copy_row(day: Day, written: Option<std::time::SystemTime>, today: Day) -> CopyRow {
    let written = written.map(|at| chrono::DateTime::<chrono::Local>::from(at).naive_local());
    // A time from another day is not when the copy was made, but when its file was last moved or restored.
    let text = match written.filter(|at| logical_day(*at) == day) {
        Some(at) => copy_text(at, today),
        None => day.format("%-d %B %Y").to_string(),
    };
    CopyRow { day: day.to_string().into(), text: text.into() }
}

/// How the quick add shortcut is doing. The last three wait for new keys.
#[derive(Clone, Copy, PartialEq)]
pub enum Quick {
    Off,
    Ours,
    /// Another app had the keys first.
    Taken,
    Waiting,
    Refused(&'static str),
    /// The keys just tried belong to another app.
    InUse(Keys),
}

impl Quick {
    pub fn waits(self) -> bool {
        matches!(self, Quick::Waiting | Quick::Refused(_) | Quick::InUse(_))
    }
}

/// The line below the setting, and whether it tells about a problem.
pub fn quick_words(state: Quick, keys: Keys) -> (String, bool) {
    match state {
        Quick::Off => ("Off. You can still open quick add from the tray icon.".into(), false),
        Quick::Ours => ("Add a task from any app. Click the keys to change them.".into(), false),
        Quick::Waiting => {
            ("Hold Shift and Ctrl or Alt, then press a letter, Space or F1 to F11. Esc cancels.".into(), false)
        }
        Quick::Refused(why) => (why.into(), true),
        Quick::Taken => (format!("Another app already uses {keys}."), true),
        Quick::InUse(tried) => (format!("Another app already uses {tried}."), true),
    }
}

/// The entry in the tray menu.
pub fn quick_tray(state: Quick, keys: Keys) -> String {
    match state {
        Quick::Off => "Quick add".into(),
        Quick::Taken => "Quick add (shortcut in use by another app)".into(),
        _ => format!("Quick add\t{keys}"),
    }
}

/// How the last look for a new version went, since the app was started.
#[derive(Clone, Copy, PartialEq)]
pub enum Check {
    /// Not done yet, or the answer is a new version.
    Nothing,
    Running,
    Newest(NaiveDateTime),
    Failed,
}

pub fn check_text(check: Check, today: Day) -> String {
    match check {
        Check::Nothing => String::new(),
        Check::Running => "Checking…".into(),
        Check::Newest(at) if logical_day(at) == today => at.format("You are up to date. Checked today at %H:%M.").to_string(),
        Check::Newest(at) => format!("You are up to date. Checked on {}.", copy_text(at, today)),
        Check::Failed => "Could not check for updates. Check your connection and try again.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasksteady::db::open_memory;
    use tasksteady::reading::NewBook;
    use tasksteady::routines::EVERY_DAY;
    use tasksteady::tasks::TaskInput;
    use slint::Model;

    /// 11 February 2027 is a Thursday.
    fn feb(d: u32) -> Day {
        Day::from_ymd_opt(2027, 2, d).unwrap()
    }

    #[test]
    fn due_text() {
        let text = |d| day_text(d, feb(11));
        assert_eq!(text(feb(11)), "Today");
        assert_eq!(text(feb(12)), "Tomorrow");
        assert_eq!(text(feb(14)), "Sun");
        assert_eq!(text(feb(17)), "Wed");
        assert_eq!(text(feb(18)), "18 Feb");
        assert_eq!(text(Day::from_ymd_opt(2027, 3, 3).unwrap()), "3 Mar");
        assert_eq!(text(Day::from_ymd_opt(2028, 3, 3).unwrap()), "3 Mar 2028");
        assert_eq!(text(feb(9)), "9 Feb");
        let mut task = Task { due: Some(feb(9)), ..sample_task() };
        assert_eq!(task_row(&task, feb(11)).due, "Overdue, 9 Feb");
        task.done_day = Some(feb(10));
        assert_eq!(task_row(&task, feb(11)).due, "9 Feb", "nothing is late once it is done");
    }

    fn sample_task() -> Task {
        let db = open_memory();
        tasks::add(&db, &tasks::TaskInput { title: "A".into(), quadrant: 1, due: None, list_id: None, goal_id: None }).unwrap();
        tasks::in_list(&db, &ListRef::Inbox, feb(11)).unwrap().remove(0)
    }

    #[test]
    fn months_begin_above_their_first_day() {
        // October 2026 begins on a Thursday, November on a Sunday, December on a Tuesday.
        assert_eq!(month_columns(Quarter { year: 2026, q: 4 }), (4, 9));
        assert_eq!(day_at(Quarter { year: 2026, q: 4 }, 9, 1), Day::from_ymd_opt(2026, 12, 1));
    }

    /// A small day: every kind of routine, and a task in each box.
    fn sample() -> Db {
        let db = open_memory();
        let day = feb(11);
        let walden = NewBook { title: "Walden".into(), total: 604, page: 210, per_day: None };
        let walden = reading::add_book(&db, &walden, day).unwrap();
        let meditations = NewBook { title: "Meditations".into(), total: 296, page: 118, per_day: None };
        reading::add_book(&db, &meditations, day).unwrap();
        for (title, part, kind, weekdays) in [
            ("Read Walden", Part::Evening, Kind::Pages { target: 5, book_id: Some(walden) }, EVERY_DAY),
            ("Study", Part::Day, Kind::Minutes { target: 120, list_id: None }, 0b0011111),
            ("Plan the day", Part::Morning, Kind::Tick, EVERY_DAY),
            ("Exercise", Part::Morning, Kind::Tick, 0b0101011),
        ] {
            routines::add(&db, &Routine { id: 0, title: title.into(), part, kind, weekdays, goal_id: None, stopped: false }, day).unwrap();
        }
        reading::log_pages(&db, walden, 2, day).unwrap();
        routines::set_tick(&db, 3, day, true).unwrap();
        let study = tasks::add_list(&db, "Study").unwrap();
        for (title, quadrant, list_id, due) in [
            ("Plan the training weeks", 2, None, Some(feb(11))),
            ("Write the project page", 2, None, None),
            ("Hand in the lab report", 1, None, Some(feb(11))),
            ("Buy running shoes", 2, None, Some(feb(12))),
            ("Return the library books", 3, None, Some(feb(9))),
            ("Summarise chapter 3", 1, Some(study), Some(feb(13))),
            ("Sort old photos", 4, None, None),
        ] {
            tasks::add(&db, &TaskInput { title: title.into(), quadrant, list_id, due, goal_id: None }).unwrap();
        }
        for id in [1, 3] {
            tasks::set_star(&db, id, true).unwrap();
        }
        db
    }

    #[test]
    fn today_shows_routines_and_boxes() {
        let db = sample();
        let s = score::refresh_today(&db, feb(11)).unwrap();
        assert_eq!((s.kept, s.planned), (1, 6));
        assert_eq!(long_date(feb(11)), "Thursday, 11 February");
        let rows = routine_rows(&db, feb(11)).unwrap();
        let shown: Vec<_> = rows.iter().map(|r| (r.heading.as_str(), r.title.as_str(), r.amount, r.target)).collect();
        assert_eq!(
            shown,
            [("Morning", "Plan the day", 1, 1), ("", "Exercise", 0, 1), ("Day", "Study", 0, 120), ("Evening", "Read Walden", 2, 5)]
        );
        let boxes = boxes(&db, feb(11)).unwrap();
        assert_eq!(boxes.each_ref().map(Vec::len), [2, 3, 1, 1]);
        assert_eq!(boxes[1][0].title, "Plan the training weeks");
        assert!(boxes[2][0].late && !boxes[1][0].late);
    }

    #[test]
    fn pinned_rows() {
        let db = sample();
        let titles = |list| -> Vec<String> {
            let name = |r: &PinRow| if r.is_task { &r.task.title } else { &r.routine.title }.to_string();
            pin_rows(&db, list, feb(11)).unwrap().iter().map(name).collect()
        };
        let today = [
            "Hand in the lab report",
            "Plan the training weeks",
            "Return the library books",
            "Exercise",
            "Study",
            "Read Walden",
        ];
        assert_eq!(titles(PinnedList::Today), today, "starred or due by priority, then open routines");
        assert_eq!(titles(PinnedList::Own(1)), ["Summarise chapter 3"]);
        assert_eq!(titles(PinnedList::Inbox).len(), 6);
        let (names, lists) = pin_choices(&db).unwrap();
        assert_eq!(names, ["Today", "Inbox", "Next 7 days", "Study"]);
        assert_eq!(lists[3], PinnedList::Own(1));
    }

    #[test]
    fn lists_with_counts() {
        let db = sample();
        let rows = list_rows(&db, feb(11)).unwrap();
        let shown: Vec<_> = rows.iter().map(|r| (r.key, r.title.as_str(), r.heading.as_str(), r.count)).collect();
        let expected = [
            (PRIORITIES, "Priorities", "", 0),
            (INBOX, "Inbox", "", 6),
            (NEXT7, "Next 7 days", "", 5),
            (1, "Study", "My lists", 1),
            (DONE, "Done", "Finished", 0),
            (TRASH, "Trash", "", 0),
        ];
        assert_eq!(shown, expected);
        tasks::delete_list(&db, 1).unwrap();
        let rows = list_rows(&db, feb(11)).unwrap();
        assert_eq!((rows[3].title.as_str(), rows[3].heading.as_str()), ("", "My lists"), "Add list stays reachable");
    }

    #[test]
    fn week_lines_show_today_amounts() {
        let db = sample();
        let lines = week_lines(&db, feb(11)).unwrap();
        let study = lines.iter().find(|l| l.title == "Study").unwrap();
        assert_eq!((study.heading.as_str(), study.note.as_str(), study.amount.as_str()), ("Day", "120 min", "0/120"));
        assert_eq!(study.marks.iter().nth(3), Some(Mark::Open));
        assert_eq!(study.marks.iter().nth(5), Some(Mark::Off));
    }

    #[test]
    fn calendar_moves() {
        let day = |y, m, d| Day::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(moved(day(2027, 1, 31), 1, 0), day(2027, 2, 28));
        assert_eq!(moved(day(2027, 1, 1), -1, 0), day(2026, 12, 1));
        assert_eq!(moved(day(2027, 12, 31), 0, 1), day(2028, 1, 1));
        assert_eq!(moved(Day::MAX, 1, 1), Day::MAX, "stays where it is at the end of time");
        assert_eq!(from_date(to_date(day(2028, 2, 29))), day(2028, 2, 29));
    }

    #[test]
    fn year_squares() {
        let q1 = Quarter { year: 2027, q: 1 };
        let days = [
            DayScore { day: feb(9), kept: 0, planned: 0 },
            DayScore { day: feb(10), kept: 4, planned: 5 },
            DayScore { day: feb(11), kept: 1, planned: 6 },
        ];
        let cells = quarter_cells(q1, &days, feb(11));
        assert_eq!(cells.iter().take_while(|c| **c == Cell::Blank).count(), 4, "1 January 2027 is a Friday");
        assert_eq!(cells.len(), 4 + 90);
        let at = |d: Day| cells[4 + (d - q1.first_day()).num_days() as usize];
        assert_eq!(at(feb(12)), Cell::Future);
        assert_eq!(at(feb(9)), Cell::Empty);
        assert_eq!(at(feb(8)), Cell::Empty, "a day without a stored result");
        assert_eq!((at(feb(10)), at(feb(11))), (Cell::Band(3), Cell::Band(0)));
        let leap = Quarter { year: 2028, q: 1 };
        assert_eq!(quarter_cells(leap, &[], feb(11)).iter().filter(|c| **c != Cell::Blank).count(), 91);
        assert_eq!(day_at(q1, 0, 4), Some(q1.first_day()));
        assert_eq!(day_at(q1, 0, 3), None);
        assert_eq!(day_at(q1, 13, 6), None);
    }

    #[test]
    fn goal_rows_show_progress_and_the_next_quarter() {
        let db = sample();
        let year = Quarter { year: 2027, q: 0 };
        goals::add(&db, "Learn to play the piano", year, None).unwrap();
        assert_eq!(goal_rows(&db, year, feb(11)).unwrap()[0].r#move, "");
        assert_eq!(goal_rows(&db, year, Day::from_ymd_opt(2028, 1, 1).unwrap()).unwrap()[0].r#move, "Move to this year");
        let q1 = Quarter { year: 2027, q: 1 };
        goals::add(&db, "Finish the Walden once", q1, Some(1)).unwrap();
        let run = goals::add(&db, "Run a half marathon", q1, None).unwrap();
        let rows = goal_rows(&db, q1, feb(11)).unwrap();
        assert_eq!((rows[0].note.as_str(), rows[0].bar, rows[0].r#move.as_str()), ("212 of 604 pages", true, ""));
        assert_eq!((rows[1].note.as_str(), rows[1].bar), ("No tasks linked yet", false));
        let target = focus::Target { source: focus::Source::Free, list_id: None, goal_id: Some(run), title: "Run".into() };
        let s = focus::Session { row: None, target, started: 0, ended: 0, seconds: 65 * 60, note: String::new() };
        focus::save(&db, &s, feb(11)).unwrap();
        assert_eq!(goal_rows(&db, q1, feb(11)).unwrap()[1].note, "1:05 focus");
        let rows = goal_rows(&db, q1, Day::from_ymd_opt(2027, 4, 1).unwrap()).unwrap();
        assert_eq!(rows[0].r#move, "Move to this quarter");
    }

    #[test]
    fn a_closed_group_is_one_row_with_its_count() {
        let row = |title: &str, heading: &str| ListRow { title: title.into(), heading: heading.into(), ..Default::default() };
        let rows = || vec![row("Inbox", ""), row("Study", "My lists"), row("Home", ""), row("Done", "Finished"), row("Trash", "")];
        let open = fold(rows(), |_| false);
        assert_eq!(open.len(), 5);
        assert_eq!((open[1].inside, open[1].folded, open[3].inside), (2, false, 2));
        let closed = fold(rows(), |heading| heading == "My lists");
        let titles: Vec<&str> = closed.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(titles, ["Inbox", "", "Done", "Trash"]);
        assert_eq!((closed[1].heading.as_str(), closed[1].inside, closed[1].folded), ("My lists", 2, true));
        let none = fold(vec![row("", "My lists")], |_| false);
        assert_eq!(none[0].inside, 0, "a heading without rows");
    }

    #[test]
    fn day_line_adds_up_sessions() {
        let db = sample();
        score::refresh_today(&db, feb(11)).unwrap();
        for minutes in [25, 30] {
            let target = focus::Target { source: focus::Source::Free, list_id: None, goal_id: None, title: "Study".into() };
            let s = focus::Session { row: None, target, started: 0, ended: 0, seconds: minutes * 60, note: String::new() };
            focus::save(&db, &s, feb(11)).unwrap();
        }
        assert_eq!(day_line(&db, feb(11)).unwrap(), "Thursday, 11 February: 1 of 6 done. Focus: Study 55 min.");
        assert_eq!(day_line(&db, feb(3)).unwrap(), "Wednesday, 3 February: nothing planned.");
        assert_eq!(totals_line(&db, 2027).unwrap(), "0 hours focused, 2 pages read, 0 books finished");
    }

    #[test]
    fn choices_start_with_nothing_in_particular() {
        let db = sample();
        routines::ensure_day(&db, feb(11)).unwrap();
        let (names, targets) = focus_choices(&db, feb(11), &[]).unwrap();
        assert_eq!(names[..3], ["No subject", "Study", "Routine: Study"]);
        assert!(names.len() > 3 && names[3..].iter().all(|n| n.starts_with("Task: ")));
        assert!(!names.iter().any(|n| n.contains("Exercise")), "only a routine in minutes can take the time");
        assert_eq!(targets.len(), names.len());
        let sheet = targets.iter().find(|t| t.title == "Summarise chapter 3").unwrap();
        assert_eq!(sheet.list_id, Some(1), "a task takes its subject along");
    }

    #[test]
    fn a_finished_task_stays_a_choice_of_its_session() {
        let db = sample();
        let done = task_target(&tasks::get(&db, 1).unwrap().unwrap());
        tasks::set_done(&db, 1, Some(feb(11))).unwrap();
        let (_, targets) = focus_choices(&db, feb(11), &[done.clone(), done.clone(), Target::plain()]).unwrap();
        assert_eq!(targets.iter().filter(|t| t.same_as(&done)).count(), 1);
        let s = |target| focus::Session { row: Some(7), target, started: 33_000, ended: 0, seconds: 1500, note: String::new() };
        let local = |at| chrono::DateTime::from_timestamp(at, 0).unwrap().naive_utc();
        let rows = session_rows(&[s(Target::plain()), s(done)], &targets, None, local);
        assert_eq!((rows[0].pick as usize, rows[1].pick), (targets.len() - 1, 0), "the newest is on top");
        assert_eq!((rows[0].at.as_str(), rows[0].minutes.as_str()), ("09:10", "25 min"));
        assert_eq!(saved_text(&s(Target::plain())), "25 min saved");
        assert!(session_rows(&[s(Target::plain())], &targets, Some(7), local)[0].running);
    }

    #[test]
    fn a_routine_takes_its_subject_along() {
        let kind = Kind::Minutes { target: 60, list_id: Some(4) };
        let r = Routine { id: 9, title: "Study".into(), part: Part::Day, kind, weekdays: EVERY_DAY, goal_id: None, stopped: false };
        assert_eq!(routine_target(&r), Target { source: Source::Routine(9), list_id: Some(4), goal_id: None, title: "Study".into() });
    }

    #[test]
    fn times_and_bars() {
        assert_eq!([0, 59, 60, 125].map(time_text), ["0 min", "59 min", "1 h", "2 h 5 min"]);
        let all = bars([30, 0, 120, 0, 0, 0, 0], feb(8), feb(10));
        assert_eq!((all[0].part, all[2].part, all[2].now, all[0].label.as_str()), (0.25, 1.0, true, "Mon"));
        assert_eq!(bars([30, 0, 0, 0, 0, 0, 0], feb(8), feb(20))[0].part, 0.5, "half an hour is not a full bar");
        assert_eq!((all[0].hours.as_str(), all[2].hours.as_str(), hours(125)), ("0:30", "2:00", "2:05".into()));
        assert_eq!([0, 65, 6000].map(clock), ["00:00", "01:05", "100:00"]);
        assert_eq!(ring(0.0), "");
        assert_eq!(ring(0.25), "M100 0 A100 100 0 0 1 200.00 100.00");
        assert!(ring(1.0).contains(" 1 1 99.9"));
    }

    fn day_scores(first: Day, all: &[(u32, u32)]) -> Vec<DayScore> {
        all.iter().enumerate().map(|(i, s)| DayScore { day: first + Days::new(i as u64), kept: s.0, planned: s.1 }).collect()
    }

    #[test]
    fn a_week_of_rings() {
        let days = day_scores(feb(8), &[(4, 5), (0, 0), (3, 4), (1, 4)]);
        let week = home_days(&days, &[65, 0, 110, 0, 0, 0, 0], feb(8), 7, feb(11));
        let short = |i: usize| (week[i].name.as_str(), week[i].count.as_str(), week[i].focus.as_str(), week[i].band);
        assert_eq!(short(0), ("Mon", "4 of 5", "1:05 focus", 3));
        assert_eq!(short(1), ("Tue", "", "", -1), "no plan, no count");
        assert_eq!((short(3), week[3].part), (("Today", "1 of 4", "", 1), 0.25));
        assert_eq!(short(4), ("Fri", "", "", -1));
        assert_eq!(week.iter().map(|d| (d.now, d.future)).collect::<Vec<_>>()[2..5], [(false, false), (true, false), (false, true)]);
        assert_eq!(
            [1, 2, 3, 4].map(|i| week[i].words.to_string()),
            ["Tue, 9 February: nothing planned", "Wed, 10 February: 3 of 4 done, 1:50 focus", "Today, 11 February: 1 of 4 done", "Fri, 12 February"]
        );
    }

    #[test]
    fn five_weeks_end_with_this_one() {
        let first = feb(8) - Days::new(28);
        let days = home_days(&day_scores(first, &[(1, 1)]), &[], first, 35, feb(11));
        assert_eq!((days.len(), first.weekday(), days[0].name.as_str(), days[0].band), (35, chrono::Weekday::Mon, "11", 3));
        assert_eq!((days[31].name.as_str(), days[31].now, days[34].future), ("11", true, true));
    }

    #[test]
    fn the_week_in_words() {
        let say = |all: &[(u32, u32)], today| {
            let (bold, rest) = week_text(&day_scores(feb(8), all), feb(today));
            format!("{bold}|{rest}")
        };
        assert_eq!(say(&[(5, 5), (4, 5), (5, 5), (0, 5)], 11), "3 good days so far.|4 more and today is one too.");
        assert_eq!(say(&[(5, 5), (4, 5), (4, 5)], 10), "3 good days so far.|Today is one of them.");
        assert_eq!(say(&[(5, 5), (1, 5)], 9), "1 good day so far.|3 more and today is one too.");
        assert_eq!(say(&[(1, 5), (5, 5)], 9), "1 good day so far.|It is today.");
        assert_eq!(say(&[(1, 5), (0, 5)], 9), "No good day yet this week.|4 more and today is the first.");
        assert_eq!(say(&[(5, 5), (0, 0)], 9), "1 good day so far.|");
        assert_eq!(say(&[(0, 5)], 8), "Your first ring fills today.|");
        assert_eq!(say(&[], 8), "Your first ring fills today.|");
        assert_eq!(say(&[(5, 5), (5, 5), (5, 5), (5, 5), (5, 5), (5, 5), (5, 5), (0, 2)], 15), "No good day yet this week.|2 more and today is the first.");
    }

    #[test]
    fn five_weeks_in_words() {
        let say = |all: &[(u32, u32)]| weeks_text(&day_scores(feb(8), all), feb(8) - Days::new(28)).0;
        assert_eq!([say(&[]), say(&[(5, 5)]), say(&[(5, 5), (1, 5), (4, 5)])], ["No good day yet.", "1 good day.", "2 good days."]);
        assert_eq!(weeks_text(&day_scores(feb(8), &[(1, 1)]), feb(9)).0, "No good day yet.", "only the days in sight count");
    }

    #[test]
    fn next_has_only_open_items() {
        let db = sample();
        let titles = || next_rows(&db, feb(11)).unwrap().iter().map(|r| format!("{}{}", r.task.title, r.routine.title)).collect::<Vec<_>>();
        assert_eq!(titles(), ["Hand in the lab report", "Plan the training weeks", "Exercise", "Study", "Read Walden"]);
        tasks::set_done(&db, 1, Some(feb(11))).unwrap();
        routines::set_tick(&db, 4, feb(11), true).unwrap();
        assert_eq!(titles(), ["Hand in the lab report", "Study", "Read Walden"]);
    }

    #[test]
    fn goals_of_this_quarter_that_are_open() {
        let db = open_memory();
        let add = |title: &str, q| goals::add(&db, title, Quarter { year: 2027, q }, None).unwrap();
        let (reached, _) = (add("Pass the exam", 1), add("Run a half marathon", 1));
        add("Learn to swim", 2);
        add("Read 12 books", 0);
        goals::set_done(&db, reached, Some(feb(10))).unwrap();
        let shown: Vec<_> = home_goals(&db, feb(11)).unwrap().iter().map(|g| (g.title.to_string(), g.tint)).collect();
        assert_eq!(shown, [("Run a half marathon".into(), 1)]);
    }

    #[test]
    fn figures_name_week_and_month() {
        let db = open_memory();
        let words = |f: Vec<Figure>| f.iter().map(|f| format!("{}|{}", f.value, f.words)).collect::<Vec<_>>();
        assert_eq!(
            words(figures(&db, &[], 0, feb(8)).unwrap()),
            ["0 days in a row|half the plan or more. Best: 0", "0 min|focus this week", "0 min|focus in February", "0|No goals for this week yet"]
        );
        let target = Target { source: Source::Free, list_id: None, goal_id: None, title: "s".into() };
        focus::save(&db, &focus::Session { row: None, target, started: 0, ended: 0, seconds: 7500, note: String::new() }, feb(2)).unwrap();
        goals::add_week(&db, "Call home").unwrap();
        assert_eq!(
            words(figures(&db, &day_scores(feb(8), &[(1, 1)]), 65, feb(8)).unwrap()),
            ["1 day in a row|half the plan or more. Best: 1", "1 h 5 min|focus this week", "2 h 5 min|focus in February", "0 of 1|weekly goals reached"]
        );
    }

    #[test]
    fn note_dates() {
        let local = |at| chrono::DateTime::from_timestamp(at, 0).unwrap().naive_utc();
        let at = |d: u32, h| feb(d).and_hms_opt(h, 5, 0).unwrap().and_utc().timestamp();
        let all = [(3, 11, 9), (2, 10, 23), (1, 2, 12)].map(|(id, d, h)| notes::Note { id, text: "Milk\n2 l".into(), changed: at(d, h) });
        let rows = note_rows(&all, feb(11), local);
        assert_eq!(rows.iter().map(|r| r.at.as_str()).collect::<Vec<_>>(), ["Today, 09:05", "Yesterday", "2 Feb"]);
        assert_eq!((rows[0].title.as_str(), rows[0].text.as_str()), ("Milk", "2 l"));
    }

    #[test]
    fn the_shortcut_texts_follow_its_state() {
        let keys = Keys::DEFAULT;
        let other = Keys { alt: true, key: b'K' };
        let words = |state| quick_words(state, keys);
        assert_eq!(words(Quick::Off), ("Off. You can still open quick add from the tray icon.".into(), false));
        assert_eq!(words(Quick::Ours), ("Add a task from any app. Click the keys to change them.".into(), false));
        let wait = "Hold Shift and Ctrl or Alt, then press a letter, Space or F1 to F11. Esc cancels.";
        assert_eq!(words(Quick::Waiting), (wait.into(), false));
        assert_eq!(words(Quick::Refused("Why.")), ("Why.".into(), true));
        assert_eq!(words(Quick::InUse(other)), ("Another app already uses Alt+Shift+K.".into(), true));
        assert_eq!(words(Quick::Taken), ("Another app already uses Ctrl+Shift+Space.".into(), true));
        assert_eq!(quick_tray(Quick::Ours, keys), "Quick add\tCtrl+Shift+Space");
        assert_eq!(quick_tray(Quick::Off, keys), "Quick add");
        assert_eq!(quick_tray(Quick::Taken, keys), "Quick add (shortcut in use by another app)");
    }

    #[test]
    fn a_copy_shows_its_day_and_time() {
        let d = |y, m, d| Day::from_ymd_opt(y, m, d).unwrap();
        let today = d(2027, 1, 1);
        assert_eq!(copy_text(d(2026, 12, 30).and_hms_opt(8, 12, 0).unwrap(), today), "30 December, 08:12");
        assert_eq!(copy_text(d(2025, 12, 30).and_hms_opt(8, 12, 0).unwrap(), today), "30 December 2025, 08:12");
        // The file was written anew later, for example by a sync tool: only its name is right.
        assert_eq!(copy_row(d(2026, 11, 17), Some(std::time::SystemTime::now()), today).text, "17 November 2026");
    }

    #[test]
    fn the_check_says_how_it_went() {
        let at = Day::from_ymd_opt(2027, 1, 1).unwrap().and_hms_opt(9, 14, 0).unwrap();
        let today = at.date();
        assert_eq!(check_text(Check::Nothing, today), "");
        assert_eq!(check_text(Check::Running, today), "Checking\u{2026}");
        assert_eq!(check_text(Check::Newest(at), today), "You are up to date. Checked today at 09:14.");
        let later = today + Days::new(1);
        assert_eq!(check_text(Check::Newest(at), later), "You are up to date. Checked on 1 January, 09:14.");
        let night = later.and_hms_opt(1, 30, 0).unwrap();
        assert_eq!(check_text(Check::Newest(night), today), "You are up to date. Checked today at 01:30.");
        assert_eq!(check_text(Check::Failed, today), "Could not check for updates. Check your connection and try again.");
    }
}
