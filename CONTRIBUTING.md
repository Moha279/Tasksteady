# Contributing

Thank you for helping. Bug reports, ideas and pull requests are all welcome.

## Before you start

For a small fix, send a pull request. For a new feature or a change to how something looks, open an issue first, so we can agree on it before you spend time on it. Tasksteady stays small on purpose, and some good ideas will not fit.

Never put your own data in an issue, a test or a picture. Use invented names.

## Try it

You need Windows 11, Rust 1.101.0 (the version the checks on GitHub use), the MSVC C++ build tools with the Windows SDK, and PowerShell 7 for the scripts in `tools/`.

```powershell
cargo run --example seed -- "$env:TEMP\tasksteady-dev.db"
$env:TASKSTEADY_DB = "$env:TEMP\tasksteady-dev.db"
cargo run
```

The first line makes a file with sample data. **Always set `TASKSTEADY_DB` while you develop.** Without it the app opens your real data.

Two things reach beyond that file. "Start with Windows" in Settings changes the entry of the real program. And the tests register global shortcuts for a moment.

## Before you send a pull request

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
```

- New behaviour comes with a test that failed before your change.
- Keep the change to one thing.
- Follow the style of the code around it. The project does not use the default style of `cargo fmt`, so `rustfmt.toml` turns it off.
- If you touch drawing or the timer, run `cargo build --release` and `tools\measure.ps1`. Limits: 15 MB of private memory with the floating windows, 25 MB with the main window, 0% CPU when idle.
- Ask in an issue before adding a dependency.

## Where things are

| Place | What is in it |
|---|---|
| `src/lib.rs` and its modules | Rules and database. No Slint and no Win32, all unit tested |
| `src/main.rs` | The start: one running copy, the data file, and a backup that is put back |
| `src/app.rs` | The running app and the timer |
| `src/main_window.rs`, `pinned.rs`, `quickadd.rs` | One window each. The first also has the forms and the pages without a file of their own |
| `src/home_page.rs`, `focus_page.rs`, `review_page.rs`, `settings_page.rs`, `note_page.rs` | One page each; the last also has the floating note |
| `src/today.rs` | What the Today page shows and where each thing stands |
| `src/eye_break.rs` | The eye breaks: the warning and the dark screens |
| `src/floating.rs` | What the floating windows share |
| `src/tips.rs` | The text that names a button |
| `src/view.rs` | Turns data into rows for the screen |
| `src/win.rs` | The only file that calls Win32 |
| `src/ui_tests.rs` | Runs the real screens without a window |
| `ui/` | Slint files, one per window or page, and the four below |
| `ui/data.slint` | Everything Rust and the main window tell each other |
| `ui/parts.slint`, `ui/form.slint`, `ui/theme.slint` | Shared controls, the form for adding and editing, and the colours, fonts and icons |
| `tools/` | Build, install, icon, licence, and measurement PowerShell scripts plus Inno Setup script |
| `docs/` | Screenshots and GitHub Pages showcase site |

## From a click to the screen

A screen in `ui/` calls a function of `Act` (in `data.slint`). `main_window.rs` or the file of the page connects it to a method of `App`. That method writes to the database through the library and then calls `refresh`, which reads the data again and fills `Data`. The screens only draw what stands in `Data`. They keep no data of their own.

## A new version

For the maintainer: bring `README.md`, the page in `docs/`, the pictures and the measurements up to date. Then change `version` in `Cargo.toml`, run `cargo build` so that `Cargo.lock` follows, and merge that. Then push a tag with the same number, for example `v1.0.1`. GitHub tests it, builds the installer and publishes it.

## Good to know

- Functions in the library receive the date or time as an argument, so tests control the clock.
- A day runs from 04:00 to 04:00. Use `day::logical_day`, not the calendar date.
- Write to the database first, then refresh the screen.
- A change to the tables is a new step at the end of `STEPS` in `src/db.rs`, with a test that old data survives. A step that was released never changes, because people's files have already run it.
- Page numbers (`Data.tab`) are stored in people's settings. A new page gets a new number.
- Closing the main window must drop it, or its memory stays in use.
- Set every text colour in Slint. The default follows Windows dark mode and turns white on white.
- Screen readers get nothing from the app yet: Slint's `accessibility` feature is not compiled in. New controls still get a role and a label, for the day it is.
- Connect every new window with `tips::connect`, or its buttons show no text on hover.
- Avoid Ctrl+Alt shortcuts: on many European keyboards that is AltGr.

By sending a pull request you agree that your change is published under GPL-3.0.
