use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, Result};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub type Day = chrono::NaiveDate;

const COPIES: usize = 7;
/// What SQLite keeps beside a data file. It belongs to that file and would spoil another one.
const SIDE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];
const VERSION: i64 = STEPS.len() as i64;
/// A new file runs all of them, an older one those it does not have yet. A released step never changes, also not
/// `TABLES`: a new column or table is a new step at the end, which also sets `user_version`.
const STEPS: [&str; 6] = [TABLES, STEP_2, STEP_3, STEP_4, STEP_5, STEP_6];

/// The tables of version 1. Today's tables are these and every step after them.
// AUTOINCREMENT: settings and the running timer remember lists and routines by id, so ids are not used twice.
const TABLES: &str = "
CREATE TABLE list(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL);
CREATE TABLE book(id INTEGER PRIMARY KEY, title TEXT NOT NULL, total INTEGER NOT NULL, page INTEGER NOT NULL, finished_day TEXT);
CREATE TABLE book_day(book_id INTEGER NOT NULL REFERENCES book ON DELETE CASCADE, day TEXT NOT NULL, pages INTEGER NOT NULL, PRIMARY KEY(book_id, day));
CREATE TABLE book_finish(title TEXT NOT NULL, day TEXT NOT NULL);
CREATE TABLE goal(id INTEGER PRIMARY KEY, title TEXT NOT NULL, year INTEGER NOT NULL, quarter INTEGER NOT NULL, book_id INTEGER REFERENCES book ON DELETE SET NULL, done_day TEXT);
CREATE TABLE week_goal(id INTEGER PRIMARY KEY, title TEXT NOT NULL, done_day TEXT);
CREATE TABLE wish(id INTEGER PRIMARY KEY, title TEXT NOT NULL);
CREATE TABLE task(id INTEGER PRIMARY KEY, title TEXT NOT NULL, quadrant INTEGER NOT NULL CHECK(quadrant BETWEEN 1 AND 4), list_id INTEGER REFERENCES list ON DELETE SET NULL, due TEXT, goal_id INTEGER REFERENCES goal ON DELETE SET NULL, star INTEGER NOT NULL DEFAULT 0, done_day TEXT, deleted_day TEXT);
CREATE TABLE routine(id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, part TEXT NOT NULL CHECK(part IN('morning','day','evening')), kind TEXT NOT NULL CHECK(kind IN('tick','minutes','pages')), target INTEGER NOT NULL DEFAULT 1, weekdays INTEGER NOT NULL, list_id INTEGER REFERENCES list ON DELETE SET NULL, book_id INTEGER REFERENCES book ON DELETE SET NULL, stopped INTEGER NOT NULL DEFAULT 0);
CREATE TABLE routine_day(routine_id INTEGER NOT NULL REFERENCES routine ON DELETE CASCADE, day TEXT NOT NULL, amount INTEGER NOT NULL DEFAULT 0, target INTEGER NOT NULL, PRIMARY KEY(routine_id, day));
CREATE TABLE session(id INTEGER PRIMARY KEY, day TEXT NOT NULL, title TEXT NOT NULL, task_id INTEGER REFERENCES task ON DELETE SET NULL, routine_id INTEGER REFERENCES routine ON DELETE SET NULL, list_id INTEGER REFERENCES list ON DELETE SET NULL, started INTEGER NOT NULL, ended INTEGER NOT NULL, seconds INTEGER NOT NULL);
CREATE TABLE day(day TEXT PRIMARY KEY, kept INTEGER NOT NULL, planned INTEGER NOT NULL, ended INTEGER NOT NULL DEFAULT 0);
CREATE TABLE setting(key TEXT PRIMARY KEY, value TEXT NOT NULL);
PRAGMA user_version = 1;";

/// Notes, and the subject of the sessions that were started on a routine.
const STEP_2: &str = "
CREATE TABLE note(id INTEGER PRIMARY KEY, text TEXT NOT NULL, changed INTEGER NOT NULL);
UPDATE session SET list_id = (SELECT list_id FROM routine WHERE id = routine_id) WHERE list_id IS NULL AND routine_id IS NOT NULL;
PRAGMA user_version = 2;";

/// A few words about a session.
const STEP_3: &str = "
ALTER TABLE session ADD COLUMN note TEXT NOT NULL DEFAULT '';
PRAGMA user_version = 3;";

/// Deleting a book keeps its past pages in the totals.
const STEP_4: &str = "
CREATE TABLE book_day_new(id INTEGER PRIMARY KEY, book_id INTEGER REFERENCES book ON DELETE SET NULL, day TEXT NOT NULL, pages INTEGER NOT NULL, UNIQUE(book_id, day));
INSERT INTO book_day_new(book_id, day, pages) SELECT book_id, day, pages FROM book_day;
DROP TABLE book_day;
ALTER TABLE book_day_new RENAME TO book_day;
PRAGMA user_version = 4;";

/// Routines and sessions belong to goals, and each goal has its colour. A routine that reads the book of an open goal serves it.
const STEP_5: &str = "
ALTER TABLE goal ADD COLUMN color INTEGER NOT NULL DEFAULT 0;
UPDATE goal SET color = (SELECT COUNT(*) FROM goal earlier WHERE earlier.id < goal.id AND earlier.done_day IS NULL) % 6;
ALTER TABLE routine ADD COLUMN goal_id INTEGER REFERENCES goal ON DELETE SET NULL;
UPDATE routine SET goal_id = (SELECT MIN(id) FROM goal WHERE book_id = routine.book_id AND done_day IS NULL) WHERE kind = 'pages';
ALTER TABLE session ADD COLUMN goal_id INTEGER REFERENCES goal ON DELETE SET NULL;
UPDATE session SET goal_id = COALESCE((SELECT goal_id FROM task WHERE id = task_id), (SELECT goal_id FROM routine WHERE id = routine_id));
PRAGMA user_version = 5;";

/// What the user noted about a week, named by its Monday.
const STEP_6: &str = "
CREATE TABLE review(week TEXT PRIMARY KEY, worked TEXT NOT NULL, change TEXT NOT NULL);
PRAGMA user_version = 6;";

pub struct Db {
    pub conn: Connection,
    /// Why the start could not make its copy, to be told once.
    pub copy_error: Option<String>,
}

