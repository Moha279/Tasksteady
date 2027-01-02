//! Text that is kept for a moment. The first line of a note is its title.

use crate::db::Db;
use crate::settings;
use rusqlite::{Result, Row, params};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Note {
    pub id: i64,
    pub text: String,
    /// Unix seconds.
    pub changed: i64,
}

fn read(r: &Row) -> Result<Note> {
    Ok(Note { id: r.get(0)?, text: r.get(1)?, changed: r.get(2)? })
}

/// Newest first. Writing in a note does not move it.
pub fn all(db: &Db) -> Result<Vec<Note>> {
    db.conn.prepare_cached("SELECT id, text, changed FROM note ORDER BY id DESC")?.query_map([], read)?.collect()
}

/// A new, empty note. An empty one that is already there is used again.
pub fn add(db: &Db, now: i64) -> Result<i64> {
    if let Some(empty) = all(db)?.into_iter().find(|n| n.text.is_empty()) {
        return Ok(empty.id);
    }
    db.conn.execute("INSERT INTO note(text, changed) VALUES('', ?1)", [now])?;
    Ok(db.conn.last_insert_rowid())
}

pub fn set_text(db: &Db, id: i64, text: &str, now: i64) -> Result<()> {
    // Pasted text brings Windows line ends, which would show up again in the title.
    let text = text.replace('\r', "");
    db.conn.execute("UPDATE note SET text = ?2, changed = ?3 WHERE id = ?1 AND text <> ?2", params![id, text, now])?;
    Ok(())
}

/// The note that floats above other apps, if it still exists.
pub fn floating(db: &Db) -> Result<Option<Note>> {
    let id = settings::get(db, "floating_note")?.and_then(|id| id.parse::<i64>().ok());
    Ok(all(db)?.into_iter().find(|n| Some(n.id) == id))
}

/// The note that floated last, or the newest one.
pub fn last_floating(db: &Db) -> Result<Option<Note>> {
    let id = settings::get(db, "last_note")?.and_then(|id| id.parse::<i64>().ok());
    let mut all = all(db)?;
    let at = all.iter().position(|n| Some(n.id) == id).unwrap_or(0);
    Ok((at < all.len()).then(|| all.swap_remove(at)))
}

/// 0 for none.
pub fn set_floating(db: &Db, id: i64) -> Result<()> {
    if id != 0 {
        settings::set(db, "last_note", &id.to_string())?;
    }
    settings::set(db, "floating_note", &id.to_string())
}

/// Returns the deleted note, so that it can be put back.
pub fn delete(db: &Db, id: i64) -> Result<Option<Note>> {
    let note = all(db)?.into_iter().find(|n| n.id == id);
    // The next new note can get the same number.
    if floating(db)?.is_some_and(|n| n.id == id) {
        set_floating(db, 0)?;
    }
    db.conn.execute("DELETE FROM note WHERE id = ?1", [id])?;
    Ok(note)
}

/// Returns its number.
pub fn put_back(db: &Db, n: &Note) -> Result<i64> {
    // A note that was added in between may have taken the number.
    let taken = all(db)?.iter().any(|other| other.id == n.id);
    let id = (!taken).then_some(n.id);
    db.conn.execute("INSERT INTO note(id, text, changed) VALUES(?1, ?2, ?3)", params![id, n.text, n.changed])?;
    Ok(db.conn.last_insert_rowid())
}

/// The title and the rest.
pub fn cut(text: &str) -> (&str, &str) {
    text.split_once('\n').unwrap_or((text, ""))
}

pub fn join(title: &str, rest: &str) -> String {
    if rest.is_empty() { title.into() } else { format!("{title}\n{rest}") }
}

/// Splits a title into which a line break was typed or pasted. `cursor` is the place in the title, in bytes.
/// Returns the new title, the new text, and the place of the cursor in that text.
pub fn split_title(title: &str, rest: &str, cursor: usize) -> Option<(String, String, usize)> {
    let (head, moved) = title.split_once('\n')?;
    let clean = |s: &str| s.replace('\r', "");
    let before = title.get(head.len() + 1..cursor).map_or(0, |s| clean(s).len());
    let moved = clean(moved);
    let text = if rest.is_empty() { moved } else { format!("{moved}\n{rest}") };
    Some((clean(head), text, before))
}

