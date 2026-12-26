use crate::floating::Floater;
use crate::main_window::{Main, Place};
use crate::note_page::FloatingNote;
use crate::pinned::Pinned;
use crate::quickadd::QuickAdd;
use crate::{EdgeWindow, TimerState, TimerWindow, Tray, win};
use chrono::{Local, NaiveDateTime, TimeZone};
use tasksteady::day::{Day, logical_day};
use tasksteady::db::{self, Db};
use tasksteady::focus::{self, Length, Phase, Rest, Session, Source, Target, Tick};
use tasksteady::notes::Note;
use tasksteady::score::{self, DayScore};
use tasksteady::settings::{self, Mode};
use tasksteady::tasks;
use slint::{ComponentHandle, Image, PhysicalPosition, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, Weak};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;
use windows::Win32::Foundation::HWND;

pub struct App {
    pub db: Db,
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
    /// The note that Undo brings back.
    pub deleted: RefCell<Option<Note>>,
    edge: RefCell<Option<EdgeWindow>>,
    tray: Tray,
    second: Timer,
    pub main: RefCell<Option<Main>>,
    pub place: Place,
    pub message: Timer,
    /// The day everything on screen belongs to.
    pub day: Cell<Day>,
    pub score: Cell<DayScore>,
    next_day: Timer,
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The time on the user's clock.
pub fn local(unix_seconds: i64) -> NaiveDateTime {
    Local.timestamp_opt(unix_seconds, 0).single().unwrap_or_else(Local::now).naive_local()
}

pub fn today() -> Day {
    logical_day(Local::now().naive_local())
}

thread_local! {
    static RUNNING: RefCell<std::rc::Weak<App>> = const { RefCell::new(std::rc::Weak::new()) };
}

impl App {
    pub fn start(db: Db) -> Result<Rc<Self>, Box<dyn std::error::Error>> {
        let mut timer = focus::Timer::new(
            settings::get(&db, "timer_length")?.and_then(|v| Length::read(&v)).unwrap_or(Length::Down(55)),
        );
        timer.set_rest(settings::get(&db, "timer_rest")?.and_then(|v| Rest::read(&v)).unwrap_or_default());
        let day = today();
        score::start_day(&db, day)?;
        let window = TimerWindow::new()?;
        crate::tips::connect(&window);
        let tray = Tray::new()?;
        let floating = settings::load_floating(&db, "timer")?;
        let app = Rc::new_cyclic(|app| App {
            float: Floater::new(app.clone(), &window, "timer", floating),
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
            deleted: RefCell::default(),
            window,
            edge: RefCell::default(),
            tray,
            second: Timer::default(),
            db,
        });
        RUNNING.set(Rc::downgrade(&app));
        app.connect_timer();
        app.connect_tray();
        app.refresh();
        app.wait_for_next_day();
        // Native windows can be reached only once the event loop runs.
        app.later(|app| {
            app.apply_mode();
            app.show_pinned();
            app.show_note();
        });
        Ok(app)
    }

    /// Runs `act` on the interface thread. Callable from any thread.
    pub fn from_thread(act: fn(&Rc<Self>)) {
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
            if let Err(e) = db::daily_copy(&self.db, &db::default_path(), now) {
                eprintln!("daily copy failed: {e}");
            }
            self.refresh();
            self.wait_for_next_day();
        }
    }

    fn wait_for_next_day(self: &Rc<Self>) {
        let start = (self.day.get() + chrono::Days::new(1)).and_hms_opt(4, 0, 1).expect("a valid time");
        let wait = (start - Local::now().naive_local()).to_std().unwrap_or_default().max(Duration::from_secs(60));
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
        if self.float.state().mode == Mode::Edge {
            self.set_mode(Mode::Pill);
        }
        self.refresh();
    }

    pub fn play_pause(self: &Rc<Self>) {
        let phase = self.timer.borrow().phase();
        match phase {
            Phase::Running => self.timer.borrow_mut().pause(now_ms()),
            Phase::Paused => self.timer.borrow_mut().resume(now_ms()),
            Phase::Idle => {
                let chosen = self.chosen();
                return self.focus_on(chosen);
            }
            Phase::Finished | Phase::Offer | Phase::Break => {}
        }
        self.refresh_timer();
    }

    pub fn stop_focus(self: &Rc<Self>) {
        let session = self.timer.borrow_mut().finish(now_ms());
        self.save_session(session);
        self.refresh();
    }

    /// Saves the running session before the app closes.
    pub fn shut_down(&self) {
        let session = self.timer.borrow_mut().stop(now_ms());
        self.save_session(session);
        self.float.save();
    }

