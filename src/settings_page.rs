//! The Settings page.

use crate::app::{App, on};
use crate::main_window::{Main, sync};
use crate::view::{self, Check, Quick};
use crate::{Act, Data, win};
use slint::Global;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::rc::Rc;
use tasksteady::focus::Phase;
use tasksteady::{db, settings};
use tasksteady::shortcut::{Keys, Pressed};
use tasksteady::update::{self, Version};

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
        sync(&main.copies, copies.collect());
        data.set_update_check(settings::flag(&self.db, "update_check")? == Some(true));
        data.set_update_running(self.update.get() == Check::Running);
        data.set_update_text(view::check_text(self.update.get(), self.day.get()).into());
        data.set_version(Version::running().to_string().into());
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
        on!(self, act, on_keys_pressed, |app| app.keys_pressed(&win::pressed()));
        on!(self, act, on_open_folder, |app| {
            let file = std::path::absolute(&app.db_path).unwrap_or_else(|_| app.db_path.clone());
            app.open_outside(file.parent().unwrap_or(&file).as_os_str());
        });
        on!(self, act, on_copy_now, |app| {
            // The computer may have slept through 04:00, and the copy of the day before has to stay.
            app.check_day();
            if app.check(db::copy_now(&app.db, &app.db_path, app.day.get())).is_some() {
                app.say("Copied. The newest copy is from now.");
            }
            app.refresh_main();
        });
        on!(self, act, on_go_back, |app, day| app.go_back(&day));
        on!(self, act, on_set_update_check, |app, on| {
            app.check(settings::set_flag(&app.db, "update_check", on));
            app.refresh_main();
            app.look_for_update(false);
        });
        on!(self, act, on_check_now, |app| app.look_for_update(true));
        on!(self, act, on_download, |app| app.open_release(Version::installer));
        on!(self, act, on_what_is_new, |app| app.open_release(Version::page));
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

    // ---- a new version

    pub fn new_version(&self) -> rusqlite::Result<Option<Version>> {
        Ok(update::waiting(settings::get(&self.db, "update_found")?.as_deref(), Version::running()))
    }

    fn open_release(self: &Rc<Self>, address: fn(Version) -> String) {
        if let Some(version) = self.check(self.new_version()).flatten() {
            self.open_outside(address(version).as_ref());
        }
    }

    /// The only place that uses the internet. Without `asked` it runs once a day, and only if the user agreed.
    pub fn look_for_update(self: &Rc<Self>, asked: bool) {
        if self.update.get() == Check::Running {
            return;
        }
        if self.check(update::may_look(&self.db, asked, self.day.get())) != Some(true) {
            return;
        }
        self.update.set(Check::Running);
        self.refresh_main();
        std::thread::spawn(move || {
            let found = win::redirect_of(update::HOST, update::PATH).ok().and_then(|to| Version::from_location(&to));
            App::from_thread(move |app| app.update_answered(found, asked));
        });
    }

    fn update_answered(self: &Rc<Self>, found: Option<Version>, asked: bool) {
        self.update.set(match found {
            Some(version) => {
                self.check(settings::set(&self.db, "update_found", &version.to_string()));
                if version > Version::running() { Check::Nothing } else { Check::Newest(chrono::Local::now().naive_local()) }
            }
            None if asked => Check::Failed,
            None => Check::Nothing,
        });
        self.refresh_main();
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

    fn keys_pressed(self: &Rc<Self>, pressed: &Pressed) {
        if !self.keys_state.get().waits() {
            return;
        }
        let keys = match Keys::from_pressed(pressed) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::now_ms;
    use crate::main_window::SETTINGS;
    use chrono::Days;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{Platform, WindowAdapter};
    use slint::{Model, PlatformError};
    use tasksteady::focus::Target;

    struct Headless;

    impl Platform for Headless {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
        }
    }

    /// The whole app on its Settings page, with data from yesterday and the shortcut off. Its timers never run,
    /// so nothing reaches the screen or the tray.
    fn app(name: &str) -> Rc<App> {
        let dir = std::env::temp_dir().join(format!("tasksteady-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("tasksteady.db");
        let db = db::open(&path, crate::app::today() - Days::new(1)).unwrap();
        settings::set_flag(&db, "quick_add_on", false).unwrap();
        slint::platform::set_platform(Box::new(Headless)).unwrap();
        let app = App::start(db, path).unwrap();
        app.place.tab.set(SETTINGS);
        app.open_main();
        app
    }

    /// Something of the page that is open.
    fn page<T>(app: &App, read: impl FnOnce(Data, Act) -> T) -> T {
        let main = app.main.borrow();
        let window = &main.as_ref().unwrap().window;
        read(Data::get(window), Act::get(window))
    }

    #[test]
    fn a_copy_after_a_night_asleep_belongs_to_the_new_day() {
        let app = app("copy");
        let before = app.day.get() - Days::new(1);
        app.day.set(before);
        let old = db::copy_list(&app.db_path);
        page(&app, |_, act| act.invoke_copy_now());
        let copies = db::copy_list(&app.db_path);
        assert_eq!(copies.iter().map(|copy| copy.0).collect::<Vec<_>>(), [app.day.get(), before]);
        assert_eq!(copies[1..], old, "not written again");
    }

    #[test]
    fn a_refresh_leaves_the_same_copies_alone() {
        let app = app("same");
        let copies = || page(&app, |data, _| data.get_copies());
        let shown = copies();
        assert_eq!(shown.row_count(), 1);
        app.refresh_main();
        assert!(copies() == shown, "new rows would lose the keyboard");
        app.check(db::copy_now(&app.db, &app.db_path, app.day.get()));
        app.refresh_main();
        assert_eq!(copies().row_count(), 2);
    }

    #[test]
    fn going_back_waits_for_the_session_to_end() {
        let app = app("back");
        let refused = |phase| {
            assert!(app.timer.borrow().phase() == phase);
            app.say("");
            app.go_back("2027-02-10");
            assert_eq!(page(&app, |data, _| data.get_message()), "Stop the running session first.", "{phase:?}");
        };
        app.timer.borrow_mut().start(Target::plain(), now_ms());
        refused(Phase::Running);
        app.timer.borrow_mut().pause(now_ms());
        refused(Phase::Paused);
        app.timer.borrow_mut().finish(now_ms());
        app.timer.borrow_mut().start_break(now_ms());
        refused(Phase::Break);
    }

    #[test]
    fn new_keys_are_kept_only_if_they_can_be_used() {
        let app = app("keys");
        let keys = |key| Keys { alt: true, key };
        // F7 to F9. The tests in win.rs use F10 and F11.
        let (old, taken, new) = (keys(0x76), keys(0x77), keys(0x78));
        let press = |keys: Keys, shift| {
            app.wait_for_keys(true);
            app.keys_pressed(&Pressed { shift, ctrl: false, alt: true, win: false, key: Some(keys.key) });
        };
        let stored = || settings::get(&app.db, "quick_add_keys").unwrap();
        app.keys.set(old);
        settings::set_flag(&app.db, "quick_add_on", true).unwrap();
        app.start_hotkey();
        assert!(app.keys_state.get() == Quick::Ours);

        press(new, false);
        assert!(matches!(app.keys_state.get(), Quick::Refused(_)));
        assert!((app.keys.get(), stored()) == (old, None));

        let other = win::Hotkey::start(|| {});
        assert!(other.set(Some(taken)));
        press(taken, true);
        assert!(app.keys_state.get() == Quick::InUse(taken));
        assert!((app.keys.get(), stored()) == (old, None));
        assert!(!other.set(Some(old)), "the old keys still work");

        press(new, true);
        assert!(app.keys_state.get() == Quick::Ours);
        assert!((app.keys.get(), stored()) == (new, Some(new.to_string())));
        assert!(other.set(Some(old)), "the old keys are free");
        app.hotkey.set(None);
    }
}