#[derive(Debug)]
pub enum OpenError {
    Unreadable { newest_copy: Option<PathBuf>, detail: String },
    Io(std::io::Error),
    /// The copy before an upgrade could not be written, so nothing was changed.
    NoCopy(std::io::Error),
    /// The upgrade was taken back, so nothing was changed. `copy` was written before it.
    Upgrade { copy: Option<PathBuf>, detail: String },
    /// Made by a newer version. Names the copy from before that upgrade.
    Newer(Option<PathBuf>),
}

/// An error for input that the screen should have caught.
pub(crate) fn refused(why: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(why.into())
}

pub fn default_path() -> Option<PathBuf> {
    resolve_path(std::env::var_os("TASKSTEADY_DB"), std::env::var_os("APPDATA"))
}

fn resolve_path(override_path: Option<OsString>, appdata: Option<OsString>) -> Option<PathBuf> {
    if let Some(path) = override_path.filter(|p| !p.is_empty()) {
        return Some(path.into());
    }
    appdata.filter(|p| !p.is_empty()).map(|dir| PathBuf::from(dir).join("Tasksteady").join("tasksteady.db"))
}

fn is_damage(e: &rusqlite::Error, has_copies: bool) -> bool {
    let code = match e {
        rusqlite::Error::SqliteFailure(err, _) | rusqlite::Error::SqlInputError { error: err, .. } => Some(err.code),
        _ => None,
    };
    match code {
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => true,
        Some(
            ErrorCode::Unknown
            | ErrorCode::SystemIoFailure
            | ErrorCode::SchemaChanged
            | ErrorCode::ConstraintViolation
            | ErrorCode::TypeMismatch
            | ErrorCode::InternalMalfunction,
        ) => has_copies,
        _ => false,
    }
}

pub fn open(path: &Path, today: Day) -> Result<Db, OpenError> {
    open_data(path, today, true)
}

/// Like `open`, for a user who agreed to an upgrade without a copy.
pub fn open_without_copy(path: &Path, today: Day) -> Result<Db, OpenError> {
    open_data(path, today, false)
}

fn open_data(path: &Path, today: Day, needs_copy: bool) -> Result<Db, OpenError> {
    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder).map_err(OpenError::Io)?;
    let damaged = |detail: String| OpenError::Unreadable { newest_copy: newest_copy(path, today), detail };
    let failed = |e: rusqlite::Error| {
        if is_damage(&e, !copies(path).is_empty()) {
            damaged(e.to_string())
        } else {
            OpenError::Io(std::io::Error::other(e))
        }
    };

    // SQLite would silently start a new, empty database here, and in a week the good copies would be gone.
    let empty = fs::metadata(path).map_or(true, |file| file.len() == 0);
    if empty && !copies(path).is_empty() {
        return Err(damaged("the file is missing or empty".into()));
    }
    let conn = Connection::open(path).map_err(failed)?;
    // Checked before anything is written, so a damaged file stays exactly as it was found.
    let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(failed)?;
    if check != "ok" {
        return Err(damaged(check));
    }
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(failed)?;
    if version > VERSION {
        return Err(OpenError::Newer(upgrade_copy(path)));
    }
    if (1..VERSION).contains(&version) {
        let copy = match copy_before_upgrade(&conn, path, version, today) {
            Err(e) if needs_copy => return Err(OpenError::NoCopy(e)),
            copy => copy.ok(),
        };
        if let Err(e) = upgrade(&conn) {
            // The step was taken back, so the copy holds nothing that the file does not. Starts that fail must not pile up.
            let same = conn.query_row("PRAGMA user_version", [], |r| r.get(0)) == Ok(version);
            let copy = copy.filter(|copy| !same || fs::remove_file(copy).is_err());
            return Err(OpenError::Upgrade { copy, detail: e.to_string() });
        }
    }
    let mut db = prepare(conn).map_err(failed)?;
    // A failed copy (full disk) must not keep the user out of their data.
    db.copy_error = daily_copy(&db, path, today).err().map(|e| e.to_string());
    Ok(db)
}

/// Copies the data as the old version left it. Neither the seven daily copies nor Restore touch this file.
fn copy_before_upgrade(conn: &Connection, path: &Path, version: i64, today: Day) -> std::io::Result<PathBuf> {
    let backups = backups(path);
    fs::create_dir_all(&backups)?;
    let start = format!("{}-version-{version}-{today}", name_of(path));
    let names = std::iter::once(format!("{start}.db")).chain((2..).map(|n| format!("{start}-{n}.db")));
    let copy = names.map(|name| backups.join(name)).find(|copy| !copy.exists()).unwrap();
    copy_to(conn, path, &copy)?;
    Ok(copy)
}

/// The newest copy from before an upgrade that this version can open.
pub fn upgrade_copy(path: &Path) -> Option<PathBuf> {
    let start = format!("{}-version-", name_of(path));
    let parts = |copy: &PathBuf| {
        let name = name_of(copy);
        let (version, rest) = name.strip_prefix(&start)?.split_once('-')?;
        let day: Day = rest.get(..10)?.parse().ok()?;
        let number: u32 = rest[10..].strip_prefix('-').map_or(Some(1), |n| n.parse().ok())?;
        version.parse().ok().filter(|v: &i64| *v <= VERSION).map(|v| (day, v, number))
    };
    let files = fs::read_dir(backups(path)).into_iter().flatten().filter_map(|entry| Some(entry.ok()?.path()));
    files.filter(|f| f.extension().is_some_and(|e| e == "db")).filter_map(|f| Some((parts(&f)?, f))).max().map(|(_, f)| f)
}

fn backups(path: &Path) -> PathBuf {
    path.parent().unwrap_or(Path::new(".")).join("backups")
}

/// The copy to offer when the data cannot be read. One from a day the clock had wrong comes last.
pub fn newest_copy(path: &Path, today: Day) -> Option<PathBuf> {
    let mut past = copies(path);
    let ahead = past.split_off(past.partition_point(|copy| *copy <= copy_path(path, today)));
    past.into_iter().rev().chain(ahead.into_iter().rev()).find(|copy| is_whole(copy))
}

fn is_whole(copy: &Path) -> bool {
    let read = || {
        let conn = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        // SQLite takes an empty file for a new database, of version 0.
        Ok::<_, rusqlite::Error>(check == "ok" && conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? > 0)
    };
    read().unwrap_or(false)
}

