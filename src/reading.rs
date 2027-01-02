use crate::day::Quarter;
use crate::db::{Day, Db, refused};
use crate::routines::{self, EVERY_DAY, Kind, Part, Routine};
use rusqlite::{OptionalExtension, Result, params};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Book {
    pub id: i64,
    pub title: String,
    pub total: u32,
    pub page: u32,
    pub finished: Option<Day>,
}

pub struct NewBook {
    pub title: String,
    pub total: u32,
    pub page: u32,
    /// Creates a daily routine when set.
    pub per_day: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Logged {
    pub added: u32,
    pub finished: bool,
}

pub fn add_book(db: &Db, b: &NewBook, today: Day) -> Result<i64> {
    if b.page >= b.total {
        return Err(refused("the current page must be lower than the total"));
    }
    let tx = db.conn.unchecked_transaction()?;
    tx.execute("INSERT INTO book(title, total, page) VALUES(?1, ?2, ?3)", params![b.title, b.total, b.page])?;
    let id = tx.last_insert_rowid();
    if let Some(target) = b.per_day.filter(|p| *p > 0) {
        let routine = Routine {
            id: 0,
            title: format!("Read {}", b.title),
            part: Part::Evening,
            kind: Kind::Pages { target, book_id: Some(id) },
            weekdays: EVERY_DAY,
            goal_id: None,
            stopped: false,
        };
        routines::add(db, &routine, today)?;
    }
    tx.commit()?;
    Ok(id)
}

pub fn books(db: &Db, finished: bool) -> Result<Vec<Book>> {
    let mut query = db.conn.prepare_cached(
        "SELECT id, title, total, page, finished_day FROM book WHERE (finished_day IS NOT NULL) = ?1
         ORDER BY finished_day DESC, id",
    )?;
    let rows = query.query_map([finished], |r| {
        Ok(Book { id: r.get(0)?, title: r.get(1)?, total: r.get(2)?, page: r.get(3)?, finished: r.get(4)? })
    })?;
    rows.collect()
}

pub fn log_pages(db: &Db, id: i64, pages: u32, today: Day) -> Result<Logged> {
    let (total, page) = numbers(db, id)?;
    if page >= total {
        return Ok(Logged { added: 0, finished: false });
    }
    let added = pages.min(total - page);
    let tx = db.conn.unchecked_transaction()?;
    let finished = move_to(db, id, page + added, today)?;
    tx.commit()?;
    Ok(Logged { added, finished })
}

/// What logging pages can change, as it was before.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Before {
    book: i64,
    day: Day,
    page: u32,
    finished: Option<Day>,
    /// None: nothing was read that day yet.
    pages: Option<u32>,
    /// The routines of the book: whether each was stopped, and its target that day.
    routines: Vec<(i64, bool, Option<u32>)>,
    open_goals: Vec<i64>,
}

