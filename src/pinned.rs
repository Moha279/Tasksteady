//! The one list that floats above other apps.

use crate::app::App;
use crate::floating::Floater;
use crate::main_window::sync;
use crate::{FormKind, LineKind, PinRow, PinnedWindow, view};
use tasksteady::settings::{self, Mode, PinnedList};
use tasksteady::routines;
use slint::{PlatformError, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

pub struct Pinned {
    window: PinnedWindow,
    pub float: Rc<Floater<PinnedWindow>>,
    names: Rc<VecModel<SharedString>>,
    rows: Rc<VecModel<PinRow>>,
    choices: RefCell<Vec<PinnedList>>,
}

impl App {
    /// The button beside a list. `key` as in `Data.pinned`.
    pub fn toggle_pin(self: &Rc<Self>, key: i32) {
        let now = self.check(settings::pinned_list(&self.db)).flatten();
        let list = match key {
            _ if key == view::pin_key(now) => None,
            view::INBOX => Some(PinnedList::Inbox),
            view::NEXT7 => Some(PinnedList::Next7),
            own if own > 0 => Some(PinnedList::Own(own as i64)),
            _ => Some(PinnedList::Today),
        };
        self.pin(list);
        // Someone who asks for a list wants to see it, also when the last one was put away.
        self.later(|app| app.open_list());
    }

    /// The entry in the tray menu.
    pub fn toggle_list(self: &Rc<Self>) {
        let now = self.check(settings::pinned_list(&self.db)).flatten();
        self.pin(if now.is_some() { None } else { self.check(settings::last_pinned_list(&self.db)) });
    }

    /// Brings the list back from its line at the top.
    pub fn open_list(self: &Rc<Self>) {
        if let Some(p) = &*self.pinned.borrow()
            && p.float.state().mode == Mode::Edge
        {
            // Width as in pinned.slint.
            self.check(p.float.open_below(Mode::Card, 300));
        }
    }

    pub fn pin(self: &Rc<Self>, list: Option<PinnedList>) {
        self.check(settings::set_pinned_list(&self.db, list));
        // The window may be the one that was clicked, so it is closed after that.
        self.later(|app| app.show_pinned());
        self.refresh_main();
    }

    /// Opens or closes the window to match the stored choice.
    pub fn show_pinned(self: &Rc<Self>) {
        let wanted = self.check(settings::pinned_list(&self.db)).flatten().is_some();
        self.tray.set_list_shown(wanted);
        if !wanted {
            if let Some(old) = self.pinned.take() {
                self.check(old.float.hide());
            }
            return;
        }
        if self.pinned.borrow().is_none() {
            let result = self.new_pinned();
            *self.pinned.borrow_mut() = self.check(result);
        }
        self.refresh_pinned();
        if let Some(p) = &*self.pinned.borrow() {
            self.check(p.float.show());
        }
    }

    fn new_pinned(self: &Rc<Self>) -> Result<Pinned, Box<dyn std::error::Error>> {
        let window = PinnedWindow::new().map_err(|e: PlatformError| e.to_string())?;
        crate::tips::connect(&window);
        let state = settings::load_floating(&self.db, "pinned")?;
        window.set_transparency(state.transparency as i32);
        let float = Floater::new(Rc::downgrade(self), &window, "pinned", state, LineKind::Tasks, App::open_list);
        let names = Rc::new(VecModel::default());
        let rows = Rc::new(VecModel::default());
        window.set_lists(names.clone().into());
        window.set_rows(rows.clone().into());

        macro_rules! on {
            ($event:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {
                let weak = Rc::downgrade(self);
                window.$event(move |$($arg),*| if let Some($app) = weak.upgrade() { $body });
            };
        }
        on!(on_unpin, |app| app.pin(None));
        on!(on_to_edge, |app| app.later(|app| {
            if let Some(p) = &*app.pinned.borrow() {
                app.check(p.float.put_away());
            }
        }));
        on!(on_pick, |app, i| {
            let list = app.pinned.borrow().as_ref().and_then(|p| p.choices.borrow().get(i as usize).copied());
            app.pin(list);
        });
        on!(on_fade, |app, value, last| {
            if let Some(p) = &*app.pinned.borrow() {
                p.window.set_transparency(p.float.fade(value, last));
            }
        });
        on!(on_finish_task, |app, id| app.finish_task(id as i64, true));
        on!(on_focus_task, |app, id| app.focus_task(id as i64));
        on!(on_tick_routine, |app, id, on| app.change(routines::set_tick(&app.db, id as i64, app.day.get(), on)));
        on!(on_focus_routine, |app, id| app.focus_routine(id as i64));
        on!(on_log_pages, |app, book| {
            app.open_main();
            app.open_form(FormKind::LogPages, 0, book);
        });
        Ok(Pinned { window, float, names, rows, choices: RefCell::default() })
    }

    pub fn refresh_pinned(self: &Rc<Self>) {
        if let Some(p) = &*self.pinned.borrow() {
            self.check(self.fill_pinned(p));
        }
    }

    fn fill_pinned(&self, p: &Pinned) -> rusqlite::Result<()> {
        let Some(list) = settings::pinned_list(&self.db)? else { return Ok(()) };
        let (names, lists) = view::pin_choices(&self.db)?;
        let picked = lists.iter().position(|l| *l == list).unwrap_or(0);
        p.window.set_heading((&names[picked]).into());
        p.window.set_picked(picked as i32);
        sync(&p.names, names.into_iter().map(SharedString::from).collect());
        *p.choices.borrow_mut() = lists;
        let rows = view::pin_rows(&self.db, list, self.day.get())?;
        // Row heights as in pinned.slint.
        p.window.set_rows_height(rows.iter().map(|r| if r.is_task { 34.0 } else { 38.0 }).sum());
        sync(&p.rows, rows);
        Ok(())
    }
}
