use crate::eye_break::EyeBreak;
use crate::floating::Floater;
use crate::main_window::{Main, Place};
use crate::note_page::FloatingNote;
use crate::pinned::Pinned;
use crate::quickadd::QuickAdd;
use crate::view::{Check, Quick};
use crate::{LineKind, TimerState, TimerWindow, Tray, view, win};
use chrono::{Local, NaiveDateTime, TimeZone};
use tasksteady::day::{Day, logical_day};
use tasksteady::db::{self, Db};
use tasksteady::focus::{self, Length, Phase, Rest, Session, Source, Target, Tick};
use tasksteady::notes::{self, Note};
use tasksteady::score::{self, DayScore};
use tasksteady::settings::{self, Mode};
use tasksteady::shortcut::Keys;
use tasksteady::{reading, tasks};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, Weak};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;

/// What the button in a message brings back.
pub enum Gone {
    /// A note, and whether it floated.
    Note(Note, bool),
    Session(Session, Day),
    /// A task that was ticked off.
    Done(i64),
    /// A task in the trash, and whether it was starred.
    Trash(i64, bool),
    /// A task and the box it was in.
    Box(i64, u8),
    /// A task and its due date.
    Due(i64, Option<Day>),
    /// Logged pages and how many.
    Pages(reading::Before, u32),
}

pub struct App {
    pub db: Db,
    pub db_path: PathBuf,
    pub timer: RefCell<focus::Timer>,
    pub window: TimerWindow,
    /// What the next session is for, chosen on the Focus page.
    pub chosen: RefCell<Target>,
    /// What the names in `Data.focus-on` stand for.
    pub choices: RefCell<Vec<Target>>,
    float: Rc<Floater<TimerWindow>>,
    pub pinned: RefCell<Option<Pinned>>,
    pub quick: RefCell<Option<QuickAdd>>,
    pub note: RefCell<Option<FloatingNote>>,
    /// The message with a button that is still open, and what the button brings back.
    pub gone: RefCell<Option<(String, Gone)>>,
    pub tray: Tray,
    pub hotkey: win::Hotkey,
    pub keys: Cell<Keys>,
    pub keys_state: Cell<Quick>,
    pub update: Cell<Check>,
    pub eyes: EyeBreak,
    second: Timer,
    pub main: RefCell<Option<Main>>,
    pub place: Place,
    pub message: Timer,
    /// The day everything on screen belongs to.
    pub day: Cell<Day>,
    pub score: Cell<DayScore>,
    next_day: Timer,
}

/// Unix milliseconds that only go forward: a change of the clock must not pause or end a running session.
pub fn now_ms() -> i64 {
    static START: LazyLock<(i64, Instant)> = LazyLock::new(|| (chrono::Utc::now().timestamp_millis(), Instant::now()));
    START.0 + START.1.elapsed().as_millis() as i64
}

/// A session of the timer, with the times the user's clock showed.
fn on_the_wall(s: Session) -> Session {
    focus::on_the_wall(s, chrono::Utc::now().timestamp_millis() - now_ms())
}

/// The time on the user's clock.
pub fn local(unix_seconds: i64) -> NaiveDateTime {
    Local.timestamp_opt(unix_seconds, 0).single().unwrap_or_else(Local::now).naive_local()
}

pub fn today() -> Day {
    logical_day(Local::now().naive_local())
}

