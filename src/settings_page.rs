//! The Settings page.

use crate::app::{App, on};
use crate::main_window::Main;
use crate::{Act, Data, win};
use slint::Global;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::Rc;
use tasksteady::settings;

const SOURCE: &str = "https://github.com/Moha279/Tasksteady";

/// The installer puts this list beside the program. A development run has none.
fn licences() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("third-party.txt")).filter(|file| file.exists())
}

impl App {
    pub fn fill_settings(&self, main: &Main) -> rusqlite::Result<()> {
        let data = Data::get(&main.window);
        data.set_autostart(win::autostart_enabled());
        data.set_sound(settings::flag(&self.db, "sound")? != Some(false));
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
        on!(self, act, on_open_source, |app| app.open_outside(SOURCE.as_ref()));
        on!(self, act, on_open_licences, |app| {
            if let Some(file) = licences() {
                app.open_outside(file.as_os_str());
            }
        });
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