pub fn before(db: &Db, book: i64, day: Day) -> Result<Before> {
    let (page, finished) =
        db.conn.query_row("SELECT page, finished_day FROM book WHERE id = ?1", [book], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let pages = "SELECT pages FROM book_day WHERE book_id = ?1 AND day = ?2";
    let routines = "SELECT r.id, r.stopped, d.target FROM routine r LEFT JOIN routine_day d ON d.routine_id = r.id AND d.day = ?2
                    WHERE r.book_id = ?1";
    let goals = "SELECT id FROM goal WHERE book_id = ?1 AND done_day IS NULL";
    Ok(Before {
        book,
        day,
        page,
        finished,
        pages: db.conn.query_row(pages, params![book, day], |r| r.get(0)).optional()?,
        routines: db
            .conn
            .prepare(routines)?
            .query_map(params![book, day], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_>>()?,
        open_goals: db.conn.prepare(goals)?.query_map([book], |r| r.get(0))?.collect::<Result<_>>()?,
    })
}

/// Takes back `logged` pages. Returns false and changes nothing when the book or the day is another one by now.
pub fn take_back(db: &Db, b: &Before, logged: u32, today: Day) -> Result<bool> {
    let now = "SELECT page, finished_day FROM book WHERE id = ?1";
    let now: Option<(u32, Option<Day>)> = db.conn.query_row(now, [b.book], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let Some((page, finished)) = now.filter(|(page, _)| *page == b.page + logged && today == b.day) else { return Ok(false) };
    let tx = db.conn.unchecked_transaction()?;
    if finished != b.finished {
        tx.execute(
            "DELETE FROM book_finish WHERE rowid = (SELECT MAX(f.rowid) FROM book_finish f, book b
             WHERE b.id = ?1 AND f.title = b.title AND f.day = b.finished_day)",
            [b.book],
        )?;
        for (id, stopped, target) in &b.routines {
            tx.execute("UPDATE routine SET stopped = ?2 WHERE id = ?1", params![id, stopped])?;
            tx.execute("UPDATE routine_day SET target = COALESCE(?3, target) WHERE routine_id = ?1 AND day = ?2", params![id, b.day, target])?;
        }
        for id in &b.open_goals {
            tx.execute("UPDATE goal SET done_day = NULL WHERE id = ?1", [id])?;
        }
    }
    tx.execute("UPDATE book SET page = ?2, finished_day = ?3 WHERE id = ?1", params![b.book, page - logged, b.finished])?;
    match b.pages {
        Some(n) => tx.execute("UPDATE book_day SET pages = ?3 WHERE book_id = ?1 AND day = ?2", params![b.book, b.day, n])?,
        None => tx.execute("DELETE FROM book_day WHERE book_id = ?1 AND day = ?2", params![b.book, b.day])?,
    };
    routines::sync_pages(db, b.day)?;
    tx.commit()?;
    Ok(true)
}

/// Edits a book. A different page changes today's count, which never drops below zero.
pub fn change_book(db: &Db, id: i64, title: &str, total: u32, page: u32, today: Day) -> Result<Logged> {
    if total == 0 || page > total {
        return Err(refused("the current page must not be above the total"));
    }
    let before = numbers(db, id)?.1;
    let tx = db.conn.unchecked_transaction()?;
    let (old_title, finished): (String, Option<Day>) =
        tx.query_row("SELECT title, finished_day FROM book WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    tx.execute("UPDATE book SET title = ?2, total = ?3 WHERE id = ?1", params![id, title, total])?;
    if let Some(day) = finished {
        tx.execute("UPDATE book_finish SET title = ?2 WHERE title = ?1 AND day = ?3", params![old_title, title, day])?;
        if page == total {
            tx.execute("UPDATE book SET page = ?2 WHERE id = ?1", params![id, page])?;
            tx.commit()?;
            return Ok(Logged { added: 0, finished: false });
        }
        // The last page was a mistake, so the book is being read again.
        tx.execute("DELETE FROM book_finish WHERE title = ?1 AND day = ?2", params![title, day])?;
        tx.execute("UPDATE book SET finished_day = NULL WHERE id = ?1", [id])?;
        tx.execute("UPDATE routine SET stopped = 0 WHERE book_id = ?1", [id])?;
        tx.execute("UPDATE goal SET done_day = NULL WHERE book_id = ?1 AND done_day = ?2", params![id, day])?;
        tx.execute(
            "UPDATE routine_day SET target = (SELECT target FROM routine WHERE id = routine_id)
             WHERE day = ?2 AND routine_id IN (SELECT id FROM routine WHERE book_id = ?1)",
            params![id, today],
        )?;
    }
    let finished = move_to(db, id, page, today)?;
    tx.commit()?;
    Ok(Logged { added: page.saturating_sub(before), finished })
}

fn numbers(db: &Db, id: i64) -> Result<(u32, u32)> {
    db.conn.query_row("SELECT total, page FROM book WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
}

/// Returns true when this reaches the last page.
fn move_to(db: &Db, id: i64, page: u32, today: Day) -> Result<bool> {
    let (total, before) = numbers(db, id)?;
    db.conn.execute("UPDATE book SET page = ?2 WHERE id = ?1", params![id, page])?;
    let change = page as i64 - before as i64;
    db.conn.execute(
        "INSERT INTO book_day(book_id, day, pages) VALUES(?1, ?2, MAX(0, ?3))
         ON CONFLICT(book_id, day) DO UPDATE SET pages = MAX(0, pages + ?3)",
        params![id, today, change],
    )?;
    routines::sync_pages(db, today)?;
    if page < total {
        return Ok(false);
    }
    db.conn.execute("UPDATE book SET finished_day = ?2 WHERE id = ?1", params![id, today])?;
    db.conn.execute("INSERT INTO book_finish(title, day) SELECT title, ?2 FROM book WHERE id = ?1", params![id, today])?;
    // Without a page read today, the book is over and there is nothing left to do.
    db.conn.execute(
        "DELETE FROM routine_day WHERE day = ?2 AND amount = 0 AND routine_id IN (SELECT id FROM routine WHERE book_id = ?1)",
        params![id, today],
    )?;
    // Fewer pages than the daily target were left, so reading them all keeps the day.
    db.conn.execute(
        "UPDATE routine_day SET target = MIN(target, amount)
         WHERE day = ?2 AND routine_id IN (SELECT id FROM routine WHERE book_id = ?1)",
        params![id, today],
    )?;
    routines::stop_for_book(db, id)?;
    // "Read again" sets the page back to 0, so the goal has to remember that it was reached.
    let now = Quarter::of(today);
    db.conn.execute(
        "UPDATE goal SET done_day = ?2 WHERE book_id = ?1 AND done_day IS NULL AND (year, quarter) <= (?3, ?4)",
        params![id, today, now.year, now.q],
    )?;
    Ok(true)
}

/// Starts a finished book from the beginning, together with its routine.
pub fn read_again(db: &Db, id: i64, today: Day) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;
    tx.execute("UPDATE book SET page = 0, finished_day = NULL WHERE id = ?1", [id])?;
    tx.execute("UPDATE routine SET stopped = 0 WHERE book_id = ?1", [id])?;
    routines::ensure_day(db, today)?;
    tx.commit()
}

/// Its routine stops. Past days stay as they were.
pub fn delete_book(db: &Db, id: i64, today: Day) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;
    routines::stop_for_book(db, id)?;
    tx.execute(
        "DELETE FROM routine_day WHERE day = ?2 AND amount < target
         AND routine_id IN (SELECT id FROM routine WHERE book_id = ?1)",
        params![id, today],
    )?;
    tx.execute("DELETE FROM book WHERE id = ?1", [id])?;
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory;
    use crate::day::Quarter;
    use crate::goals;
    use crate::routines::{EVERY_DAY, Kind, Mark, Part, due_on, ensure_day, week};

    fn feb(d: u32) -> Day {
        Day::from_ymd_opt(2027, 2, d).unwrap()
    }

    fn book(title: &str, total: u32, page: u32, per_day: Option<u32>) -> NewBook {
        NewBook { title: title.into(), total, page, per_day }
    }

    fn walden(db: &Db) -> i64 {
        add_book(db, &book("Walden", 604, 212, Some(5)), feb(11)).unwrap()
    }

    fn amount(db: &Db, d: u32) -> u32 {
        due_on(db, feb(d)).unwrap()[0].amount
    }

    fn page(db: &Db, id: i64) -> u32 {
        books(db, false).unwrap().into_iter().find(|b| b.id == id).unwrap().page
    }

    #[test]
    fn add_book_with_daily_pages_creates_routine() {
        let db = open_memory();
        let id = add_book(&db, &book("Emma", 431, 20, Some(10)), feb(11)).unwrap();
        let r = due_on(&db, feb(11)).unwrap().remove(0).routine;
        assert_eq!((r.title.as_str(), r.part, r.weekdays), ("Read Emma", Part::Evening, EVERY_DAY));
        assert_eq!(r.kind, Kind::Pages { target: 10, book_id: Some(id) });
        add_book(&db, &book("Meditations", 296, 0, None), feb(11)).unwrap();
        assert_eq!(due_on(&db, feb(11)).unwrap().len(), 1);
    }

    #[test]
    fn log_updates_page_and_routine() {
        let db = open_memory();
        let id = walden(&db);
        assert_eq!(log_pages(&db, id, 3, feb(11)).unwrap(), Logged { added: 3, finished: false });
        assert_eq!((page(&db, id), amount(&db, 11)), (215, 3));
        log_pages(&db, id, 2, feb(11)).unwrap();
        assert!(due_on(&db, feb(11)).unwrap()[0].done);
    }

    #[test]
    fn log_stops_at_last_page() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 601, Some(5)), feb(11)).unwrap();
        let q = Quarter::of(feb(11));
        for (quarter, title) in [(q.q, "Finish the Walden once"), (q.q + 1, "Again")] {
            db.conn
                .execute("INSERT INTO goal(title, year, quarter, book_id) VALUES(?1, 2027, ?2, ?3)", params![title, quarter, id])
                .unwrap();
        }
        assert_eq!(log_pages(&db, id, 5, feb(11)).unwrap(), Logged { added: 3, finished: true });
        assert!(books(&db, false).unwrap().is_empty());
        assert_eq!(books(&db, true).unwrap()[0].finished, Some(feb(11)));
        assert!(due_on(&db, feb(11)).unwrap()[0].done, "nothing is left to read, so today is kept");
        ensure_day(&db, feb(12)).unwrap();
        assert!(due_on(&db, feb(12)).unwrap().is_empty());
        let finished: i64 = db.conn.query_row("SELECT count(*) FROM book_finish", [], |r| r.get(0)).unwrap();
        assert_eq!(finished, 1);
        let done: Vec<Option<Day>> = db
            .conn
            .prepare("SELECT done_day FROM goal ORDER BY quarter")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_>>()
            .unwrap();
        assert_eq!(done, [Some(feb(11)), None], "only a goal whose quarter has begun is reached");
    }

    #[test]
    fn correction_never_goes_below_zero() {
        let db = open_memory();
        let id = walden(&db);
        log_pages(&db, id, 5, feb(11)).unwrap();
        change_book(&db, id, "Walden", 604, 197, feb(11)).unwrap();
        assert_eq!((page(&db, id), amount(&db, 11)), (197, 0));
        change_book(&db, id, "Walden", 604, 200, feb(11)).unwrap();
        assert_eq!(amount(&db, 11), 3);
    }

    #[test]
    fn change_book_checks_numbers() {
        let db = open_memory();
        let id = walden(&db);
        assert!(change_book(&db, id, "Walden", 0, 0, feb(11)).is_err());
        assert!(change_book(&db, id, "Walden", 100, 101, feb(11)).is_err());
        assert_eq!(page(&db, id), 212);
        assert!(change_book(&db, id, "Walden", 604, 604, feb(11)).unwrap().finished);
    }

    #[test]
    fn read_again_starts_at_zero_and_restarts_routine() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 600, Some(5)), feb(11)).unwrap();
        log_pages(&db, id, 4, feb(11)).unwrap();
        read_again(&db, id, feb(12)).unwrap();
        assert_eq!((page(&db, id), amount(&db, 12)), (0, 0));
    }

    #[test]
    fn add_book_rejects_bad_numbers() {
        let db = open_memory();
        assert!(add_book(&db, &book("Empty", 0, 0, None), feb(11)).is_err());
        assert!(add_book(&db, &book("Read", 100, 100, None), feb(11)).is_err());
        assert!(books(&db, false).unwrap().is_empty());
    }

    #[test]
    fn editing_a_finished_book() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 600, Some(5)), feb(11)).unwrap();
        log_pages(&db, id, 4, feb(11)).unwrap();
        let finishes = || -> i64 { db.conn.query_row("SELECT count(*) FROM book_finish", [], |r| r.get(0)).unwrap() };
        assert!(!change_book(&db, id, "Walden, new edition", 604, 604, feb(12)).unwrap().finished, "a new name is not a second finish");
        assert_eq!((finishes(), books(&db, true).unwrap()[0].finished), (1, Some(feb(11))));
        change_book(&db, id, "Walden, new edition", 604, 590, feb(12)).unwrap();
        assert_eq!((finishes(), page(&db, id)), (0, 590), "a lower page takes the finish back");
        ensure_day(&db, feb(13)).unwrap();
        assert_eq!(due_on(&db, feb(13)).unwrap().len(), 1);
    }

    #[test]
    fn opening_a_finished_book_again_takes_back_its_goal_and_todays_target() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 601, Some(5)), feb(11)).unwrap();
        let goal = goals::add(&db, "Finish Walden", Quarter::of(feb(11)), Some(id)).unwrap();
        log_pages(&db, id, 3, feb(11)).unwrap();
        assert_eq!(goals::get(&db, goal).unwrap().done_day, Some(feb(11)));
        change_book(&db, id, "Walden", 650, 604, feb(11)).unwrap();
        assert_eq!(goals::get(&db, goal).unwrap().done_day, None);
        let today = due_on(&db, feb(11)).unwrap().remove(0);
        assert_eq!((today.amount, today.target), (3, 5));
    }

    #[test]
    fn a_goal_reached_before_the_book_was_finished_stays_reached() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 601, Some(5)), feb(11)).unwrap();
        let goal = goals::add(&db, "Read half", Quarter::of(feb(11)), Some(id)).unwrap();
        goals::set_done(&db, goal, Some(feb(9))).unwrap();
        log_pages(&db, id, 3, feb(11)).unwrap();
        change_book(&db, id, "Walden", 650, 604, feb(11)).unwrap();
        assert_eq!(goals::get(&db, goal).unwrap().done_day, Some(feb(9)));
    }

    #[test]
    fn a_book_that_ends_without_reading_leaves_nothing_to_do() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 300, 200, Some(5)), feb(11)).unwrap();
        assert!(change_book(&db, id, "Walden", 200, 200, feb(11)).unwrap().finished);
        assert!(due_on(&db, feb(11)).unwrap().is_empty());
    }

    fn read_daily(id: i64, title: &str, book: i64) -> Routine {
        let kind = Kind::Pages { target: 5, book_id: Some(book) };
        Routine { id, title: title.into(), part: Part::Evening, kind, weekdays: EVERY_DAY, goal_id: None, stopped: false }
    }

    #[test]
    fn a_stopped_routine_goes_on_with_another_book_or_measure() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 601, Some(5)), feb(8)).unwrap();
        let next = add_book(&db, &book("Meditations", 296, 0, None), feb(8)).unwrap();
        let routine = due_on(&db, feb(8)).unwrap()[0].routine.id;
        for change in [read_daily(routine, "Read", next), Routine { kind: Kind::Tick, ..read_daily(routine, "Read", next) }] {
            db.conn.execute("UPDATE routine SET book_id = ?1, kind = 'pages', stopped = 0", [id]).unwrap();
            db.conn.execute("UPDATE book SET page = 601, finished_day = NULL WHERE id = ?1", [id]).unwrap();
            log_pages(&db, id, 3, feb(8)).unwrap();
            ensure_day(&db, feb(9)).unwrap();
            assert!(routines::get(&db, routine).unwrap().stopped);
            routines::update(&db, &change, feb(9)).unwrap();
            assert!(!routines::get(&db, routine).unwrap().stopped);
            assert_eq!(due_on(&db, feb(9)).unwrap().len(), 1);
        }
    }

    #[test]
    fn a_new_name_keeps_the_day_the_book_was_finished() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 601, Some(5)), feb(11)).unwrap();
        log_pages(&db, id, 3, feb(11)).unwrap();
        let routine = due_on(&db, feb(11)).unwrap()[0].routine.id;
        routines::update(&db, &read_daily(routine, "Read in bed", id), feb(11)).unwrap();
        let today = due_on(&db, feb(11)).unwrap().remove(0);
        assert_eq!((today.routine.title.as_str(), today.done), ("Read in bed", true));
        ensure_day(&db, feb(12)).unwrap();
        assert!(due_on(&db, feb(12)).unwrap().is_empty(), "the book is still finished");
    }

    /// Everything that logging pages can change.
    fn state(db: &Db) -> Vec<String> {
        let rows = |sql: &str| -> Vec<String> {
            db.conn.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_>>().unwrap()
        };
        [
            "SELECT concat_ws(' ', 'book', id, page, finished_day) FROM book ORDER BY id",
            "SELECT concat_ws(' ', 'pages', book_id, day, pages) FROM book_day ORDER BY id",
            "SELECT concat_ws(' ', 'finish', title, day) FROM book_finish ORDER BY title, day",
            "SELECT concat_ws(' ', 'routine', id, stopped) FROM routine ORDER BY id",
            "SELECT concat_ws(' ', 'day', routine_id, day, amount, target) FROM routine_day ORDER BY routine_id, day",
            "SELECT concat_ws(' ', 'goal', id, done_day) FROM goal ORDER BY id",
        ]
        .into_iter()
        .flat_map(rows)
        .collect()
    }

    #[test]
    fn logged_pages_can_be_taken_back() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 330, 212, Some(15)), feb(11)).unwrap();
        for pages in [15, 4] {
            let (old, b) = (state(&db), before(&db, id, feb(11)).unwrap());
            let logged = log_pages(&db, id, pages, feb(11)).unwrap().added;
            assert!(take_back(&db, &b, logged, feb(11)).unwrap());
            assert_eq!(state(&db), old);
            log_pages(&db, id, pages, feb(11)).unwrap();
        }
    }

    #[test]
    fn taking_back_the_last_page_opens_the_book_again() {
        let db = open_memory();
        let q = Quarter::of(feb(11));
        let id = add_book(&db, &book("Walden", 604, 600, Some(15)), feb(11)).unwrap();
        // Read once before, and a goal reached then.
        db.conn.execute("INSERT INTO book_finish(title, day) VALUES('Walden', '2026-05-01')", []).unwrap();
        goals::add(&db, "Finish Walden", q, Some(id)).unwrap();
        let over = goals::add(&db, "Read it once", q, Some(id)).unwrap();
        goals::set_done(&db, over, Some(feb(1))).unwrap();
        ensure_day(&db, feb(11)).unwrap();
        let (old, b) = (state(&db), before(&db, id, feb(11)).unwrap());
        let logged = log_pages(&db, id, 9, feb(11)).unwrap();
        assert_eq!(logged, Logged { added: 4, finished: true });
        assert!(take_back(&db, &b, logged.added, feb(11)).unwrap());
        assert_eq!(state(&db), old);
    }

    #[test]
    fn pages_changed_since_are_not_taken_back() {
        let db = open_memory();
        let id = walden(&db);
        let b = before(&db, id, feb(11)).unwrap();
        log_pages(&db, id, 5, feb(11)).unwrap();
        let now = state(&db);
        assert!(!take_back(&db, &b, 5, feb(12)).unwrap(), "the next day");
        assert_eq!(state(&db), now);
        change_book(&db, id, "Walden", 604, 300, feb(11)).unwrap();
        let now = state(&db);
        assert!(!take_back(&db, &b, 5, feb(11)).unwrap());
        assert_eq!(state(&db), now);
        delete_book(&db, id, feb(11)).unwrap();
        assert!(!take_back(&db, &b, 5, feb(11)).unwrap());
    }

    #[test]
    fn a_finished_book_is_finished_once() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 600, Some(5)), feb(11)).unwrap();
        assert!(log_pages(&db, id, 9, feb(11)).unwrap().finished);
        for _ in 0..2 {
            assert_eq!(log_pages(&db, id, 9, feb(11)).unwrap(), Logged { added: 0, finished: false });
        }
        let finishes: i64 = db.conn.query_row("SELECT count(*) FROM book_finish", [], |r| r.get(0)).unwrap();
        assert_eq!(finishes, 1);
    }

    #[test]
    fn deleting_book_stops_its_routine() {
        let db = open_memory();
        let id = walden(&db);
        log_pages(&db, id, 5, feb(11)).unwrap();
        ensure_day(&db, feb(12)).unwrap();
        delete_book(&db, id, feb(12)).unwrap();
        ensure_day(&db, feb(12)).unwrap();
        ensure_day(&db, feb(13)).unwrap();
        assert!(books(&db, false).unwrap().is_empty());
        assert!(due_on(&db, feb(12)).unwrap().is_empty() && due_on(&db, feb(13)).unwrap().is_empty());
        assert_eq!(week(&db, feb(13)).unwrap()[0].marks[3], Mark::Kept, "past days stay");
    }

    #[test]
    fn deleting_books_keeps_their_pages_in_totals() {
        let db = open_memory();
        let first = add_book(&db, &book("Walden", 604, 100, Some(5)), feb(11)).unwrap();
        let second = add_book(&db, &book("Emma", 431, 20, None), feb(11)).unwrap();
        log_pages(&db, first, 12, feb(11)).unwrap();
        log_pages(&db, second, 8, feb(11)).unwrap();
        delete_book(&db, first, feb(11)).unwrap();
        delete_book(&db, second, feb(11)).unwrap();
        assert_eq!(crate::score::totals(&db, 2027).unwrap().pages, 20);
    }

    #[test]
    fn routine_added_after_reading_counts_the_pages() {
        let db = open_memory();
        let id = add_book(&db, &book("Walden", 604, 0, None), feb(11)).unwrap();
        log_pages(&db, id, 5, feb(11)).unwrap();
        let kind = Kind::Pages { target: 5, book_id: Some(id) };
        let r = crate::routines::Routine {
            id: 0, title: "Read".into(), part: Part::Evening, kind, weekdays: EVERY_DAY, goal_id: None, stopped: false,
        };
        crate::routines::add(&db, &r, feb(11)).unwrap();
        assert!(due_on(&db, feb(11)).unwrap()[0].done);
    }
}
