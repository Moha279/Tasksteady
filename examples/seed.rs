//! Fills a new database for trying out and measuring: cargo run --example seed -- <file> [large]

use chrono::{Days, Local, NaiveTime};
use tasksteady::day::{Quarter, logical_day, week_start};
use tasksteady::focus::{Session, Source, Target};
use tasksteady::reading::NewBook;
use tasksteady::routines::{EVERY_DAY, Kind, Part, Routine};
use tasksteady::tasks::TaskInput;
use tasksteady::{db, focus, goals, notes, reading, review, routines, score, tasks};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("name the file to create")?;
    let large = args.next().is_some();
    if std::path::Path::new(&path).exists() {
        return Err("this file already exists".into());
    }
    let today = logical_day(Local::now().naive_local());
    let start = today - Days::new(if large { 365 } else { 45 });
    let db = db::open(path.as_ref(), start).map_err(|e| format!("{e:?}"))?;
    db.conn.execute_batch("PRAGMA synchronous = OFF")?;

    let book = |title: &str, total, page| NewBook { title: title.into(), total, page, per_day: None };
    let math = tasks::add_list(&db, "Math")?;
    let physics = tasks::add_list(&db, "Physics")?;
    let walden = reading::add_book(&db, &book("Walden", 352, 120), start)?;
    reading::add_book(&db, &book("Meditations", 256, 90), start)?;
    for (title, part, kind, weekdays) in [
        ("Plan the day", Part::Morning, Kind::Tick, EVERY_DAY),
        ("Exercise", Part::Morning, Kind::Tick, EVERY_DAY),
        ("Study", Part::Day, Kind::Minutes { target: 60, list_id: Some(math) }, EVERY_DAY),
        ("Read Walden", Part::Evening, Kind::Pages { target: 5, book_id: Some(walden) }, EVERY_DAY),
    ] {
        routines::add(&db, &Routine { id: 0, title: title.into(), part, kind, weekdays, goal_id: None, stopped: false }, start)?;
    }
    if large {
        for n in 0..6 {
            let title = format!("Routine number {n}");
            let r = Routine { id: 0, title, part: Part::Day, kind: Kind::Tick, weekdays: EVERY_DAY, goal_id: None, stopped: false };
            routines::add(&db, &r, start)?;
        }
        for n in 0..3 {
            reading::add_book(&db, &book(&format!("Book number {n}"), 300, 20 * n), start)?;
        }
    }
    for (i, day) in start.iter_days().take_while(|d| *d <= today).enumerate() {
        routines::ensure_day(&db, day)?;
        routines::set_tick(&db, 1, day, true)?;
        routines::set_tick(&db, 2, day, i % 5 != 3 && day != today)?;
        let at = |hour| day.and_time(NaiveTime::from_hms_opt(hour, 5, 0).unwrap()).and_local_timezone(Local).earliest();
        let focus = |hour, source, list_id, title: &str, minutes: u32| {
            let started = at(hour).map_or(0, |t| t.timestamp());
            let target = Target { source, list_id, goal_id: None, title: title.into() };
            let ended = started + i64::from(minutes) * 60;
            focus::save(&db, &Session { row: None, target, started, ended, seconds: minutes * 60, note: String::new() }, day)
        };
        if i % 7 != 2 {
            focus(9, Source::Routine(3), Some(math), "Study", if day == today { 40 } else { 45 + i as u32 * 13 % 50 })?;
        }
        if i % 3 != 1 {
            focus(11, Source::Free, Some(physics), "Physics", 25 + i as u32 * 7 % 40)?;
        }
        if day == today {
            focus(12, Source::Free, None, "Focus", 25)?;
        }
        if !large {
            reading::log_pages(&db, walden, if day == today { 2 } else if i % 4 == 1 { 1 } else { 5 }, day)?;
        }
        score::refresh_today(&db, day)?;
    }

    let q = Quarter::of(today);
    let race = goals::add(&db, "Run a half marathon", q, None)?;
    let site = goals::add(&db, "Portfolio website is online", q, None)?;
    let read = goals::add(&db, "Finish Walden", q, Some(walden))?;
    for (id, goal) in [(2, race), (4, read)] {
        routines::update(&db, &Routine { goal_id: Some(goal), ..routines::get(&db, id)? }, today)?;
    }
    goals::add(&db, "Learn to play the piano", Quarter { q: 0, ..q }, None)?;
    for title in ["Run three times", "Finish the project page", "Repeat chapter 3", "Call grandma"] {
        goals::add_week(&db, title)?;
    }
    goals::set_week_done(&db, 3, Some(today))?;
    let monday = week_start(today);
    review::set_notes(&db, monday - Days::new(7), "Mornings work better for studying than nights.", "Put the phone in another room.")?;
    review::set_notes(&db, monday - Days::new(14), "", "Choose the tasks for the day the evening before.")?;
    for title in ["See the northern lights", "Build my own desk", "Learn to sail"] {
        goals::add_wish(&db, title)?;
    }
    let after = |days| Some(today + Days::new(days));
    for (title, quadrant, list_id, due, goal_id) in [
        ("Plan the training weeks", 2, None, after(0), Some(race)),
        ("Write the project page", 2, None, None, Some(site)),
        ("Hand in the lab report", 1, None, after(0), None),
        ("Buy running shoes", 2, None, after(1), Some(race)),
        ("Return the library books", 3, None, Some(today - Days::new(2)), None),
        ("Summarise chapter 3", 1, Some(math), after(2), None),
        ("Sort old photos", 4, None, None, None),
    ] {
        tasks::add(&db, &TaskInput { title: title.into(), quadrant, list_id, due, goal_id })?;
    }
    for id in [1, 3] {
        tasks::set_star(&db, id, true)?;
    }
    if large {
        for n in 0..493 {
            let title = format!("Task number {n} with a name of ordinary length");
            let t = TaskInput { title, quadrant: (n % 4) as u8 + 1, list_id: None, due: after(n % 40), goal_id: None };
            tasks::add(&db, &t)?;
        }
    }
    for text in [
        "Idea for the garden\nHerbs next to the kitchen door: basil, thyme and mint.",
        "Shopping list\noats\ncoffee\ntwo lemons\ndish soap",
        "Lab moved to room B 14\nThursday at 10. Bring the safety glasses and the printed sheet.",
        "https://en.wikipedia.org/wiki/Pomodoro_Technique",
    ] {
        let now = Local::now().timestamp();
        let id = notes::add(&db, now)?;
        notes::set_text(&db, id, text, now)?;
    }
    score::refresh_today(&db, today)?;
    Ok(())
}