/// FNV-1a 64-bit hash: the same in every build, so copies of the app and the installer agree on object names.
pub fn fnv1a64(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325_u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// One name for one data file, however its path was written. Short, because Windows limits names.
pub fn instance_name(path: &Path) -> String {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.into());
    // A folder that does not exist yet has another name than a moment later. If this fails, `open` says why.
    let _ = full.parent().map(fs::create_dir_all);
    let full = match (full.parent().and_then(|p| fs::canonicalize(p).ok()), full.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => full,
    };
    let hash = fnv1a64(&full.to_string_lossy().to_lowercase());
    format!("Tasksteady {hash:016x}")
}

pub fn open_memory() -> Db {
    Connection::open_in_memory().and_then(prepare).expect("in-memory database")
}

fn prepare(conn: Connection) -> Result<Db> {
    upgrade(&conn)?;
    // Not a step of its own: it changes no data, and an older version can still open the file.
    conn.execute_batch("CREATE INDEX IF NOT EXISTS session_day ON session(day);")?;
    Ok(Db { conn, copy_error: None })
}

/// Brings the tables to the present version, all steps or none.
fn upgrade(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;")?;
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == VERSION {
        return Ok(());
    }
    let Some(steps) = usize::try_from(version).ok().and_then(|done| STEPS.get(done..)) else {
        return Err(refused("It was made by a newer version of Tasksteady."));
    };
    // Dropping an open transaction takes everything back.
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(&steps.concat())?;
    tx.commit()
}

/// Copies the database to `backups` once per day and keeps the newest seven copies.
pub fn daily_copy(db: &Db, path: &Path, today: Day) -> std::io::Result<()> {
    if copy_path(path, today).exists() {
        return Ok(());
    }
    copy_now(db, path, today)
}

/// Writes today's copy, over one that is there.
pub fn copy_now(db: &Db, path: &Path, today: Day) -> std::io::Result<()> {
    write_copy(&db.conn, path, today)
}

fn copy_path(path: &Path, day: Day) -> PathBuf {
    backups(path).join(format!("{}-{day}.db", name_of(path)))
}

fn write_copy(conn: &Connection, path: &Path, today: Day) -> std::io::Result<()> {
    fs::create_dir_all(backups(path))?;
    let new = copy_path(path, today);
    copy_to(conn, path, &new)?;
    // After the clock fell back, the copies of later days are the good ones. They stay, and so does the new one.
    let past: Vec<_> = copies(path).into_iter().filter(|copy| *copy <= new).collect();
    for old in &past[..past.len().saturating_sub(COPIES)] {
        // One that is in use goes another day.
        let _ = fs::remove_file(old);
    }
    Ok(())
}

fn copy_to(conn: &Connection, path: &Path, copy: &Path) -> std::io::Result<()> {
    let unfinished = backups(path).join(format!("{}-{}.tmp", name_of(path), std::process::id()));
    if unfinished.exists() {
        fs::remove_file(&unfinished)?;
    }
    let written = conn.execute("VACUUM INTO ?1", [unfinished.to_string_lossy()]).map_err(std::io::Error::other);
    written.and_then(|_| fs::rename(&unfinished, copy)).inspect_err(|_| {
        let _ = fs::remove_file(&unfinished);
    })
}

/// Copies carry the name of their data file, because a folder can hold several.
fn name_of(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Daily copies of this data file, oldest first.
fn copies(path: &Path) -> Vec<PathBuf> {
    let start = format!("{}-", name_of(path));
    let mut found: Vec<PathBuf> = fs::read_dir(backups(path))
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let date = name.strip_prefix(&start).and_then(|n| n.strip_suffix(".db"));
            date.is_some_and(|d| d.parse::<Day>().is_ok())
        })
        .collect();
    found.sort();
    found
}

/// The days there is a copy of, newest first, and when each was written.
pub fn copy_list(path: &Path) -> Vec<(Day, Option<SystemTime>)> {
    let start = name_of(path).len() + 1;
    let of = |copy: PathBuf| {
        let day = name_of(&copy).get(start..)?.parse().ok()?;
        Some((day, fs::metadata(&copy).and_then(|file| file.modified()).ok()))
    };
    copies(path).into_iter().rev().filter_map(of).collect()
}

/// Puts `copy` in place of `path`. The damaged file is kept beside it as `tasksteady-damaged-<n>.db`.
pub fn restore(path: &Path, copy: &Path) -> std::io::Result<()> {
    // What the damaged file said about update checks is not known, so the user is asked again.
    replace(path, copy, None, "damaged")
}

/// Returns to the copy of `day`. The present file is kept beside it as `tasksteady-before-going-back-<n>.db`.
pub fn go_back(path: &Path, day: Day) -> std::io::Result<()> {
    // An old copy must not switch on update checks that the user has switched off since.
    let answer = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .and_then(|now| now.query_row("SELECT value FROM setting WHERE key = 'update_check'", [], |r| r.get(0)).optional())
        .unwrap_or_default();
    replace(path, &copy_path(path, day), answer, "before-going-back")
}

fn replace(path: &Path, copy: &Path, answer: Option<String>, aside: &str) -> std::io::Result<()> {
    let incoming = path.parent().unwrap_or(Path::new(".")).join("tasksteady-restoring.tmp");
    let result = make_ready(copy, &incoming, answer).and_then(|()| swap(path, &incoming, aside));
    let _ = fs::remove_file(&incoming);
    for suffix in SIDE_FILES {
        let _ = fs::remove_file(with_suffix(&incoming, suffix));
    }
    result
}

/// Does everything that can fail before a file is moved: checks the copy and upgrades an older one.
/// `open` would upgrade it too, but first write it over today's copy.
fn make_ready(copy: &Path, incoming: &Path, answer: Option<String>) -> std::io::Result<()> {
    for suffix in SIDE_FILES {
        let _ = fs::remove_file(with_suffix(incoming, suffix));
    }
    // Not `fs::copy`, which would also copy a read-only mark.
    fs::write(incoming, fs::read(copy)?)?;
    let ready = || {
        let conn = Connection::open(incoming)?;
        let check: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(refused(&check));
        }
        // SQLite takes an empty file for a new database.
        if conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 0 {
            return Err(refused("The backup is empty."));
        }
        let conn = prepare(conn)?.conn;
        conn.execute("DELETE FROM setting WHERE key = 'update_check'", [])?;
        if let Some(answer) = answer {
            conn.execute("INSERT INTO setting(key, value) VALUES('update_check', ?1)", [answer])?;
        }
        into_one_file(&conn)
    };
    ready().map_err(std::io::Error::other)
}