/// Connects a Slint callback to an `App` method through a weak reference.
macro_rules! on {
    ($self:expr, $target:expr, $event:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {
        let weak = std::rc::Rc::downgrade($self);
        $target.$event(move |$($arg),*| weak.upgrade().map(|$app| $body).unwrap_or_default());
    };
}
pub(crate) use on;

thread_local! {
    static RUNNING: RefCell<std::rc::Weak<App>> = const { RefCell::new(std::rc::Weak::new()) };
}

impl App {
    pub fn start(db: Db, db_path: PathBuf) -> Result<Rc<Self>, Box<dyn std::error::Error>> {
        let mut timer = focus::Timer::new(
            settings::get(&db, "timer_length")?.and_then(|v| Length::read(&v)).unwrap_or(Length::Down(55)),
        );
        timer.set_rest(settings::get(&db, "timer_rest")?.and_then(|v| Rest::read(&v)).unwrap_or_default());
        let keys = settings::get(&db, "quick_add_keys")?.and_then(|v| Keys::parse(&v)).unwrap_or(Keys::DEFAULT);
        let day = today();
        score::start_day(&db, day)?;
        let window = TimerWindow::new()?;
        crate::tips::connect(&window);
        let tray = Tray::new()?;
        let floating = settings::load_floating(&db, "timer")?;
        let app = Rc::new_cyclic(|app| App {
            float: Floater::new(app.clone(), &window, "timer", floating, LineKind::Timer, App::open_timer),
            pinned: RefCell::default(),
            quick: RefCell::default(),
            main: RefCell::default(),
            place: Place::new(day),
            message: Timer::default(),
            day: Cell::new(day),
            score: Cell::new(DayScore { day, kept: 0, planned: 0 }),
            next_day: Timer::default(),
            timer: RefCell::new(timer),
            chosen: RefCell::new(Target::plain()),
            choices: RefCell::default(),
            note: RefCell::default(),
            gone: RefCell::default(),
            window,
            tray,
            hotkey: win::Hotkey::start(|| App::from_thread(|app| app.hotkey_pressed())),
            keys: Cell::new(keys),
            keys_state: Cell::new(Quick::Off),
            update: Cell::new(Check::Nothing),
            eyes: EyeBreak::default(),
            second: Timer::default(),
            db,
            db_path,
        });
        RUNNING.set(Rc::downgrade(&app));
        app.connect_timer();
        app.connect_tray();
        app.tell_copy_failed(app.db.copy_error.as_deref());
        app.refresh();
        app.wait_for_next_day();
        app.count_eyes();
        // Native windows can be reached only once the event loop runs.
        app.later(|app| {
            app.apply_mode();
            app.show_pinned();
            app.show_note();
        });
        Ok(app)
    }

    /// Runs `act` on the interface thread. Callable from any thread.
    pub fn from_thread(act: impl FnOnce(&Rc<Self>) + Send + 'static) {
        // Fails only while the program starts or ends; then there is nothing to act on.
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = RUNNING.with_borrow(|app| app.upgrade()) {
                act(&app);
            }
        });
    }

    /// Runs `act` from the event loop, after the current event is finished.
    pub fn later(self: &Rc<Self>, act: fn(&Rc<Self>)) {
        let weak = Rc::downgrade(self);
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(app) = weak.upgrade() {
                act(&app);
            }
        });
    }

    /// Passes a value on, or tells the user that saving or reading failed.
    pub fn check<T, E: std::fmt::Display>(&self, result: Result<T, E>) -> Option<T> {
        result.map_err(|e| win::alert(format!("Tasksteady could not save or read your data.\n\n{e}"))).ok()
    }

    /// Called after every change: stores today's result, then updates what is on screen.
    pub fn refresh(self: &Rc<Self>) {
        if let Some(score) = self.check(score::refresh_today(&self.db, self.day.get())) {
            self.score.set(score);
        }
        self.show_timer_task();
        self.refresh_timer();
        self.refresh_pinned();
        self.refresh_main();
    }

    // ---- the day

    /// Moves on when a new day has begun. Called at 04:00 and whenever a window gets attention,
    /// because the computer may have slept through 04:00.
    pub fn check_day(self: &Rc<Self>) {
        let now = today();
        let before = self.day.replace(now);
        if before != now {
            self.place.new_day(before, now);
            self.chosen.replace(Target::plain());
            self.check(score::start_day(&self.db, now));
            let failed = db::daily_copy(&self.db, &self.db_path, now).err().map(|e| e.to_string());
            self.tell_copy_failed(failed.as_deref());
            self.refresh();
            self.wait_for_next_day();
        }
    }

    fn tell_copy_failed(&self, why: Option<&str>) {
        if let Some(why) = why {
            win::alert(format!("Tasksteady could not make today's backup.\n\n{why}"));
        }
    }

    fn wait_for_next_day(self: &Rc<Self>) {
        let start = (self.day.get() + chrono::Days::new(1)).and_hms_opt(4, 0, 1).expect("a valid time");
        let left = (start - Local::now().naive_local()).to_std().unwrap_or_default();
        // The timer stands still while the computer sleeps, and the clock can change. So it looks every hour.
        let wait = left.clamp(Duration::from_secs(1), Duration::from_secs(3600));
        let weak = Rc::downgrade(self);
        self.next_day.start(TimerMode::SingleShot, wait, move || {
            if let Some(app) = weak.upgrade() {
                app.check_day();
                app.wait_for_next_day();
            }
        });
    }

    // ---- focus timer

    pub fn start_focus(self: &Rc<Self>, t: Target) {
        let interrupted = self.timer.borrow_mut().start(t, now_ms());
        self.save_session(interrupted);
        self.open_timer();
        self.refresh();
    }

    pub fn play_pause(self: &Rc<Self>) {
        let phase = self.timer.borrow().phase();
        match phase {
            Phase::Running => self.timer.borrow_mut().pause(now_ms()),
            Phase::Paused => self.timer.borrow_mut().resume(now_ms()),
            // The Focus page starts the next session right away when no break is wanted.
            Phase::Idle | Phase::Finished | Phase::Offer => {
                let chosen = self.chosen();
                return self.focus_on(chosen);
            }
            Phase::Break => {}
        }
        self.refresh_timer();
    }

    pub fn stop_focus(self: &Rc<Self>) {
        let (in_time, counts_up) = {
            let timer = self.timer.borrow();
            (matches!(timer.phase(), Phase::Running | Phase::Paused), timer.length() == Length::Up)
        };
        let session = self.timer.borrow_mut().finish(now_ms());
        let text = session.as_ref().map(view::saved_text);
        let saved = self.save_session(session).is_some();
        match text {
            Some(text) if in_time && saved => {
                self.say(&text);
                if counts_up {
                    self.play_sound();
                }
            }
            None if in_time => self.say("Under a minute, not saved"),
            _ => {}
        }
        self.refresh();
    }

    /// Stops without keeping the session. Every minute it was stored, so it has to go again.
    pub fn reset_focus(self: &Rc<Self>) {
        let session = self.timer.borrow_mut().stop(now_ms()).map(on_the_wall);
        if let Some(mut s) = session {
            let day = logical_day(local(s.started));
            if let Some(row) = s.row.take() {
                match self.remove_session(row) {
                    Some(Some((stored, _))) => s.note = stored.note,
                    Some(None) => {}
                    None => return self.refresh(),
                }
            }
            let text = format!("{} not saved", view::time_text(s.seconds / 60));
            self.offer(&text, Gone::Session(s, day), "Save");
        }
        self.refresh();
    }

    pub fn delete_session(self: &Rc<Self>, row: i64) {
        if let Some(Some((session, day))) = self.remove_session(row) {
            self.offer("Session deleted", Gone::Session(session, day), "Undo");
            // A session whose time was up stays in the timer, which would store it once more.
            if self.timer.borrow().row() == Some(row) {
                self.timer.borrow_mut().stop(now_ms());
            }
        }
        self.refresh();
    }

    /// Takes a stored session away again, also from the day it counted for.
    fn remove_session(&self, row: i64) -> Option<Option<(Session, Day)>> {
        let removed = self.check(focus::delete(&self.db, row))?;
        if let Some((_, day)) = removed.as_ref().filter(|(_, day)| *day < self.day.get()) {
            self.check(score::late_minutes(&self.db, *day));
        }
        Some(removed)
    }

    pub fn undo(self: &Rc<Self>) {
        self.close_message();
        match self.gone.take().map(|(_, gone)| gone) {
            Some(Gone::Note(note, floated)) => {
                let id = self.check(notes::put_back(&self.db, &note));
                // Another note that floats by now stays.
                if let Some(id) = id.filter(|_| floated && self.check(notes::floating(&self.db)) == Some(None)) {
                    self.check(notes::set_floating(&self.db, id));
                }
                self.say("Note restored");
                self.show_note();
                self.refresh_main();
            }
            Some(Gone::Session(session, day)) => {
                if self.store(&session, day).is_some() {
                    self.say(&view::saved_text(&session));
                }
                self.refresh();
            }
            Some(Gone::Done(id)) => self.change(tasks::set_done(&self.db, id, None)),
            Some(Gone::Trash(id, star)) => {
                self.change(tasks::restore(&self.db, id).and_then(|()| tasks::set_star(&self.db, id, star)));
            }
            Some(Gone::Box(id, quadrant)) => self.change(tasks::set_quadrant(&self.db, id, quadrant)),
            Some(Gone::Due(id, due)) => self.change(tasks::set_due(&self.db, id, due)),
            Some(Gone::Pages(before, logged)) => {
                if self.check(reading::take_back(&self.db, &before, logged, self.day.get())) == Some(false) {
                    self.say("The book has changed since");
                }
                self.refresh();
            }
            None => {}
        }
    }

    /// Saves the running session before the app closes.
    pub fn shut_down(&self) {
        let session = self.timer.borrow_mut().stop(now_ms());
        if self.save_session(session).is_some() {
            self.check(score::refresh_today(&self.db, self.day.get()));
        }
        // A window that was just moved has not stored its place yet.
        self.float.save();
        if let Some(pinned) = &*self.pinned.borrow() {
            pinned.float.save();
        }
        if let Some(note) = &*self.note.borrow() {
            note.float.save();
        }
    }

    /// A screen was added, removed or changed: no floating window may be left where nobody sees it.
    pub fn screens_changed(self: &Rc<Self>) {
        self.check(self.float.screens_changed());
        if let Some(pinned) = &*self.pinned.borrow() {
            self.check(pinned.float.screens_changed());
        }
        if let Some(note) = &*self.note.borrow() {
            self.check(note.float.screens_changed());
        }
        self.refresh_timer();
    }

    fn save_session(&self, session: Option<Session>) -> Option<i64> {
        let s = on_the_wall(session?);
        self.store(&s, logical_day(local(s.started)))
    }

    fn store(&self, s: &Session, day: Day) -> Option<i64> {
        let row = self.check(focus::save(&self.db, s, day));
        if day < self.day.get() {
            self.check(score::late_minutes(&self.db, day));
        }
        row
    }

    /// The task the timer runs on, unless it was removed.
    fn timer_task(&self) -> Option<tasks::Task> {
        let Source::Task(id) = self.timer.borrow().target()?.source else { return None };
        self.check(tasks::get(&self.db, id))?.filter(|t| t.deleted_day.is_none())
    }

    fn show_timer_task(&self) {
        let task = self.timer_task();
        self.window.set_has_task(task.is_some());
        self.window.set_task_done(task.is_some_and(|t| t.done_day.is_some()));
    }

    pub fn tick(self: &Rc<Self>) {
        let now = now_ms();
        let tick = self.timer.borrow_mut().tick(now);
        match tick {
            Tick::Nothing => return self.refresh_timer(),
            Tick::BreakOver => {
                // Two sounds at once would say nothing.
                self.close_eye_break();
                self.play_sound();
                self.say("Break is over");
            }
            Tick::Checkpoint | Tick::TimeUp => {
                let session = self.timer.borrow().session(now);
                let text = session.as_ref().map(view::saved_text);
                if let Some(row) = self.save_session(session) {
                    self.timer.borrow_mut().saved_as(row);
                    if tick == Tick::TimeUp {
                        self.say(&text.unwrap_or_default());
                    }
                }
                if tick == Tick::TimeUp {
                    self.timer.borrow_mut().rest_by_itself(now);
                    if self.eye_break_open() {
                        self.close_eye_break();
                    }
                    self.play_sound();
                    if !self.float.state().shown {
                        self.show_timer(true);
                    }
                    self.open_timer();
                }
            }
        }
        self.refresh();
    }

    pub fn refresh_timer(self: &Rc<Self>) {
        let now = now_ms();
        let timer = self.timer.borrow();
        let phase = timer.phase();
        if matches!(phase, Phase::Running | Phase::Break) {
            if !self.second.running() {
                let weak = Rc::downgrade(self);
                self.second.start(TimerMode::Repeated, Duration::from_secs(1), move || {
                    if let Some(app) = weak.upgrade() {
                        app.tick();
                    }
                });
            }
        } else {
            self.second.stop();
        }

        self.float.set_progress(timer.progress(now));
        let w = &self.window;
        let seconds = timer.shown_seconds(now);
        w.set_clock(view::clock(seconds).into());
        w.set_progress(timer.progress(now));
        w.set_what(match (phase, timer.target()) {
            (Phase::Break, _) => "Break".into(),
            (Phase::Finished, Some(t)) => format!("Time is up: {}", t.title).into(),
            (_, Some(t)) => (&t.title).into(),
            (Phase::Offer, _) => "Time for a break".into(),
            _ => match self.chosen() {
                t if t.same_as(&Target::plain()) => "Press Start to focus".into(),
                t => t.title.into(),
            },
        });
        w.set_rests(timer.rest().minutes > 0);
        w.set_state(self.shown_state());
        self.float.set_solid(phase == Phase::Finished);
        drop(timer);
        self.eyes_follow(phase);
        if let Some(main) = &*self.main.borrow() {
            self.show_clock(main);
        }
    }

    pub fn shown_state(&self) -> TimerState {
        state_of(self.timer.borrow().phase())
    }

    pub fn take_break(self: &Rc<Self>) {
        self.timer.borrow_mut().start_break(now_ms());
        self.refresh();
    }

    fn cycle_length(self: &Rc<Self>) {
        let mut timer = self.timer.borrow_mut();
        timer.cycle_length();
        let length = timer.length();
        drop(timer);
        self.check(settings::set(&self.db, "timer_length", &length.stored()));
        self.refresh_timer();
    }

    fn connect_timer(self: &Rc<Self>) {
        let w = &self.window;
        on!(self, w, on_cycle_length, |app| app.cycle_length());
        on!(self, w, on_play_pause, |app| app.play_pause());
        on!(self, w, on_stop, |app| app.stop_focus());
        on!(self, w, on_finish_task, |app| {
            if let Some(t) = app.timer_task() {
                app.finish_task(t.id, t.done_day.is_none());
            }
        });
        on!(self, w, on_take_break, |app| app.take_break());
        on!(self, w, on_set_pill, |app, on| app.set_mode(if on { Mode::Pill } else { Mode::Card }));
        on!(self, w, on_to_edge, |app| app.later(|app| {
            app.check(app.float.put_away());
            app.refresh_timer();
        }));
        on!(self, w, on_put_out, |app| app.later(|app| app.show_timer(false)));
        on!(self, w, on_fade, |app, value, last| app.window.set_transparency(app.float.fade(value, last)));
    }

    // ---- the floating window

    fn set_mode(self: &Rc<Self>, mode: Mode) {
        self.float.change(|f| f.mode = mode);
        self.apply_mode();
    }

    pub fn timer_shown(&self) -> bool {
        self.float.state().shown
    }

    pub fn show_timer(self: &Rc<Self>, on: bool) {
        self.float.change(|f| f.shown = on);
        self.apply_mode();
    }

    /// Brings the timer back from its line at the top, in the size it had.
    fn open_timer(self: &Rc<Self>) {
        let f = self.float.state();
        if f.shown && f.mode == Mode::Edge {
            // Widths as in timer.slint.
            let (mode, width) = if self.window.get_pill() { (Mode::Pill, 270) } else { (Mode::Card, 290) };
            self.check(self.float.open_below(mode, width));
            self.apply_mode();
        }
    }

    /// Shows the card, the pill or the line, whichever is chosen.
    fn apply_mode(self: &Rc<Self>) {
        let f = self.float.state();
        self.tray.set_timer_shown(f.shown);
        if f.mode != Mode::Edge {
            self.window.set_pill(f.mode == Mode::Pill);
        }
        self.window.set_transparency(f.transparency as i32);
        self.check(if f.shown { self.float.show() } else { self.float.hide() });
        self.refresh_timer();
    }

    // ---- tray

    fn connect_tray(self: &Rc<Self>) {
        self.tray.set_picture(icon(32));
        let on = |act: fn(&Rc<App>)| {
            let weak = Rc::downgrade(self);
            move || {
                if let Some(app) = weak.upgrade() {
                    act(&app);
                }
            }
        };
        self.start_hotkey();
        self.tray.on_quick_add(on(|app| app.quick_add()));
        self.tray.set_autostart(win::autostart_enabled());
        self.tray.on_toggle_autostart(on(|app| {
            app.set_autostart(!win::autostart_enabled());
        }));
        self.tray.on_open(on(|app| app.open_main()));
        self.tray.on_pressed(on(|app| {
            let f = app.float.state();
            if f.shown && f.mode == Mode::Edge {
                app.open_timer();
            } else {
                app.open_main();
            }
        }));
        self.tray.on_toggle_timer(on(|app| {
            let shown = app.float.state().shown;
            app.show_timer(!shown);
        }));
        self.tray.on_toggle_list(on(|app| app.toggle_list()));
        self.tray.on_toggle_note(on(|app| app.toggle_note()));
        self.tray.on_quit(|| {
            let _ = slint::quit_event_loop();
        });
    }
}

