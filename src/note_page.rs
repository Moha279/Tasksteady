//! Notes, and the one note that floats above other apps.

use crate::app::{App, Gone, local, now_ms};
use crate::floating::Floater;
use crate::main_window::{Main, NOTES, sync};
use crate::{Data, LineKind, NoteWindow, view};
use tasksteady::notes;
use tasksteady::settings::{self, Mode};
use slint::{Global, PlatformError};
use std::rc::Rc;

pub struct FloatingNote {
    id: i64,
    window: NoteWindow,
    float: Rc<Floater<NoteWindow>>,
}

impl App {
    pub fn fill_notes(&self, main: &Main) -> rusqlite::Result<()> {
        let data = Data::get(&main.window);
        data.set_floating_note(notes::floating(&self.db)?.map_or(0, |n| n.id as i32));
        sync(&main.notes, view::note_rows(&notes::all(&self.db)?, self.day.get(), local));
        Ok(())
    }

    /// Shows a changed note in both places.
    fn refresh_notes(self: &Rc<Self>) {
        if let Some(f) = &*self.note.borrow()
            && let Some(Some(n)) = self.check(notes::floating(&self.db))
        {
            let (title, text) = notes::cut(&n.text);
            f.window.set_note_title(title.into());
            f.window.set_note_text(text.into());
        }
        self.refresh_main();
    }

    // ---- what a click or a key does

    pub fn add_note(self: &Rc<Self>) {
        let id = self.check(notes::add(&self.db, now_ms() / 1000));
        self.refresh_main();
        if let (Some(id), Some(main)) = (id, &*self.main.borrow()) {
            Data::get(&main.window).set_fresh_note(id as i32);
        }
    }

    /// See `Act.note-typed`.
    pub fn note_typed(self: &Rc<Self>, id: i64, title: &str, text: &str, cursor: i32) -> i32 {
        let split = notes::split_title(title, text, cursor.max(0) as usize);
        let (whole, at) = match split {
            Some((title, text, at)) => (notes::join(&title, &text), at as i32),
            None => (notes::join(title, text), -1),
        };
        self.save_note(id, &whole);
        at
    }

    /// See `Act.note-joined`.
    pub fn note_joined(self: &Rc<Self>, id: i64, title: &str, text: &str) -> i32 {
        let (title, text, at) = notes::join_title(title, text);
        self.save_note(id, &notes::join(&title, &text));
        at as i32
    }

    fn save_note(self: &Rc<Self>, id: i64, text: &str) {
        self.check(notes::set_text(&self.db, id, text, now_ms() / 1000));
        self.refresh_notes();
    }

    pub fn delete_note(self: &Rc<Self>, id: i64) {
        if let Some(Some(gone)) = self.check(notes::delete(&self.db, id)) {
            self.say("Note deleted");
            self.offer(Gone::Note(gone), "Undo");
        }
        self.show_note();
        self.refresh_main();
    }

    // ---- the floating window

    /// 0 for none.
    pub fn float_note(self: &Rc<Self>, id: i64) {
        self.check(notes::set_floating(&self.db, id));
        // The window may be the one that was clicked, so it is closed after that.
        self.later(|app| app.show_note());
        self.refresh_main();
    }

    /// The button on the Notes page. 0 for none.
    pub fn float_from_page(self: &Rc<Self>, id: i64) {
        self.float_note(id);
        // Someone who asks for a note wants to see it, also when the last one was put away.
        self.later(|app| app.open_note());
    }

    /// The entry in the tray menu.
    pub fn toggle_note(self: &Rc<Self>) {
        if self.note.borrow().is_some() {
            return self.float_note(0);
        }
        match self.check(notes::last_floating(&self.db)).flatten() {
            Some(note) => self.float_note(note.id),
            None => {
                self.place.tab.set(NOTES);
                self.open_main();
            }
        }
    }

    /// Brings the note back from its line at the top.
    pub fn open_note(self: &Rc<Self>) {
        if let Some(f) = &*self.note.borrow()
            && f.float.state().mode == Mode::Edge
        {
            // Width as in notes.slint.
            self.check(f.float.open_below(Mode::Card, 270));
        }
    }

    /// Opens or closes the window to match the stored choice.
    pub fn show_note(self: &Rc<Self>) {
        let wanted = self.check(notes::floating(&self.db)).flatten();
        self.tray.set_note_shown(wanted.is_some());
        let shown = self.note.borrow().as_ref().map(|f| f.id);
        if shown.is_some() && shown != wanted.as_ref().map(|n| n.id)
            && let Some(old) = self.note.take()
        {
            self.check(old.float.hide());
        }
        let Some(wanted) = wanted else { return };
        if self.note.borrow().is_none() {
            let window = self.new_note(wanted.id);
            *self.note.borrow_mut() = self.check(window);
        }
        self.refresh_notes();
        if let Some(f) = &*self.note.borrow() {
            self.check(f.float.show());
        }
    }

    fn new_note(self: &Rc<Self>, id: i64) -> Result<FloatingNote, Box<dyn std::error::Error>> {
        let window = NoteWindow::new().map_err(|e: PlatformError| e.to_string())?;
        crate::tips::connect(&window);
        let state = settings::load_floating(&self.db, "note")?;
        window.set_transparency(state.transparency as i32);
        let float = Floater::new(Rc::downgrade(self), &window, "note", state, LineKind::Note, App::open_note);
        macro_rules! on {
            ($event:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {
                let weak = Rc::downgrade(self);
                window.$event(move |$($arg),*| weak.upgrade().map(|$app| $body).unwrap_or_default());
            };
        }
        on!(on_typed, |app, title, text, cursor| app.note_typed(id, &title, &text, cursor));
        on!(on_joined, |app, title, text| app.note_joined(id, &title, &text));
        on!(on_unfloat, |app| app.float_note(0));
        on!(on_to_edge, |app| app.later(|app| {
            if let Some(f) = &*app.note.borrow() {
                app.check(f.float.put_away());
            }
        }));
        on!(on_fade, |app, value, last| {
            if let Some(f) = &*app.note.borrow() {
                f.window.set_transparency(f.float.fade(value, last));
            }
        });
        Ok(FloatingNote { id, window, float })
    }
}