/// Brings everything into the one file that is moved, or fails.
fn into_one_file(conn: &Connection) -> Result<()> {
    // SQLite answers with the mode now in force. In any other, data could be left in the -wal file.
    let mode: String = conn.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
    if mode == "delete" { Ok(()) } else { Err(refused("The backup could not be written into one file.")) }
}

/// Keeps `path` under a new name and puts `incoming` in its place. After a failure every file is where it was.
fn swap(path: &Path, incoming: &Path, aside: &str) -> std::io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let free = |p: &PathBuf| !p.exists() && SIDE_FILES.iter().all(|s| !with_suffix(p, s).exists());
    let kept = (1..).map(|n| folder.join(format!("tasksteady-{aside}-{n}.db"))).find(free).unwrap();
    let mut moved = Vec::new();
    let mut result = SIDE_FILES.iter().chain(&[""]).try_for_each(|suffix| {
        let (from, to) = (with_suffix(path, suffix), with_suffix(&kept, suffix));
        if from.exists() {
            fs::rename(&from, &to)?;
            moved.push((from, to));
        }
        Ok(())
    });
    result = result.and_then(|()| fs::rename(incoming, path));
    if let Err(why) = &result {
        put_back(&moved).map_err(|e| std::io::Error::other(format!("{why}\n{e}")))?;
    }
    result
}