/// Moves the first line of the text up to the end of the title.
/// Returns the new title, the new text, and the place where the two parts met.
pub fn join_title(title: &str, rest: &str) -> (String, String, usize) {
    let (up, rest) = cut(rest);
    (format!("{title}{up}"), rest.into(), title.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory;

    #[test]
    fn first_line_is_the_title() {
        for (text, title, rest) in [("", "", ""), ("Milk", "Milk", ""), ("Shopping\noats\ncoffee", "Shopping", "oats\ncoffee")] {
            assert_eq!(cut(text), (title, rest));
            assert_eq!(join(title, rest), text);
        }
        assert_eq!(cut(&join("", "only text")), ("", "only text"));
    }

    fn split(title: &str, rest: &str, cursor: usize) -> (String, String, usize) {
        split_title(title, rest, cursor).unwrap()
    }

    #[test]
    fn pasted_windows_line_ends_are_not_kept() {
        let db = open_memory();
        let id = add(&db, 1).unwrap();
        set_text(&db, id, "Shopping\r\noats", 2).unwrap();
        assert_eq!(all(&db).unwrap()[0].text, "Shopping\noats");
    }

    #[test]
    fn enter_in_the_title_moves_the_rest_down() {
        assert_eq!(split_title("Shopping", "oats", 8), None);
        assert_eq!(split("Shopping\n", "", 9), ("Shopping".into(), "".into(), 0));
        assert_eq!(split("Shop\nping", "oats", 5), ("Shop".into(), "ping\noats".into(), 0));
        assert_eq!(split("Shopping\n", "oats", 9), ("Shopping".into(), "\noats".into(), 0));
    }

    #[test]
    fn pasted_lines_and_windows_line_ends() {
        // The cursor stands behind what was pasted. An umlaut takes two bytes.
        assert_eq!(split("Lab\r\nT\u{fc}r 2\r\nB 14", "", 17), ("Lab".into(), "T\u{fc}r 2\nB 14".into(), 11));
        assert_eq!(split("A\nB", "", 99), ("A".into(), "B".into(), 0), "a wrong place does no harm");
    }

    #[test]
    fn backspace_joins_the_lines_again() {
        assert_eq!(join_title("Shop", "ping\noats"), ("Shopping".into(), "oats".into(), 4));
        assert_eq!(join_title("Shop", ""), ("Shop".into(), "".into(), 4));
    }

    #[test]
    fn an_empty_note_is_used_again() {
        let db = open_memory();
        let first = add(&db, 1).unwrap();
        assert_eq!(add(&db, 2).unwrap(), first);
        set_text(&db, first, "Milk", 3).unwrap();
        let second = add(&db, 4).unwrap();
        let texts: Vec<(i64, String, i64)> = all(&db).unwrap().into_iter().map(|n| (n.id, n.text, n.changed)).collect();
        assert_eq!(texts, [(second, "".into(), 4), (first, "Milk".into(), 3)]);
        set_text(&db, first, "Milk", 9).unwrap();
        assert_eq!(all(&db).unwrap()[1].changed, 3, "the same text is no change");
    }

    #[test]
    fn a_new_note_does_not_float_in_place_of_a_deleted_one() {
        let db = open_memory();
        let id = add(&db, 1).unwrap();
        assert_eq!(floating(&db).unwrap(), None);
        set_floating(&db, id).unwrap();
        assert_eq!(floating(&db).unwrap().unwrap().id, id);
        delete(&db, id).unwrap();
        assert_eq!(add(&db, 2).unwrap(), id, "the number is used again");
        assert_eq!(floating(&db).unwrap(), None);
    }

    #[test]
    fn delete_and_undo() {
        let db = open_memory();
        let id = add(&db, 1).unwrap();
        set_text(&db, id, "Milk", 1).unwrap();
        let gone = delete(&db, id).unwrap().unwrap();
        assert!(all(&db).unwrap().is_empty());
        put_back(&db, &gone).unwrap();
        assert_eq!(all(&db).unwrap(), std::slice::from_ref(&gone));
        delete(&db, id).unwrap();
        assert_eq!(add(&db, 2).unwrap(), id, "the number is free again");
        put_back(&db, &gone).unwrap();
        assert_eq!(all(&db).unwrap().len(), 2, "nothing is overwritten");
        assert_eq!(delete(&db, 99).unwrap(), None);
    }

    #[test]
    fn the_note_that_floated_last_is_remembered() {
        let db = open_memory();
        assert_eq!(last_floating(&db).unwrap(), None);
        let mut ids = Vec::new();
        for text in ["one", "two", "three"] {
            ids.push(add(&db, 1).unwrap());
            set_text(&db, ids[ids.len() - 1], text, 1).unwrap();
        }
        assert_eq!(last_floating(&db).unwrap().unwrap().text, "three", "the newest at first");
        set_floating(&db, ids[0]).unwrap();
        set_floating(&db, 0).unwrap();
        assert_eq!(last_floating(&db).unwrap().unwrap().text, "one");
        delete(&db, ids[0]).unwrap();
        assert_eq!(last_floating(&db).unwrap().unwrap().text, "three");
    }
}
