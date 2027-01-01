//! The Settings page.

use crate::app::{App, on};
use crate::main_window::Main;
use crate::view::{self, Quick};
use crate::{Act, Data, win};
use slint::{Global, ModelRc, VecModel};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::Rc;
use tasksteady::focus::Phase;
use tasksteady::{db, settings};
use tasksteady::shortcut::Keys;

const SOURCE: &str = "https://github.com/Moha279/Tasksteady";

/// The installer puts this list beside the program. A development run has none.
fn licences() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("third-party.txt")).filter(|file| file.exists())
}

impl App {
    pub fn fill_settings(&self, main: &Main) -> rusqlite::Result<()> {
        let data = Data::get(&main.window);
        data.set_autostart(win::autostart_enabled());
        self.show_keys(&data);
        data.set_sound(settings::flag(&self.db, "sound")? != Some(false));
        let copies = db::copy_list(&self.db_path).into_iter().map(|(day, at)| view::copy_row(day, at, self.day.get()));
        data.set_copies(ModelRc::new(VecModel::from_iter(copies)));
        data.set_version(env!("CARGO_PKG_VERSION").into());
        data.set_licences(licences().is_some());
        Ok(())
    }

    pub fn connect_settings(self: &Rc<Self>, act: &Act) {
        on!(self, act, on_set_autostart, |app, on| app.set_autostart(on));
        on!(self, act, on_set_sound, |app, on| {
            app.check(settings::set_flag(&app.db, "sound", on));
            app.refresh_main();
        });
        on!(self, act, on_set_quick_on, |app, on| {
            app.check(settings::set_flag(&app.db, "quick_add_on", on));
            app.start_hotkey();
        });
        on!(self, act, on_wait_for_keys, |app, on| app.wait_for_keys(on));
        on!(self, act, on_keys_pressed, |app| app.keys_pressed());
        on!(self, act, on_open_folder, |app| {
            let file = std::path::absolute(&app.db_path).unwrap_or_else(|_| app.db_path.clone());
            app.open_outside(file.parent().unwrap_or(&file).as_os_str());
        });
        on!(self, act, on_copy_now, |app| {
            if app.check(db::copy_now(&app.db, &app.db_path, app.day.get())).is_some() {
                app.say("Copied. The newest copy is from now.");
            }
            app.refresh_main();
        });
        on!(self, act, on_go_back, |app, day| app.go_back(&day));
        on!(self, act, on_open_source, |app| app.open_outside(SOURCE.as_ref()));
        on!(self, act, on_open_licences, |app| {
            if let Some(file) = licences() {
                app.open_outside(file.as_os_str());
            }
        });
    }

    /// Starts Tasksteady once more and closes this one. The new one puts the copy in place, because only then
    /// the data file is surely closed. If it cannot start, nothing has changed.
    fn go_back(self: &Rc<Self>, day: &str) {
        if matches!(self.timer.borrow().phase(), Phase::Running | Phase::Paused | Phase::Break) {
            return self.say("Stop the running session first.");
        }
        let started = std::env::current_exe().and_then(|program| {
            std::process::Command::new(program).args([crate::GO_BACK, day, &std::process::id().to_string()]).spawn()
        });
        match started {
            Ok(next) => {
                win::let_to_front(next.id());
                let _ = slint::quit_event_loop();
            }
            Err(e) => self.say(&format!("Tasksteady could not start again, so nothing was changed: {e}")),
        }
    }

    // ---- the quick add shortcut

    fn show_keys(&self, data: &Data) {
        let (state, keys) = (self.keys_state.get(), self.keys.get());
        let (words, bad) = view::quick_words(state, keys);
        data.set_quick_on(state != Quick::Off);
        data.set_quick_waiting(state.waits());
        data.set_quick_keys(keys.to_string().into());
        data.set_quick_words(words.into());
        data.set_quick_bad(bad);
    }

    fn set_keys_state(&self, state: Quick) {
        self.keys_state.set(state);
        if !state.waits() {
            self.tray.set_quick_add_text(view::quick_tray(state, self.keys.get()).into());
        }
        if let Some(main) = &*self.main.borrow() {
            self.show_keys(&Data::get(&main.window));
        }
    }

    /// Asks Windows for the saved keys, or gives them back if the shortcut is off.
    pub fn start_hotkey(&self) {
        let on = self.check(settings::flag(&self.db, "quick_add_on")).flatten() != Some(false);
        self.hotkey.set(on.then_some(self.keys.get()));
        self.settle_keys(on);
    }

    fn settle_keys(&self, on: bool) {
        self.set_keys_state(match (on, self.hotkey.is_held()) {
            (false, _) => Quick::Off,
            (true, true) => Quick::Ours,
            (true, false) => Quick::Taken,
        });
    }

    /// The shortcut was used in any app. While new keys are awaited, it means: keep these.
    pub fn hotkey_pressed(self: &Rc<Self>) {
        if self.keys_state.get().waits() {
            self.wait_for_keys(false);
        } else {
            self.quick_add();
        }
    }

    pub fn wait_for_keys(&self, on: bool) {
        match (on, self.keys_state.get()) {
            (true, Quick::Ours | Quick::Taken) => self.set_keys_state(Quick::Waiting),
            // Only an active shortcut can wait.
            (false, state) if state.waits() => self.settle_keys(true),
            _ => {}
        }
    }

    fn keys_pressed(self: &Rc<Self>) {
        if !self.keys_state.get().waits() {
            return;
        }
        let keys = match Keys::from_pressed(&win::pressed()) {
            Ok(keys) => keys,
            Err(why) => return self.set_keys_state(Quick::Refused(why)),
        };
        if !self.hotkey.set(Some(keys)) {
            return self.set_keys_state(Quick::InUse(keys));
        }
        if self.check(settings::set(&self.db, "quick_add_keys", &keys.to_string())).is_none() {
            return self.start_hotkey();
        }
        self.keys.set(keys);
        self.settle_keys(true);
        self.say(&format!("Quick add now opens with {keys}."));
    }

    fn open_outside(self: &Rc<Self>, target: &OsStr) {
        if !win::open(target) {
            self.say(&format!("Windows could not open {}", target.to_string_lossy()));
        }
    }

    /// The tray has the same switch.
    pub fn set_autostart(self: &Rc<Self>, on: bool) {
        self.check(win::autostart(on));
        self.tray.set_autostart(win::autostart_enabled());
        self.refresh_main();
    }

    /// Tells that the timer or a break has ended.
    pub fn play_sound(&self) {
        if self.check(settings::flag(&self.db, "sound")).flatten() != Some(false) {
            win::play_done_sound();
        }
    }
}
