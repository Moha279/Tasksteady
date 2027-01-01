#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod floating;
mod focus_page;
mod home_page;
mod main_window;
mod note_page;
mod pinned;
mod quickadd;
mod settings_page;
mod tips;
#[cfg(test)]
mod ui_tests;
mod view;
mod win;

use tasksteady::db::{self, Db, OpenError};

slint::include_modules!();

/// Start option used by "Start with Windows": only the floating windows appear.
const QUIET: &str = "--quiet";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(path) = db::default_path() else {
        win::tell("Tasksteady could not find the AppData folder. Set APPDATA or TASKSTEADY_DB and try again.");
        return Ok(());
    };
    // Named after the data file, so a development run does not wake the user's own Tasksteady.
    let name = db::instance_name(&path);
    if !win::claim_single_instance(&name, || app::App::from_thread(|app| app.open_main())) {
        return Ok(());
    }
    win::on_quit_request(|| app::App::from_thread(|_| {
        let _ = slint::quit_event_loop();
    }));
    let Some(db) = open_database(&path) else { return Ok(()) };
    // Floating windows must not take the keyboard from another app. The others ask for it themselves.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .with_winit_window_attributes_hook(|w| w.with_active(false))
        .select()?;
    let app = match app::App::start(db, path) {
        Ok(app) => app,
        Err(e) => {
            win::tell(&format!("Tasksteady could not start: {e}"));
            return Err(e);
        }
    };
    if !std::env::args().any(|a| a == QUIET) {
        app.open_main();
    }
    slint::run_event_loop_until_quit()?;
    app.shut_down();
    Ok(())
}

/// Opens the data. If it cannot be read, nothing changes until the user decides.
fn open_database(path: &std::path::Path) -> Option<Db> {
    loop {
        match db::open(path, app::today()) {
            Ok(db) => return Some(db),
            Err(OpenError::Unreadable { newest_copy: Some(copy), detail }) => {
                let question = format!(
                    "Your Tasksteady data cannot be read ({detail}).\n\nThe newest copy is:\n{}\n\nUse this copy? \
                     The unreadable file is kept beside it. Choose No to close Tasksteady and change nothing.",
                    copy.display()
                );
                if !win::ask(&question) {
                    return None;
                }
                if let Err(e) = db::restore(path, &copy) {
                    win::tell(&format!("The copy could not be put back: {e}"));
                    return None;
                }
            }
            Err(OpenError::Unreadable { newest_copy: None, detail }) => {
                win::tell(&format!("{} cannot be read ({detail}), and there is no copy yet. Nothing was changed.", path.display()));
                return None;
            }
            Err(OpenError::Io(e)) => {
                // A lock or a full disk is not damage, so nothing is replaced. The user learns where the copy is.
                let copy = db::newest_copy(path, app::today())
                    .map_or_else(String::new, |copy| format!("\n\nYour newest copy is:\n{}", copy.display()));
                win::tell(&format!("{} cannot be opened: {e}{copy}", path.display()));
                return None;
            }
        }
    }
}
