#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod eye_break;
mod floating;
mod focus_page;
mod home_page;
mod main_window;
mod note_page;
mod pinned;
mod quickadd;
mod review_page;
mod settings_page;
mod tips;
mod today;
#[cfg(test)]
mod ui_tests;
mod view;
mod win;

use std::time::Duration;
use tasksteady::day::Day;
use tasksteady::db::{self, Db, OpenError};

slint::include_modules!();

/// Start option used by "Start with Windows": only the floating windows appear.
const QUIET: &str = "--quiet";
/// Start option with the day of a copy and the process to wait for. Tasksteady starts itself with it.
pub const GO_BACK: &str = "--go-back";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(path) = db::default_path() else {
        win::tell("Tasksteady could not find the AppData folder. Set APPDATA or TASKSTEADY_DB and try again.");
        return Ok(());
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let back = going_back(&args);
    // While the other one runs, the data is open, and it would only be woken up.
    if let Some((_, process)) = back
        && !win::wait_for_end(process, Duration::from_secs(10))
    {
        win::tell("Tasksteady did not close in time. Nothing was changed.");
        return Ok(());
    }
    // Named after the data file, so a development run does not wake the user's own Tasksteady.
    let name = db::instance_name(&path);
    if !win::claim_single_instance(&name, || app::App::from_thread(|app| app.open_main())) {
        if back.is_some() {
            win::tell("Tasksteady was opened again before the backup was restored. Nothing was changed. Please try again.");
        }
        return Ok(());
    }
    win::on_quit_request(|| app::App::from_thread(|_| {
        let _ = slint::quit_event_loop();
    }));
    let back = back.and_then(|(day, _)| {
        let copy = db::copy_list(&path).into_iter().find(|copy| copy.0 == day);
        match db::go_back(&path, day) {
            Ok(()) => copy.map(|(day, written)| format!("Restored to {}.", view::copy_row(day, written, app::today()).text)),
            Err(e) => {
                win::tell(&format!("Tasksteady could not restore the backup. Nothing was lost.\n\n{e}"));
                None
            }
        }
    });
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
    if !args.iter().any(|a| a == QUIET) {
        app.open_main();
    }
    if let Some(text) = back {
        app.say(&text);
    }
    slint::run_event_loop_until_quit()?;
    app.shut_down();
    Ok(())
}

fn going_back(args: &[String]) -> Option<(Day, u32)> {
    match args {
        [option, day, process] if option == GO_BACK => Some((day.parse().ok()?, process.parse().ok()?)),
        _ => None,
    }
}

/// Opens the data. If it cannot be read, nothing changes until the user decides.
fn open_database(path: &std::path::Path) -> Option<Db> {
    let mut open = db::open as fn(&std::path::Path, tasksteady::db::Day) -> Result<Db, OpenError>;
    loop {
        match open(path, app::today()) {
            Ok(db) => return Some(db),
            Err(OpenError::Unreadable { newest_copy: Some(copy), detail }) => {
                let question = format!(
                    "Your Tasksteady data cannot be read ({detail}).\n\nThe newest backup is:\n{}\n\nRestore it? \
                     The unreadable file is kept next to it. Choose No to close Tasksteady without changes.",
                    copy.display()
                );
                if !win::ask(&question) {
                    return None;
                }
                if let Err(e) = db::restore(path, &copy) {
                    win::tell(&format!("The backup could not be restored: {e}"));
                    return None;
                }
            }
            Err(OpenError::Unreadable { newest_copy: None, detail }) => {
                win::tell(&format!("{} cannot be read ({detail}), and there is no backup yet. Nothing was changed.", path.display()));
                return None;
            }
            Err(OpenError::Io(e)) => {
                // A lock or a full disk is not damage, so nothing is replaced. The user learns where the copy is.
                let copy = db::newest_copy(path, app::today())
                    .map_or_else(String::new, |copy| format!("\n\nYour newest backup is:\n{}", copy.display()));
                win::tell(&format!("{} cannot be opened: {e}{copy}", path.display()));
                return None;
            }
            Err(OpenError::NoCopy(e)) => {
                let question = format!(
                    "Tasksteady could not make a backup before the upgrade: {e}.\n\n\
                     Upgrade without a backup? Choose No to close Tasksteady without changes."
                );
                if !win::ask(&question) {
                    return None;
                }
                open = db::open_without_copy;
            }
            Err(OpenError::Upgrade { copy, detail }) => {
                let copy = copy.map_or_else(String::new, |copy| format!("\n\nA backup from before it is:\n{}", copy.display()));
                win::tell(&format!("Your data could not be upgraded: {detail}.\n\nNothing was changed.{copy}"));
                return None;
            }
            Err(OpenError::Newer(copy)) => {
                let copy = copy
                    .map_or_else(String::new, |copy| format!("\n\nThe backup from before that upgrade is:\n{}", copy.display()));
                win::tell(&format!("{} was made by a newer version of Tasksteady.{copy}", path.display()));
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_back_needs_a_day_and_a_process() {
        let args = |line: &str| line.split_whitespace().map(String::from).collect::<Vec<_>>();
        let day = chrono::NaiveDate::from_ymd_opt(2027, 2, 10).unwrap();
        assert_eq!(going_back(&args("--go-back 2027-02-10 4711")), Some((day, 4711)));
        for bad in ["", "--quiet", "--go-back", "--go-back 2027-02-10", "--go-back ../x 4711", "--go-back 2027-02-10 x"] {
            assert_eq!(going_back(&args(bad)), None, "{bad}");
        }
    }
}