/// Moves files back from their second name to their first. One that fails does not stop the others.
fn put_back(moved: &[(PathBuf, PathBuf)]) -> std::io::Result<()> {
    let mut result = Ok(());
    for (from, to) in moved.iter().rev() {
        // SQLite makes the -shm file again.
        if let Err(e) = fs::rename(to, from) && !to.to_string_lossy().ends_with("-shm") {
            result = result.and(Err(std::io::Error::other(format!("Your data is now in {} ({e})", to.display()))));
        }
    }
    result
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn folder() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("tasksteady-test-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn day(d: u32) -> Day {
        Day::from_ymd_opt(2027, 2, d).unwrap()
    }

    fn copies(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir.join("backups"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn add_wish(db: &Db, title: &str) {
        db.conn.execute("INSERT INTO wish(title) VALUES(?1)", [title]).unwrap();
    }

    #[test]
    fn open_creates_tables() {
        let path = folder().join("tasksteady.db");
        add_wish(&open(&path, day(11)).unwrap(), "See the northern lights");
        let db = open(&path, day(11)).unwrap();
        let version: i64 = db.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        let wish: String = db.conn.query_row("SELECT title FROM wish", [], |r| r.get(0)).unwrap();
        assert_eq!((version, wish.as_str()), (VERSION, "See the northern lights"));
    }

    #[test]
    fn an_old_database_moves_to_version_2() {
        let path = folder().join("tasksteady.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("{TABLES} PRAGMA user_version = 1;")).unwrap();
        old.execute_batch(
            "INSERT INTO list(name) VALUES('Math');
             INSERT INTO routine(title, part, kind, target, weekdays, list_id) VALUES('Study', 'day', 'minutes', 60, 127, 1);
             INSERT INTO session(day, title, routine_id, started, ended, seconds) VALUES('2027-02-10', 'Study', 1, 0, 0, 1500);
             INSERT INTO session(day, title, started, ended, seconds) VALUES('2027-02-10', 'Focus', 0, 0, 600);",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let db = open(&path, day(11)).unwrap();
            let lists: Vec<Option<i64>> = db
                .conn
                .prepare("SELECT list_id FROM session ORDER BY id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_>>()
                .unwrap();
            assert_eq!(lists, [Some(1), None], "sessions of a routine count for its list");
            let notes: i64 = db.conn.query_row("SELECT COUNT(*) FROM note", [], |r| r.get(0)).unwrap();
            assert_eq!(notes, 0);
        }
    }

    #[test]
    fn version_4_gets_its_links_to_goals() {
        let path = folder().join("tasksteady.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&[TABLES, STEP_2, STEP_3, STEP_4].concat()).unwrap();
        old.execute_batch(
            "INSERT INTO book(id, title, total, page) VALUES(1, 'Walden', 300, 12), (2, 'Emma', 400, 400);
             INSERT INTO goal(id, title, year, quarter, book_id, done_day) VALUES(1, 'Finish Walden', 2027, 1, 1, NULL),
                 (2, 'Finish Emma', 2027, 1, 2, '2027-02-01'), (3, 'Run', 2027, 1, NULL, NULL), (4, 'a', 2027, 1, NULL, NULL),
                 (5, 'b', 2027, 1, NULL, NULL), (6, 'c', 2027, 1, NULL, NULL), (7, 'd', 2027, 1, NULL, NULL), (8, 'e', 2027, 1, NULL, NULL);
             INSERT INTO task(id, title, quadrant, goal_id) VALUES(1, 'Buy running shoes', 2, 3);
             INSERT INTO routine(id, title, part, kind, target, weekdays, book_id) VALUES(1, 'Read Walden', 'evening', 'pages', 5, 127, 1),
                 (2, 'Read Emma', 'evening', 'pages', 5, 127, 2);
             INSERT INTO session(day, title, task_id, routine_id, started, ended, seconds) VALUES('2027-02-10', 's', 1, NULL, 0, 0, 600),
                 ('2027-02-10', 's', NULL, 1, 0, 0, 600), ('2027-02-10', 's', NULL, NULL, 0, 0, 600);",
        )
        .unwrap();
        drop(old);
        let db = open(&path, day(11)).unwrap();
        let all = |sql: &str| -> Vec<Option<i64>> {
            db.conn.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_>>().unwrap()
        };
        assert_eq!(all("SELECT goal_id FROM routine ORDER BY id"), [Some(1), None], "not to a goal that is reached");
        assert_eq!(all("SELECT goal_id FROM session ORDER BY id"), [Some(3), Some(1), None]);
        let colors = all("SELECT color FROM goal ORDER BY id");
        assert_eq!(colors, [0, 1, 1, 2, 3, 4, 5, 0].map(Some), "open goals take the colours in turn");
    }

    #[test]
    fn released_steps_never_change() {
        // Fails after an edit to a step that people already have: their files would never get it. Add a new step instead,
        // and after it is released, put it here too.
        assert_eq!(format!("{:x}", fnv1a64(&STEPS[..6].concat())), "7bf683535cb48d77");
    }

    #[test]
    fn every_older_version_arrives_at_the_present_one() {
        for version in 1..=STEPS.len() {
            let path = folder().join("tasksteady.db");
            Connection::open(&path).unwrap().execute_batch(&STEPS[..version].concat()).unwrap();
            drop(open(&path, day(11)).unwrap());
            assert_eq!(version_of(&path), VERSION, "from {version}");
        }
    }

    #[test]
    fn version_5_keeps_its_goals_and_gets_empty_reviews() {
        let path = folder().join("tasksteady.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&[TABLES, STEP_2, STEP_3, STEP_4, STEP_5].concat()).unwrap();
        old.execute_batch("INSERT INTO goal(title, year, quarter, color) VALUES('Run', 2027, 1, 4);").unwrap();
        drop(old);
        let db = open(&path, day(11)).unwrap();
        let goal: (String, i64) = db.conn.query_row("SELECT title, color FROM goal", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(goal, ("Run".into(), 4));
        let reviews: i64 = db.conn.query_row("SELECT COUNT(*) FROM review", [], |r| r.get(0)).unwrap();
        assert_eq!(reviews, 0);
    }

    #[test]
    fn version_2_keeps_its_sessions_and_notes() {
        let path = folder().join("tasksteady.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("{TABLES} {STEP_2}")).unwrap();
        old.execute_batch(
            "INSERT INTO session(day, title, started, ended, seconds) VALUES('2027-02-10', 'Focus', 5, 605, 600);
             INSERT INTO note(text, changed) VALUES('Room B 14', 9);",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let db = open(&path, day(11)).unwrap();
            let row = |sql: &str| db.conn.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            let session: (i64, String) = row("SELECT seconds, note FROM session");
            let note: (i64, String) = row("SELECT changed, text FROM note");
            assert_eq!((session, note), ((600, String::new()), (9, "Room B 14".into())));
        }
    }

    #[test]
    fn version_3_keeps_book_days_on_upgrade_and_delete() {
        let path = folder().join("tasksteady.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("{TABLES} {STEP_2} {STEP_3}")).unwrap();
        old.execute_batch(
            "INSERT INTO book(id, title, total, page) VALUES(1, 'Walden', 300, 12);
             INSERT INTO book(id, title, total, page) VALUES(2, 'Emma', 400, 8);
             INSERT INTO book_day(book_id, day, pages) VALUES(1, '2027-02-10', 12);
             INSERT INTO book_day(book_id, day, pages) VALUES(2, '2027-02-10', 8);",
        )
        .unwrap();
        drop(old);
        let book_days = |db: &Db| -> Vec<(Option<i64>, String, i64)> {
            db.conn
                .prepare("SELECT book_id, day, pages FROM book_day ORDER BY id")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<Result<_>>()
                .unwrap()
        };
        for _ in 0..2 {
            let db = open(&path, day(11)).unwrap();
            let version: i64 = db.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(version, VERSION);
            assert_eq!(book_days(&db), [(Some(1), "2027-02-10".into(), 12), (Some(2), "2027-02-10".into(), 8)]);
        }
        let db = open(&path, day(11)).unwrap();
        db.conn.execute_batch("DELETE FROM book;").unwrap();
        assert_eq!(book_days(&db), [(None, "2027-02-10".into(), 12), (None, "2027-02-10".into(), 8)]);
    }

    #[test]
    fn transient_sqlite_errors_stay_io_even_with_copies() {
        use rusqlite::{Error, ffi};
        let failure = |code| Error::SqliteFailure(ffi::Error::new(code), None);
        for code in [
            ffi::SQLITE_BUSY,
            ffi::SQLITE_LOCKED,
            ffi::SQLITE_FULL,
            ffi::SQLITE_READONLY,
            ffi::SQLITE_PERM,
            ffi::SQLITE_CANTOPEN,
        ] {
            assert!(!is_damage(&failure(code), true), "code {code} must stay Io");
        }
        assert!(!is_damage(&refused("newer"), true));
        for code in [ffi::SQLITE_NOTADB, ffi::SQLITE_CORRUPT] {
            assert!(is_damage(&failure(code), false));
            assert!(is_damage(&failure(code), true));
        }
        let sql_input = Error::SqlInputError {
            error: ffi::Error::new(ffi::SQLITE_ERROR),
            msg: "no such table".into(),
            sql: "SELECT 1".into(),
            offset: 0,
        };
        for err in [failure(ffi::SQLITE_ERROR), sql_input, failure(ffi::SQLITE_IOERR)] {
            assert!(!is_damage(&err, false));
            assert!(is_damage(&err, true));
        }
    }

    #[test]
    fn broken_schema_with_copy_is_reported_as_unreadable() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        drop(open(&path, day(10)).unwrap());
        Connection::open(&path).unwrap().execute_batch("DROP TABLE session;").unwrap();
        match open(&path, day(11)) {
            Err(OpenError::Unreadable { newest_copy, .. }) => {
                assert_eq!(newest_copy, Some(dir.join("backups/tasksteady-2027-02-10.db")));
            }
            _ => panic!("a broken schema with a backup must be reported as unreadable"),
        }
    }

    #[test]
    fn a_newer_database_is_not_touched() {
        let path = folder().join("tasksteady.db");
        drop(open(&path, day(11)).unwrap());
        Connection::open(&path).unwrap().execute_batch("PRAGMA user_version = 9;").unwrap();
        assert!(matches!(open(&path, day(11)), Err(OpenError::Newer(None))));
    }

    #[test]
    fn makes_one_copy_per_day() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        open(&path, day(11)).unwrap();
        open(&path, day(11)).unwrap();
        assert_eq!(copies(&dir), ["tasksteady-2027-02-11.db"]);
    }

    #[test]
    fn keeps_seven_copies() {
        let dir = folder();
        for d in 1..=9 {
            open(&dir.join("tasksteady.db"), day(d)).unwrap();
        }
        let kept = copies(&dir);
        assert_eq!(kept.len(), 7);
        assert_eq!((kept[0].as_str(), kept[6].as_str()), ("tasksteady-2027-02-03.db", "tasksteady-2027-02-09.db"));
    }

    #[test]
    fn damaged_file_is_reported_and_untouched() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        open(&path, day(10)).unwrap();
        open(&path, day(11)).unwrap();
        fs::write(&path, b"not a database").unwrap();
        match open(&path, day(12)) {
            Err(OpenError::Unreadable { newest_copy, .. }) => {
                assert_eq!(newest_copy, Some(dir.join("backups/tasksteady-2027-02-11.db")))
            }
            _ => panic!("a damaged file must be reported"),
        }
        assert_eq!(fs::read(&path).unwrap(), b"not a database");
    }

    #[test]
    fn missing_or_empty_file_with_copies_is_reported() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        drop(open(&path, day(10)).unwrap());
        fs::write(&path, b"").unwrap();
        assert!(matches!(open(&path, day(11)), Err(OpenError::Unreadable { newest_copy: Some(_), .. })));
        fs::remove_file(&path).unwrap();
        assert!(matches!(open(&path, day(11)), Err(OpenError::Unreadable { newest_copy: Some(_), .. })));
        assert!(!path.exists(), "nothing is created before the user decides");
        restore(&path, &dir.join("backups/tasksteady-2027-02-10.db")).unwrap();
        open(&path, day(11)).unwrap();
    }

    #[test]
    fn copies_belong_to_their_own_file() {
        let dir = folder();
        drop(open(&dir.join("tasksteady.db"), day(10)).unwrap());
        let other = dir.join("try.db");
        drop(open(&other, day(10)).unwrap());
        assert_eq!(copies(&dir), ["tasksteady-2027-02-10.db", "try-2027-02-10.db"]);
    }

    #[test]
    fn copy_now_uses_per_file_temp_and_leaves_no_tmp() {
        let dir = folder();
        let backups = dir.join("backups");
        fs::create_dir_all(&backups).unwrap();
        fs::write(backups.join(format!("alpha-{}.tmp", std::process::id())), b"stale").unwrap();
        drop(open(&dir.join("alpha.db"), day(10)).unwrap());
        drop(open(&dir.join("beta.db"), day(10)).unwrap());
        assert_eq!(copies(&dir), ["alpha-2027-02-10.db", "beta-2027-02-10.db"]);
    }

    #[test]
    fn resolve_path_handles_override_and_appdata() {
        let s = |v: &str| Some(OsString::from(v));
        assert_eq!(resolve_path(s("custom.db"), s("appdata")), Some(PathBuf::from("custom.db")));
        assert_eq!(
            resolve_path(s(""), s("appdata")),
            Some(PathBuf::from("appdata").join("Tasksteady").join("tasksteady.db"))
        );
        assert_eq!(resolve_path(None, s("")), None);
        assert_eq!(resolve_path(None, None), None);
        assert_eq!(resolve_path(s(""), s("")), None);
    }

    fn version_of(file: &Path) -> i64 {
        Connection::open(file).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn an_upgrade_is_copied_before_it_happens() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        at_version_2(&path);
        fs::create_dir_all(dir.join("backups")).unwrap();
        fs::write(dir.join("backups/tasksteady-2027-02-11.db"), b"older").unwrap();
        drop(open(&path, day(11)).unwrap());
        let kept = dir.join("backups/tasksteady-version-2-2027-02-11.db");
        assert_eq!((version_of(&kept), version_of(&path)), (2, VERSION));
        assert_eq!(fs::read(dir.join("backups/tasksteady-2027-02-11.db")).unwrap(), b"older", "the copy of the day stays");
        assert_eq!(upgrade_copy(&path), Some(kept));
    }

    fn at_version_2(path: &Path) {
        Connection::open(path).unwrap().execute_batch(&format!("{TABLES} {STEP_2}")).unwrap();
    }

    #[test]
    fn the_seven_days_ignore_upgrade_copies() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        at_version_2(&path);
        for d in 11..20 {
            drop(open(&path, day(d)).unwrap());
        }
        assert!(dir.join("backups/tasksteady-version-2-2027-02-11.db").exists());
        assert_eq!(copy_list(&path).len(), COPIES);
    }

    #[test]
    fn a_second_upgrade_copy_of_a_day_gets_a_number() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        at_version_2(&path);
        drop(open(&path, day(11)).unwrap());
        fs::remove_file(&path).unwrap();
        at_version_2(&path);
        drop(open(&path, day(11)).unwrap());
        let second = dir.join("backups/tasksteady-version-2-2027-02-11-2.db");
        assert_eq!(version_of(&second), 2);
        assert_eq!(upgrade_copy(&path), Some(second));
    }

    #[test]
    fn without_a_copy_nothing_is_upgraded() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        at_version_2(&path);
        // A file where the folder should be.
        fs::write(dir.join("backups"), b"").unwrap();
        assert!(matches!(open(&path, day(11)), Err(OpenError::NoCopy(_))));
        assert_eq!(version_of(&path), 2);
        assert!(open_without_copy(&path, day(11)).unwrap().copy_error.is_some());
        assert_eq!(version_of(&path), VERSION);
    }

    #[test]
    fn a_failed_upgrade_is_not_damage() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(&format!("{TABLES} {STEP_2} {STEP_3} CREATE TABLE book_day_new(a);")).unwrap();
        old.execute_batch("INSERT INTO wish(title) VALUES('Learn to sail');").unwrap();
        drop(old);
        fs::create_dir_all(dir.join("backups")).unwrap();
        fs::write(dir.join("backups/tasksteady-2027-02-10.db"), b"older").unwrap();
        for _ in 0..2 {
            assert!(matches!(open(&path, day(11)), Err(OpenError::Upgrade { .. })));
            assert_eq!((version_of(&path), wishes(&path)), (3, vec!["Learn to sail".to_string()]));
            assert_eq!(upgrade_copy(&path), None, "starts that fail do not pile up copies");
        }
    }

    #[test]
    fn a_newer_file_names_the_copy_from_before() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        drop(open(&path, day(11)).unwrap());
        Connection::open(&path).unwrap().execute_batch("PRAGMA user_version = 99;").unwrap();
        assert!(matches!(open(&path, day(11)), Err(OpenError::Newer(None))));
        let copy = dir.join(format!("backups/tasksteady-version-{VERSION}-2027-02-11.db"));
        fs::write(&copy, b"x").unwrap();
        fs::write(dir.join("backups/tasksteady-version-98-2027-02-12.db"), b"x").unwrap();
        let found = open(&path, day(12));
        assert!(matches!(found, Err(OpenError::Newer(Some(c))) if c == copy), "only one this version can open");
    }

    #[test]
    fn a_copy_from_the_future_is_not_offered_first() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        drop(open(&path, day(10)).unwrap());
        drop(open(&path, day(25)).unwrap());
        fs::write(&path, b"not a database").unwrap();
        match open(&path, day(11)) {
            Err(OpenError::Unreadable { newest_copy, .. }) => {
                assert_eq!(newest_copy, Some(dir.join("backups/tasksteady-2027-02-10.db")))
            }
            _ => panic!("a damaged file must be reported"),
        }
    }

    #[test]
    fn restore_does_not_write_over_kept_side_files() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        drop(open(&path, day(10)).unwrap());
        fs::write(dir.join("tasksteady-damaged-1.db-wal"), b"first").unwrap();
        fs::write(dir.join("tasksteady.db-wal"), b"second").unwrap();
        restore(&path, &dir.join("backups/tasksteady-2027-02-10.db")).unwrap();
        assert_eq!(fs::read(dir.join("tasksteady-damaged-1.db-wal")).unwrap(), b"first");
        assert_eq!(fs::read(dir.join("tasksteady-damaged-2.db-wal")).unwrap(), b"second");
    }

    #[test]
    fn one_name_for_one_data_file() {
        let dir = folder();
        let name = instance_name(&dir.join("tasksteady.db"));
        assert_eq!(instance_name(&dir.join(".").join("TaskSteady.DB")), name);
        assert_ne!(instance_name(&dir.join("try.db")), name);
        assert!(name.len() < 40);
        let first = dir.join("new/deeper/tasksteady.db");
        let name = instance_name(&first);
        fs::create_dir_all(first.parent().unwrap()).unwrap();
        assert_eq!(instance_name(&first), name, "the very first start makes the folder");
    }

    #[test]
    fn a_clock_that_fell_back_costs_no_copy() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        let db = open(&path, day(20)).unwrap();
        (21..=26).for_each(|d| copy_now(&db, &path, day(d)).unwrap());
        for d in 1..=8 {
            copy_now(&db, &path, day(d)).unwrap();
            assert!(copy_path(&path, day(d)).exists(), "the one just written");
        }
        let days: Vec<Day> = copy_list(&path).into_iter().map(|c| c.0).collect();
        assert_eq!(days, (20..=26).rev().chain((2..=8).rev()).map(day).collect::<Vec<_>>());
    }

    #[test]
    fn an_old_copy_in_use_does_not_spoil_the_new_one() {
        use std::os::windows::fs::OpenOptionsExt;
        let path = folder().join("tasksteady.db");
        let db = open(&path, day(1)).unwrap();
        (2..=7).for_each(|d| copy_now(&db, &path, day(d)).unwrap());
        let _held = fs::OpenOptions::new().read(true).share_mode(0).open(copy_path(&path, day(1))).unwrap();
        copy_now(&db, &path, day(8)).unwrap();
        assert!(copy_path(&path, day(8)).exists());
    }

    #[test]
    fn a_failed_copy_leaves_nothing_behind() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        let db = open(&path, day(10)).unwrap();
        fs::create_dir(copy_path(&path, day(11))).unwrap();
        assert!(copy_now(&db, &path, day(11)).is_err());
        assert_eq!(copies(&dir), ["tasksteady-2027-02-10.db", "tasksteady-2027-02-11.db"]);
    }

    #[test]
    fn a_damaged_copy_is_not_offered_for_repair() {
        let dir = folder();
        let path = two_days(&dir);
        fs::write(dir.join("backups/tasksteady-2027-02-11.db"), b"not a database").unwrap();
        assert_eq!(newest_copy(&path, day(12)), Some(dir.join("backups/tasksteady-2027-02-10.db")));
    }

    #[test]
    fn a_read_only_copy_can_be_restored() {
        let dir = folder();
        let path = two_days(&dir);
        let copy = dir.join("backups/tasksteady-2027-02-10.db");
        let mut rights = fs::metadata(&copy).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&copy, rights).unwrap();
        go_back(&path, day(10)).unwrap();
        assert_eq!(wishes(&path), ["Old"]);
    }

    #[test]
    fn a_rollback_journal_goes_with_its_own_file() {
        let dir = folder();
        let path = two_days(&dir);
        fs::write(&path, b"").unwrap();
        fs::write(dir.join("tasksteady.db-journal"), b"left over").unwrap();
        restore(&path, &dir.join("backups/tasksteady-2027-02-10.db")).unwrap();
        assert!(!dir.join("tasksteady.db-journal").exists());
        assert_eq!(fs::read(dir.join("tasksteady-damaged-1.db-journal")).unwrap(), b"left over");
    }

    #[test]
    fn restore_keeps_damaged_file() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        add_wish(&open(&path, day(10)).unwrap(), "See the northern lights");
        open(&path, day(11)).unwrap();
        fs::write(&path, b"not a database").unwrap();
        fs::write(dir.join("tasksteady.db-wal"), b"left over").unwrap();
        restore(&path, &dir.join("backups/tasksteady-2027-02-11.db")).unwrap();
        let wish: String =
            open(&path, day(12)).unwrap().conn.query_row("SELECT title FROM wish", [], |r| r.get(0)).unwrap();
        assert_eq!(wish, "See the northern lights");
        assert_eq!(fs::read(dir.join("tasksteady-damaged-1.db")).unwrap(), b"not a database");
    }

    fn wishes(file: &Path) -> Vec<String> {
        let conn = Connection::open(file).unwrap();
        let mut read = conn.prepare("SELECT title FROM wish ORDER BY id").unwrap();
        read.query_map([], |r| r.get(0)).unwrap().collect::<Result<_>>().unwrap()
    }

    fn answer(file: &Path) -> Option<String> {
        Connection::open(file).unwrap().query_row("SELECT value FROM setting WHERE key = 'update_check'", [], |r| r.get(0)).ok()
    }

    fn set_answer(file: &Path, answer: &str) {
        let sql = "INSERT OR REPLACE INTO setting(key, value) VALUES('update_check', ?1)";
        Connection::open(file).unwrap().execute(sql, [answer]).unwrap();
    }

    /// The copy of day 10 holds "Old". The present file also holds "New", from day 11.
    fn two_days(dir: &Path) -> PathBuf {
        let path = dir.join("tasksteady.db");
        let db = open(&path, day(10)).unwrap();
        add_wish(&db, "Old");
        copy_now(&db, &path, day(10)).unwrap();
        drop(db);
        add_wish(&open(&path, day(11)).unwrap(), "New");
        path
    }

    #[test]
    fn a_failed_swap_puts_every_file_back() {
        let dir = folder();
        let path = dir.join("tasksteady.db");
        fs::write(&path, b"now").unwrap();
        fs::write(dir.join("tasksteady.db-wal"), b"latest").unwrap();
        assert!(swap(&path, &dir.join("missing.tmp"), "before-going-back").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"now");
        assert_eq!(fs::read(dir.join("tasksteady.db-wal")).unwrap(), b"latest");
        assert!(!dir.join("tasksteady-before-going-back-1.db").exists());
    }

    #[test]
    fn a_data_file_in_use_keeps_its_side_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = folder();
        let path = dir.join("tasksteady.db");
        let incoming = dir.join("incoming.tmp");
        fs::write(&path, b"now").unwrap();
        fs::write(dir.join("tasksteady.db-wal"), b"latest").unwrap();
        fs::write(&incoming, b"old").unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(swap(&path, &incoming, "before-going-back").is_err());
        drop(held);
        assert_eq!(fs::read(&path).unwrap(), b"now");
        assert_eq!(fs::read(dir.join("tasksteady.db-wal")).unwrap(), b"latest");
    }

    #[test]
    fn going_back_keeps_the_present_data() {
        let dir = folder();
        let path = two_days(&dir);
        go_back(&path, day(10)).unwrap();
        assert_eq!(wishes(&path), ["Old"]);
        assert_eq!(wishes(&dir.join("tasksteady-before-going-back-1.db")), ["Old", "New"]);
        go_back(&path, day(11)).unwrap();
        assert!(dir.join("tasksteady-before-going-back-2.db").exists());
    }

    #[test]
    fn a_damaged_copy_is_refused_before_anything_moves() {
        let dir = folder();
        let path = two_days(&dir);
        fs::write(dir.join("backups/tasksteady-2027-02-10.db"), b"not a database").unwrap();
        assert!(go_back(&path, day(10)).is_err());
        assert!(go_back(&path, day(9)).is_err(), "there is no copy of that day");
        // SQLite takes an empty file for a new database, and the app would open empty.
        fs::write(dir.join("backups/tasksteady-2027-02-10.db"), b"").unwrap();
        assert!(go_back(&path, day(10)).is_err());
        assert_eq!(wishes(&path), ["Old", "New"]);
        let left: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(left.iter().all(|n| !n.to_string_lossy().contains("restoring")), "{left:?}");
    }

    #[test]
    fn data_that_stays_outside_the_one_file_is_an_error() {
        let conn = Connection::open(folder().join("tasksteady.db")).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE a(b);").unwrap();
        assert!(into_one_file(&conn).is_ok());
        // SQLite keeps the mode of a database in memory, and says so without an error.
        assert!(into_one_file(&open_memory().conn).is_err());
    }

    #[test]
    fn going_back_keeps_the_answer_about_update_checks() {
        let dir = folder();
        let path = two_days(&dir);
        set_answer(&dir.join("backups/tasksteady-2027-02-10.db"), "1");
        set_answer(&dir.join("backups/tasksteady-2027-02-11.db"), "1");
        go_back(&path, day(11)).unwrap();
        assert_eq!(answer(&path), None, "not answered yet");
        set_answer(&path, "0");
        go_back(&path, day(10)).unwrap();
        assert_eq!(answer(&path).as_deref(), Some("0"));
    }

    #[test]
    fn repairing_a_damaged_file_asks_again_about_update_checks() {
        let dir = folder();
        let path = two_days(&dir);
        let copy = dir.join("backups/tasksteady-2027-02-10.db");
        set_answer(&copy, "1");
        fs::write(&path, b"not a database").unwrap();
        restore(&path, &copy).unwrap();
        assert_eq!(wishes(&path), ["Old"]);
        assert_eq!(answer(&path), None);
    }

    #[test]
    fn an_older_copy_opens_and_leaves_todays_copy_alone() {
        let dir = folder();
        let path = two_days(&dir);
        let copy = dir.join("backups/tasksteady-2027-02-10.db");
        fs::remove_file(&copy).unwrap();
        Connection::open(&copy).unwrap().execute_batch(&format!("{TABLES} {STEP_2} {STEP_3}")).unwrap();
        drop(open(&path, day(12)).unwrap());
        go_back(&path, day(10)).unwrap();
        assert_eq!(version_of(&path), VERSION);
        drop(open(&path, day(12)).unwrap());
        assert_eq!(wishes(&dir.join("backups/tasksteady-2027-02-12.db")), ["Old", "New"]);
    }

    #[test]
    fn an_empty_copy_is_not_offered_for_repair() {
        let dir = folder();
        let path = two_days(&dir);
        fs::write(dir.join("backups/tasksteady-2027-02-11.db"), b"").unwrap();
        assert_eq!(newest_copy(&path, day(12)), Some(dir.join("backups/tasksteady-2027-02-10.db")));
        assert!(restore(&path, &dir.join("backups/tasksteady-2027-02-11.db")).is_err());
        assert_eq!(wishes(&path), ["Old", "New"]);
    }

    #[test]
    fn one_file_that_cannot_move_back_does_not_keep_the_others_away() {
        let dir = folder();
        let pair = |name: &str| (dir.join(name), dir.join(format!("kept-{name}")));
        for name in ["a.db", "a.db-wal"] {
            fs::write(pair(name).1, name).unwrap();
        }
        // The -shm file is gone. It holds nothing that SQLite cannot make again.
        assert!(put_back(&[pair("a.db-wal"), pair("a.db-shm"), pair("a.db")]).is_ok());
        assert_eq!(fs::read(dir.join("a.db")).unwrap(), b"a.db");
        assert_eq!(fs::read(dir.join("a.db-wal")).unwrap(), b"a.db-wal");
        let error = put_back(&[pair("b.db-wal"), pair("b.db")]).unwrap_err();
        assert!(error.to_string().contains("kept-b.db"), "{error}");
    }

    #[test]
    fn copies_are_listed_newest_first() {
        let dir = folder();
        let path = two_days(&dir);
        drop(open(&path, day(12)).unwrap());
        let list = copy_list(&path);
        assert_eq!(list.iter().map(|c| c.0).collect::<Vec<_>>(), [day(12), day(11), day(10)]);
        assert!(list[0].1.is_some());
    }
}
