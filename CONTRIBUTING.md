# Contributing

Thank you for helping. Bug reports, ideas and pull requests are all welcome.

## Before you start

For a small fix, send a pull request. For a new feature or a change to how something looks, open an issue first, so we can agree on it before you spend time on it. Tasksteady stays small on purpose, and some good ideas will not fit.

Never put your own data in an issue, a test or a picture. Use invented names.

## Try it

```powershell
cargo run --example seed -- "$env:TEMP\tasksteady-dev.db"
$env:TASKSTEADY_DB = "$env:TEMP\tasksteady-dev.db"
cargo run
```

The first line makes a file with sample data. **Always set `TASKSTEADY_DB` while you develop.** Without it the app opens your real data.

## Before you send a pull request

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
```

- New behaviour comes with a test that failed before your change.
- Keep the change to one thing.
- Follow the style of the code around it. Please don't run `cargo fmt` on whole files: the project does not use its default style.
- If you touch drawing or the timer, run `cargo build --release` and `tools\measure.ps1`. Limits: 15 MB of private memory with the floating windows, 25 MB with the main window, 0% CPU when idle.
- Ask in an issue before adding a dependency.

## Where things are

| Place | What is in it |
|---|---|
| `src/lib.rs` and its modules | Rules and database. No Slint and no Win32, all unit tested |
| `src/app.rs` | The running app and the timer |
| `src/main_window.rs`, `pinned.rs`, `quickadd.rs` | One window each |
| `src/home_page.rs`, `focus_page.rs`, `note_page.rs` | One page each; the last also has the floating note |
| `src/floating.rs` | What the floating windows share |
| `src/tips.rs` | The text that names a button |
| `src/view.rs` | Turns data into rows for the screen |
| `src/win.rs` | The only file that calls Win32 |
| `src/ui_tests.rs` | Runs the real screens without a window |
| `ui/` | Slint files, one per window or page |
| `tools/` | Build, install, icon, licence, and measurement PowerShell scripts plus Inno Setup script |
| `docs/` | Screenshots and GitHub Pages showcase site |

## A new version

For the maintainer: change `version` in `Cargo.toml`, run `cargo build` so that `Cargo.lock` follows, and merge that. Then push a tag with the same number, for example `v1.0.1`. GitHub tests it, builds the installer and publishes it.

## Good to know

- Functions in the library receive the date or time as an argument, so tests control the clock.
- A day runs from 04:00 to 04:00. Use `day::logical_day`, not the calendar date.
- Write to the database first, then refresh the screen.
- A change to the tables is a new step in `src/db.rs`, with a test that old data survives.
- Page numbers (`Data.tab`) are stored in people's settings. A new page gets a new number.
- Closing the main window must drop it, or its memory stays in use.
- Set every text colour in Slint. The default follows Windows dark mode and turns white on white.
- Connect every new window with `tips::connect`, or its buttons show no text on hover.
- Avoid Ctrl+Alt shortcuts: on many European keyboards that is AltGr.

By sending a pull request you agree that your change is published under GPL-3.0.