    fn save_session(&self, session: Option<Session>) -> Option<i64> {
        let s = session?;
        let day = logical_day(local(s.started));
        let row = self.check(focus::save(&self.db, &s, day));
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

    fn tick(self: &Rc<Self>) {
        let now = now_ms();
        let tick = self.timer.borrow_mut().tick(now);
        match tick {
            Tick::Nothing => return self.refresh_timer(),
            Tick::BreakOver => win::play_done_sound(),
            Tick::Checkpoint | Tick::TimeUp => {
                let session = self.timer.borrow().session(now);
                if let Some(row) = self.save_session(session) {
                    self.timer.borrow_mut().saved_as(row);
                }
                if tick == Tick::TimeUp {
                    self.timer.borrow_mut().rest_by_itself(now);
                    win::play_done_sound();
                    if self.float.state().mode == Mode::Edge {
                        self.set_mode(Mode::Pill);
                    }
                    if !self.float.state().shown {
                        self.show_timer(true);
                    }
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

        if let Some(edge) = &*self.edge.borrow() {
            edge.set_progress(timer.progress(now));
        }
        let w = &self.window;
        let seconds = timer.shown_seconds(now);
        w.set_clock(format!("{:02}:{:02}", seconds / 60, seconds % 60).into());
        w.set_progress(timer.progress(now));
        w.set_what(match (phase, timer.target()) {
            (Phase::Break, _) => "Break".into(),
            (Phase::Finished, Some(t)) => format!("Time is up: {}", t.title).into(),
            (_, Some(t)) => (&t.title).into(),
            (Phase::Offer, _) => "Time for a break".into(),
            _ => match self.chosen() {
                t if t.same_as(&Target::plain()) => "Press play to focus".into(),
                t => t.title.into(),
            },
        });
        w.set_rests(timer.rest().minutes > 0);
        w.set_state(self.shown_state());
        self.float.set_solid(phase == Phase::Finished);
        drop(timer);
        if let Some(main) = &*self.main.borrow() {
            self.show_clock(main);
        }
    }

    pub fn shown_state(&self) -> TimerState {
        match self.timer.borrow().phase() {
            Phase::Idle => TimerState::Idle,
            Phase::Running => TimerState::Running,
            Phase::Paused => TimerState::Paused,
            Phase::Finished => TimerState::Finished,
            Phase::Offer => TimerState::Offer,
            Phase::Break => TimerState::Break,
        }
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
        macro_rules! on {
            ($event:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {
                let weak = Rc::downgrade(self);
                w.$event(move |$($arg),*| if let Some($app) = weak.upgrade() { $body });
            };
        }
        on!(on_cycle_length, |app| app.cycle_length());
        on!(on_play_pause, |app| app.play_pause());
        on!(on_stop, |app| app.stop_focus());
        on!(on_finish_task, |app| {
            if let Some(t) = app.timer_task() {
                app.finish_task(t.id, t.done_day.is_none());
            }
        });
        on!(on_take_break, |app| app.take_break());
        on!(on_set_pill, |app, on| app.set_mode(if on { Mode::Pill } else { Mode::Card }));
        on!(on_to_edge, |app| app.set_mode(Mode::Edge));
        on!(on_fade, |app, value, last| app.window.set_transparency(app.float.fade(value, last)));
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

    /// Shows the card, the pill or the edge line, whichever is chosen.
    fn apply_mode(self: &Rc<Self>) {
        let f = self.float.state();
        self.tray.set_timer_shown(f.shown);
        let result = (|| {
            if !(f.shown && f.mode == Mode::Edge)
                && let Some(edge) = self.edge.take()
            {
                edge.hide()?;
            }
            if !f.shown || f.mode == Mode::Edge {
                self.float.hide()?;
                return if f.shown { self.show_edge() } else { Ok(()) };
            }
            let w = &self.window;
            w.set_pill(f.mode == Mode::Pill);
            w.set_transparency(f.transparency as i32);
            self.float.show()
        })();
        self.check(result);
        self.refresh_timer();
    }

    fn show_edge(self: &Rc<Self>) -> Result<(), slint::PlatformError> {
        let Some(screen) = win::main_screen() else { return Ok(()) };
        if self.edge.borrow().is_none() {
            let edge = EdgeWindow::new()?;
            crate::tips::connect(&edge);
            let weak = Rc::downgrade(self);
            edge.on_open(move || {
                if let Some(app) = weak.upgrade() {
                    // Closes the line, so not before its click is over.
                    app.later(|app| app.set_mode(Mode::Pill));
                }
            });
            edge.window().set_position(PhysicalPosition::new(screen.x, screen.y));
            edge.show()?;
            when_created(edge.as_weak(), move |edge, h| {
                win::make_line(h);
                let left = (screen.w - edge.window().size().width as i32) / 2;
                edge.window().set_position(PhysicalPosition::new(screen.x + left, screen.y));
                win::set_opacity(h, 0);
            });
            *self.edge.borrow_mut() = Some(edge);
        }
        Ok(())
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
        let ours = win::register_hotkey(|| App::from_thread(|app| app.quick_add()));
        self.tray.set_shortcut(ours);
        self.tray.on_quick_add(on(|app| app.quick_add()));
        self.tray.set_autostart(win::autostart_enabled());
        self.tray.on_toggle_autostart(on(|app| {
            app.check(win::autostart(!win::autostart_enabled()));
            app.tray.set_autostart(win::autostart_enabled());
        }));
        self.tray.on_open(on(|app| app.open_main()));
        self.tray.on_pressed(on(|app| {
            let f = app.float.state();
            if f.shown && f.mode == Mode::Edge {
                app.set_mode(Mode::Pill);
            } else {
                app.open_main();
            }
        }));
        self.tray.on_toggle_timer(on(|app| {
            let shown = app.float.state().shown;
            app.show_timer(!shown);
        }));
        self.tray.on_quit(|| {
            let _ = slint::quit_event_loop();
        });
    }
}

/// `show` only asks for a native window. This runs `act` as soon as it exists.
pub fn when_created<T: ComponentHandle + 'static>(window: Weak<T>, act: impl FnOnce(T, HWND) + 'static) {
    Timer::single_shot(Duration::ZERO, move || {
        let Some(w) = window.upgrade().filter(|w| w.window().is_visible()) else { return };
        match win::hwnd(w.window()) {
            Some(h) => act(w, h),
            None => when_created(window, act),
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
