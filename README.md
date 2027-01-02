# Tasksteady

**Your whole day in one app. So light, you forget it is running.**

Tasks, routines, goals, reading, notes and a focus timer for Windows 11. While it waits for you, it takes **4 MB of memory and 0% CPU**. No account, no cloud, no ads.

[![Download for Windows](docs/images/download.svg)](https://github.com/Moha279/Tasksteady/releases/latest/download/Tasksteady-Setup.exe)

Try the [interactive page](https://moha279.github.io/Tasksteady/) or watch the [full-HD tour](docs/media/demo.mp4).

![A tour: tick off two things on Home, see the lines to the goals on Today, start the timer from a task, look at Goals, Review and Notes](docs/images/tour.gif)

## What makes it different

Many apps have a list, a habit tracker or a timer. In Tasksteady they work together, so you do things once and the rest follows.

- **One ring a day shows how steady you are.** Tasks and routines count together, and the ring fills with the share of your plan you did. From 80% on, it was a good day. You see the week or the month at a glance, not just a number of ticks.
- **You see why you do it.** On the Today page, a coloured line runs from a task or routine to the goal it helps. Finish it, and the line turns to full colour.
- **Your focus time ticks off your routines.** Plan "Study, 60 minutes", start the timer, and the routine fills up by itself. At 60 minutes it is done.
- **Books are part of your day.** Type in the pages you read once. The book moves to page 268 of 352, today's reading routine fills up, and your goal "Finish Walden" moves with it.
- **A review each week.** One page shows what happened and which goals moved. Write down what worked and what you will change.
- **Windows that get out of the way.** Minimize the timer, the list or the note to a thin line at the top edge of your screen. The timer's line still shows the time passing. One click brings each back.
- **Timer, list and note float where you work.** Each one stays on top of your other apps, with its own transparency.
- **Your eyes get a break too.** Switch on eye breaks, and every 20 minutes your screens turn black for 20 seconds, so you look into the distance.

## Light enough to leave open all day

Your to-do list should not slow down your computer. Tasksteady works when you need it and rests when you don't.

- **4 MB of memory** while the timer waits on your screen.
- **0% CPU** when nothing happens.
- **About 12 MB at most** with the main window open, even with 500 tasks and a year of history.
- **About 7 MB to download**, and installed in a few seconds.
- **No browser hidden inside.** It is written in Rust and draws its own windows with [Slint](https://slint.dev).

<details>
<summary>See the measurements</summary>

Release build with 500 tasks and a year of days, on 2 January 2027. Memory is private memory, the part only Tasksteady uses.

| Situation | Memory | CPU, one core |
|---|---|---|
| Timer window, idle | 4.0 MB | 0% |
| Timer running, list and note floating | 7.6 MB | 0.09% |
| All three minimized to lines | 7.6 MB | 0.06% |
| Main window open, any page | 9.4 to 11.9 MB | up to 0.3% |
| Eye break, screens black (version 1.2.0) | 8.4 to 10.7 MB | up to 1% |

CPU use has short peaks now and then. Measure it yourself with `tools\measure.ps1`.

</details>

## What it does

- **Home** has a ring for each day, by week or by month. Below it are your next tasks and routines, your goals and your numbers.
- **Today** has the tasks you chose for the day, what is due, and your routines. Lines show which goal each one helps.
- **Tasks** are sorted by priority: urgent and important, only important, only urgent, neither. There is also an inbox, the next seven days and your own lists.
- **Focus** is a Pomodoro timer and a stopwatch. Press Start and go. You can pick a subject, a routine or a task, but you don't have to. Breaks start manually or automatically. Each session can take a note, and you can change what it was for.
- **Routines** can be a simple tick, a number of minutes, or pages of a book. The week table shows what you did.
- **Goals** are for this week, this quarter or the whole year. A goal follows its tasks or a book and shows the focus time you gave it. Routines can belong to it too.
- **Review** has one page for each week: your good days, focus time, finished tasks and pages, the progress of each goal, and two short notes.
- **Notes** hold something for a moment. Copy it, then delete it.
- **Settings** has your backups, the quick add shortcut, sound, updates and starting with Windows.

Finished, moved or deleted a task by mistake? Click **Undo** at the bottom of the window. Deleted notes and focus sessions come back the same way.

### Three things stay on top of your other apps

![The floating timer, the floating list and a floating note](docs/images/floating.png)

The timer, one list and one note can float above everything else. You can move them and make them see-through. Each of them can be minimized to a line at the top of the screen; click the line to get it back.

Press **Ctrl+Shift+Space** in any app to write down a task. End it with `!1` to `!4` to set the priority. You can choose other keys in Settings, or switch the shortcut off.

### Eye breaks

![The black screen of an eye break: "Find the farthest thing you can see", and dots that count the 20 seconds](docs/images/eye-break.png)

Click **Eye breaks** on the Focus page to switch them on. Every 20 minutes a small warning counts down 5 seconds, then every screen turns black for 20 seconds. You can write your own message. **Skip**, Esc or a click ends the break early. No break comes while the app you work in fills its screen, such as a film or a presentation.

<details>
<summary>More pictures</summary>

| | |
|---|---|
| ![Home](docs/images/home.png) | ![Today](docs/images/today.png) |
| ![Tasks](docs/images/tasks.png) | ![Focus](docs/images/focus.png) |
| ![Routines](docs/images/routines.png) | ![Goals](docs/images/goals.png) |
| ![Review](docs/images/review.png) | ![Notes](docs/images/notes.png) |
| ![Settings](docs/images/settings.png) | |

</details>

## Install

[![Download for Windows](docs/images/download.svg)](https://github.com/Moha279/Tasksteady/releases/latest/download/Tasksteady-Setup.exe)

1. Click the button and open the downloaded file.
2. Click **Install**. A few seconds later Tasksteady opens. It needs no admin rights.

You need Windows 11 on a normal 64-bit PC.

**Windows may say "Windows protected your PC".** The installer has no paid signature yet, so Windows does not know it. Before clicking **More info** then **Run anyway**, you can verify the download against the published `Tasksteady-Setup.exe.sha256` checksum on the release page (`Get-FileHash Tasksteady-Setup.exe -Algorithm SHA256`). GitHub builds the installer from the code on this page; you can follow [each build](https://github.com/Moha279/Tasksteady/actions/workflows/release.yml). If you would rather build it yourself, use one of the two ways below.

To update, do the same again, even while Tasksteady is open. Your data stays. Tasksteady can tell you when there is a new version, if you allow it under Settings, Updates. To remove it, open Windows Settings, then Apps, and uninstall Tasksteady. Your tasks and notes are kept until you delete the folder `%APPDATA%\Tasksteady`.

<details>
<summary><b>Let your AI agent install it</b> (click to see the prompt)</summary>

Do you use Claude Code, Codex, Copilot or another agent that can run commands on your PC? Copy this text and give it to the agent. It builds Tasksteady from the code.

```text
Install the app Tasksteady on this Windows 11 PC from its source code:
https://github.com/Moha279/Tasksteady

1. Check for git, Rust (cargo), the Visual Studio C++ build tools with a Windows SDK, and
   PowerShell 7 (pwsh). List what is missing and ask me before you install anything. Use
   winget for it: Git.Git, Rustlang.Rustup, Microsoft.VisualStudio.2022.BuildTools with the
   C++ workload, Microsoft.PowerShell.
2. Clone the repository into a folder I choose. If it is already there, run git pull
   instead.
3. In that folder run: cargo build --release
4. If Tasksteady is running, ask me to choose Quit in its tray menu. Do not stop it
   yourself.
5. Run: pwsh tools\install.ps1
6. Start Tasksteady from the Start menu and tell me if it opened.

Never change or delete anything in %APPDATA%\Tasksteady. That is where my data is. If a step
fails, show me the error and stop.
```

</details>

<details>
<summary><b>Build it yourself</b></summary>

You need git, [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and [PowerShell 7](https://aka.ms/powershell).

```powershell
git clone https://github.com/Moha279/Tasksteady
cd Tasksteady
cargo build --release
pwsh tools\install.ps1
```

To update, choose Quit in the tray menu, run `git pull`, then repeat the last two lines. To remove it, turn off "Start with Windows" and choose Quit in the tray menu. Then delete `%LOCALAPPDATA%\Programs\Tasksteady` and the Start menu entry.

</details>

## Your data stays with you

Everything is in one file on your computer: `%APPDATA%\Tasksteady\tasksteady.db`. The app has no server and never uploads your data.

It goes online for one thing only: to ask GitHub for the newest version number. It does this once a day if you said yes, and when you click **Check now**. Nothing about you or your tasks is sent. As with every website, GitHub sees your IP address.

Each day it makes a backup in `%APPDATA%\Tasksteady\backups` and keeps the newest seven. To go back to an earlier day, open **Settings**, then **Data**, and click **Choose a day**. Your current data is kept in its own file.

## Take part

Found a bug or have an idea? [Open an issue](https://github.com/Moha279/Tasksteady/issues). To change something yourself, fork the project and send a pull request. [CONTRIBUTING.md](CONTRIBUTING.md) explains how the code is laid out and how to try it on sample data. Report security issues privately via [SECURITY.md](SECURITY.md).

## Licence

[GPL-3.0](LICENSE). You may use, change and share Tasksteady. If you share a changed version, share its code under the same licence. Slint is used under GPL-3.0 as well.

Note for the static website in `docs/`: `docs/site/vendor/` bundles GSAP 3.15.1 under the [GSAP Standard License](docs/site/vendor/README.txt) (not GPL-3.0), and `docs/site/fonts/` bundles Sofia Sans under SIL OFL 1.1. Neither is part of the desktop binary.
