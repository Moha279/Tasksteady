//! Every 20 minutes a warning, then 20 seconds of black on every screen.

use crate::app::{App, when_created};
use crate::{EyeWarningWindow, win};
use slint::{ComponentHandle, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use tasksteady::eyes::{self, Eyes, Next, Seen};
use tasksteady::focus::Phase;
use tasksteady::settings;

#[derive(Default)]
enum Open {
    #[default]
    Nothing,
    Warning { window: EyeWarningWindow, sentence: String },
    Dark(#[expect(dead_code, reason = "closes when it is dropped")] win::Dark),
}

#[derive(Default)]
pub struct EyeBreak {
    /// Counts to the next break, and during the warning its seconds.
    timer: Timer,
    rules: RefCell<Eyes>,
    open: RefCell<Open>,
    /// Counts the black screens, so that the end of an earlier one is not taken for the end of this one.
    round: Cell<u32>,
    /// A Pomodoro break runs.
    rests: Cell<bool>,
}

impl App {
    fn eyes_on(&self) -> bool {
        self.check(settings::flag(&self.db, "eye_breaks")).flatten() == Some(true)
    }

    pub fn set_eye_breaks(self: &Rc<Self>, on: bool) {
        self.check(settings::set_flag(&self.db, "eye_breaks", on));
        self.close_eye_break();
    }

    /// Starts the 20 minutes anew, or stops them while nobody wants a break.
    pub fn count_eyes(self: &Rc<Self>) {
        self.eyes.rules.borrow_mut().start_anew();
        if self.eyes_on() && self.timer.borrow().phase() != Phase::Break {
            self.look_in(eyes::WAIT);
        } else {
            self.eyes.timer.stop();
        }
    }

    fn look_in(self: &Rc<Self>, wait: Duration) {
        let (weak, due) = (Rc::downgrade(self), Instant::now() + wait);
        self.eyes.timer.start(TimerMode::SingleShot, wait, move || {
            if let Some(app) = weak.upgrade() {
                let (late, p) = (Instant::now().saturating_duration_since(due), win::presence());
                app.eyes_due(Seen { late, locked: p.locked, full: p.full, idle: p.idle });
            }
        });
    }

    fn eyes_due(self: &Rc<Self>, seen: Seen) {
        let next = self.eyes.rules.borrow_mut().look(seen);
        match next {
            Next::Wait(time) => self.look_in(time),
            Next::Break => {
                let own = self.check(settings::get(&self.db, "eye_sentence")).flatten();
                self.show_eye_break(&own.unwrap_or_default());
            }
        }
    }

    /// The warning, and after it the black screen. An empty sentence means one of ours.
    pub fn show_eye_break(self: &Rc<Self>, sentence: &str) {
        if self.eye_break_open() {
            return;
        }
        let Some(window) = self.check(self.open_warning()) else { return self.count_eyes() };
        let sentence = self.eyes.rules.borrow_mut().sentence(sentence);
        self.eyes.open.replace(Open::Warning { window, sentence });
        let (weak, last) = (Rc::downgrade(self), Cell::new(Instant::now()));
        self.eyes.timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
            if let Some(app) = weak.upgrade() {
                let slept = last.replace(Instant::now()).elapsed() > Duration::from_secs(eyes::WARNING.into());
                app.warning_counts(slept || win::presence().locked);
            }
        });
    }

    fn open_warning(self: &Rc<Self>) -> Result<EyeWarningWindow, slint::PlatformError> {
        let window = EyeWarningWindow::new()?;
        crate::tips::connect(&window);
        window.set_left(eyes::WARNING as i32);
        let weak = Rc::downgrade(self);
        window.on_skip(move || {
            if let Some(app) = weak.upgrade() {
                app.close_eye_break();
            }
        });
        window.show()?;
        when_created(window.as_weak(), |_, h| win::make_warning(h));
        Ok(window)
    }

    /// `gone`: the computer slept or is locked.
    fn warning_counts(self: &Rc<Self>, gone: bool) {
        if gone {
            return self.close_eye_break();
        }
        let left = match &*self.eyes.open.borrow() {
            Open::Warning { window, .. } => {
                window.set_left(window.get_left() - 1);
                window.get_left()
            }
            _ => return,
        };
        if left <= 0 {
            self.go_dark();
        }
    }

    fn go_dark(self: &Rc<Self>) {
        self.eyes.timer.stop();
        let Open::Warning { window, sentence } = self.eyes.open.take() else { return };
        put_out(window);
        let round = self.eyes.round.get() + 1;
        self.eyes.round.set(round);
        let text = win::DarkText { sentence, sound: self.sound_on() };
        let dark = win::Dark::start(text, win::foreground(), move |over| App::from_thread(move |app| app.dark_ended(round, over)));
        self.eyes.open.replace(Open::Dark(dark));
    }

    /// `over`: the full time has passed, so the user hears it.
    fn dark_ended(self: &Rc<Self>, round: u32, over: bool) {
        if self.is_dark() && self.eyes.round.get() == round {
            self.close_eye_break();
            if over {
                self.play_sound();
            }
        }
    }

    /// The warning or the black.
    pub fn eye_break_open(&self) -> bool {
        !matches!(*self.eyes.open.borrow(), Open::Nothing)
    }

    pub fn is_dark(&self) -> bool {
        matches!(*self.eyes.open.borrow(), Open::Dark(_))
    }

    #[cfg(test)]
    pub fn eye_sentence_shown(&self) -> Option<String> {
        match &*self.eyes.open.borrow() {
            Open::Warning { sentence, .. } => Some(sentence.clone()),
            _ => None,
        }
    }

    /// Closes the warning or the black without a sound, and counts anew.
    pub fn close_eye_break(self: &Rc<Self>) {
        if let Open::Warning { window, .. } = self.eyes.open.take() {
            put_out(window);
        }
        self.count_eyes();
    }

    /// An eye break and a Pomodoro break never meet.
    pub fn eyes_follow(self: &Rc<Self>, phase: Phase) {
        let rests = phase == Phase::Break;
        if self.eyes.rests.replace(rests) == rests {
            return;
        }
        if rests {
            self.close_eye_break();
        } else if !self.eye_break_open() {
            self.count_eyes();
        }
    }
}