pub fn state_of(phase: Phase) -> TimerState {
    match phase {
        Phase::Idle => TimerState::Idle,
        Phase::Running => TimerState::Running,
        Phase::Paused => TimerState::Paused,
        Phase::Finished => TimerState::Finished,
        Phase::Offer => TimerState::Offer,
        Phase::Break => TimerState::Break,
    }
}

/// `show` only asks for a native window. This runs `act` as soon as it exists.
pub fn when_created<T: ComponentHandle + 'static>(window: Weak<T>, act: impl FnOnce(T, HWND) + 'static) {
    when_created_try(window, act, 0);
}

fn retry_delay(attempt: u8) -> Option<Duration> {
    match attempt {
        0..5 => Some(Duration::ZERO),
        5..50 => Some(Duration::from_millis(16)),
        _ => None,
    }
}

fn when_created_try<T: ComponentHandle + 'static>(window: Weak<T>, act: impl FnOnce(T, HWND) + 'static, attempt: u8) {
    let Some(delay) = retry_delay(attempt) else { return };
    Timer::single_shot(delay, move || {
        let Some(w) = window.upgrade().filter(|w| w.window().is_visible()) else { return };
        match win::hwnd(w.window()) {
            Some(h) => act(w, h),
            None => when_created_try(window, act, attempt + 1),
        }
    });
}

/// The app icon: a petrol square with a white tick. Drawn here, so there is no image file to decode.
pub fn icon(size: u32) -> Image {
    let mut pixels = SharedPixelBuffer::<Rgba8Pixel>::new(size, size);
    let at = |v: f32| v / 32.0 * size as f32;
    let to_segment = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
    };
    for (i, pixel) in pixels.make_mut_slice().iter_mut().enumerate() {
        let p = ((i as u32 % size) as f32 + 0.5, (i as u32 / size) as f32 + 0.5);
        // Distance to a rounded square, then to the two strokes of the tick; 1 px soft edge.
        let (half, r) = (at(15.0), at(7.0));
        let q = ((p.0 - at(16.0)).abs() - half + r, (p.1 - at(16.0)).abs() - half + r);
        let square = q.0.max(0.0).hypot(q.1.max(0.0)) + q.0.max(q.1).min(0.0) - r;
        let (a, b, c) = ((at(9.0), at(16.5)), (at(14.0), at(21.5)), (at(23.0), at(11.0)));
        let stroke = to_segment(p, a, b).min(to_segment(p, b, c)) - at(2.0);
        let white = (0.5 - stroke).clamp(0.0, 1.0);
        let mix = |from: f32| (from + (255.0 - from) * white) as u8;
        let alpha = (0.5 - square).clamp(0.0, 1.0);
        *pixel = Rgba8Pixel { r: mix(14.0), g: mix(90.0), b: mix(94.0), a: (alpha * 255.0) as u8 };
    }
    Image::from_rgba8(pixels)
}

#[cfg(test)]
mod tests {
    use super::retry_delay;
    use std::time::Duration;

    #[test]
    fn when_created_retries_with_backoff_then_stops() {
        for attempt in 0..5 {
            assert_eq!(retry_delay(attempt), Some(Duration::ZERO));
        }
        for attempt in 5..50 {
            assert_eq!(retry_delay(attempt), Some(Duration::from_millis(16)));
        }
        assert_eq!(retry_delay(50), None);
        assert_eq!(retry_delay(255), None);
    }
}