/// A window cannot be dropped inside its own event.
fn put_out(window: EyeWarningWindow) {
    let _ = window.hide();
    Timer::single_shot(Duration::ZERO, move || drop(window));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::now_ms;
    use crate::ui_tests::headless_app;
    use tasksteady::focus::{Length, Target};

    fn here() -> Seen {
        Seen { late: Duration::ZERO, locked: false, full: false, idle: Duration::ZERO }
    }

    fn state(app: &App) -> &'static str {
        match &*app.eyes.open.borrow() {
            Open::Nothing => "nothing",
            Open::Warning { .. } => "warning",
            Open::Dark(_) => "dark",
        }
    }

    /// How long the count still runs, if it does.
    fn waits(app: &App) -> Option<Duration> {
        app.eyes.timer.running().then(|| app.eyes.timer.interval())
    }

    fn warning(app: &App) -> EyeWarningWindow {
        let Open::Warning { window, .. } = &*app.eyes.open.borrow() else { panic!("no warning") };
        window.clone_strong()
    }

    fn skip(app: &App) {
        warning(app).invoke_skip();
    }

    #[test]
    fn it_counts_only_while_switched_on() {
        let app = headless_app("eyes-switch");
        assert_eq!(waits(&app), None, "off until the user switches it on");
        app.set_eye_breaks(true);
        assert_eq!(waits(&app), Some(eyes::WAIT));
        app.set_eye_breaks(false);
        assert_eq!(waits(&app), None);
    }

    #[test]
    fn a_warning_comes_first_and_skip_starts_the_count_again() {
        let app = headless_app("eyes-skip");
        app.set_eye_breaks(true);
        app.eyes_due(here());
        assert_eq!((state(&app), warning(&app).get_left()), ("warning", 5));
        app.warning_counts(false);
        assert_eq!((state(&app), warning(&app).get_left()), ("warning", 4));
        skip(&app);
        assert_eq!((state(&app), waits(&app)), ("nothing", Some(eyes::WAIT)));
    }

    #[test]
    fn without_a_break_it_looks_again_later() {
        let app = headless_app("eyes-again");
        app.set_eye_breaks(true);
        app.eyes_due(Seen { full: true, ..here() });
        assert_eq!((state(&app), waits(&app)), ("nothing", Some(eyes::AGAIN)));
    }

    #[test]
    fn switching_off_closes_what_is_open() {
        let app = headless_app("eyes-off");
        app.set_eye_breaks(true);
        app.eyes_due(here());
        app.set_eye_breaks(false);
        assert_eq!((state(&app), waits(&app)), ("nothing", None));
    }

    #[test]
    fn a_pomodoro_break_stops_the_count_and_its_end_starts_it() {
        let app = headless_app("eyes-rest");
        app.set_eye_breaks(true);
        app.eyes_due(here());
        app.take_break();
        assert_eq!((state(&app), waits(&app)), ("nothing", None), "two breaks never meet");
        app.stop_focus();
        assert_eq!(waits(&app), Some(eyes::WAIT));
    }

    #[test]
    fn preview_works_once_and_during_a_pomodoro_break() {
        let app = headless_app("eyes-show");
        app.set_eye_breaks(true);
        app.take_break();
        app.show_eye_break("Mine");
        app.show_eye_break("Another");
        assert_eq!(app.eye_sentence_shown().as_deref(), Some("Mine"));
        skip(&app);
        assert_eq!(waits(&app), None, "the Pomodoro break still runs");
    }

    #[test]
    fn a_pomodoro_break_that_ends_leaves_the_warning_alone() {
        let app = headless_app("eyes-rest-ends");
        app.set_eye_breaks(true);
        app.take_break();
        app.show_eye_break("Mine");
        app.stop_focus();
        assert_eq!((state(&app), waits(&app)), ("warning", Some(Duration::from_secs(1))));
    }

    /// A focus minute whose end comes with the next tick, with the ticks a running app has.
    fn nearly_over(app: &App) {
        let now = now_ms();
        let mut timer = app.timer.borrow_mut();
        timer.set_length(Length::Down(1));
        timer.start(Target::plain(), now - 61_000);
        for ago in (1..=12).rev() {
            timer.tick(now - ago * 5_000);
        }
    }

    #[test]
    fn the_end_of_the_focus_time_leaves_the_count_alone() {
        let app = headless_app("eyes-time-up-count");
        app.set_eye_breaks(true);
        nearly_over(&app);
        let left = Duration::from_secs(300);
        app.look_in(left);
        app.tick();
        assert!(app.timer.borrow().phase() == Phase::Finished);
        assert_eq!((state(&app), waits(&app)), ("nothing", Some(left)), "short sessions would never get a break");
    }

    #[test]
    fn the_end_of_the_focus_time_closes_the_eye_break() {
        let app = headless_app("eyes-time-up");
        app.set_eye_breaks(true);
        nearly_over(&app);
        app.show_eye_break("Mine");
        app.tick();
        assert!(app.timer.borrow().phase() == Phase::Finished);
        assert_eq!((state(&app), waits(&app)), ("nothing", Some(eyes::WAIT)));
    }

    #[test]
    fn the_end_of_an_earlier_black_changes_nothing() {
        let app = headless_app("eyes-old-end");
        app.set_eye_breaks(true);
        app.show_eye_break("Mine");
        app.dark_ended(0, true);
        assert_eq!(state(&app), "warning");
        // The second black, when the first one reports its end late.
        app.eyes.open.replace(Open::Dark(win::Dark::none()));
        app.eyes.round.set(2);
        app.dark_ended(1, false);
        assert_eq!(state(&app), "dark");
        app.dark_ended(2, false);
        assert_eq!((state(&app), waits(&app)), ("nothing", Some(eyes::WAIT)));
    }

    #[test]
    fn a_new_count_forgets_that_nobody_was_there() {
        let app = headless_app("eyes-away");
        app.set_eye_breaks(true);
        app.eyes_due(Seen { locked: true, ..here() });
        app.take_break();
        app.stop_focus();
        app.eyes_due(here());
        assert_eq!(state(&app), "warning");
    }

    #[test]
    fn sleep_or_a_lock_during_the_warning_ends_it() {
        let app = headless_app("eyes-sleep");
        app.set_eye_breaks(true);
        app.eyes_due(here());
        app.warning_counts(true);
        assert_eq!((state(&app), waits(&app)), ("nothing", Some(eyes::WAIT)));
    }
}
