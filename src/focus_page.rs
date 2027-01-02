//! Focus: the timer with its settings, today's sessions, and the hours per subject.

use crate::app::{App, local, now_ms, on, state_of};
use crate::main_window::{FOCUS, Main, sync};
use crate::{Act, Data, Figure, view};
use chrono::Days;
use tasksteady::day::week_start;
use tasksteady::focus::{self, Length, Phase, Rest, Source, Target};
use tasksteady::{eyes, routines, settings, subjects, tasks};
use slint::{Global, ModelRc, SharedString, VecModel};
use std::rc::Rc;

impl App {
    /// What the next session is for. Something that was finished or deleted by now is dropped.
    pub fn chosen(&self) -> Target {
        let old = self.chosen.borrow().clone();
        let now = match (old.source, old.list_id) {
            (Source::Free, None) => return old,
            (Source::Free, Some(id)) => self
                .check(tasks::lists(&self.db))
                .and_then(|lists| lists.into_iter().find(|l| l.0 == id))
                .and_then(|(_, title)| self.check(view::subject_target(&self.db, id, title))),
            (Source::Task(id), _) => self
                .check(tasks::get(&self.db, id))
                .flatten()
                .filter(|t| t.done_day.is_none() && t.deleted_day.is_none())
                .map(|t| view::task_target(&t)),
            (Source::Routine(id), _) => {
                routines::get(&self.db, id).ok().filter(|r| !r.stopped).map(|r| view::routine_target(&r))
            }
        };
        let now = now.unwrap_or_else(Target::plain);
        self.chosen.replace(now.clone());
        now
    }

    pub fn fill_focus(&self, main: &Main) -> rusqlite::Result<()> {
        let (db, today, place) = (&self.db, self.day.get(), &self.place);
        let data = Data::get(&main.window);
        let sessions = focus::sessions_on(db, today)?;
        let on_clock = self.timer.borrow().target().cloned();
        let now = on_clock.unwrap_or_else(|| self.chosen());
        let mut used: Vec<Target> = sessions.iter().map(|s| s.target.clone()).collect();
        used.push(now.clone());
        let (names, choices) = view::focus_choices(db, today, &used)?;
        sync(&main.focus_on, names);
        data.set_focus_pick(view::place_of(&choices, &now).unwrap_or(0) as i32);
        sync(&main.sessions, view::session_rows(&sessions, &choices, self.running_row(), local));
        self.choices.replace(choices);

        let rows = view::subject_rows(db, today)?;
        let open = rows.iter().find(|r| r.key as i64 == place.subject.get()).unwrap_or(&rows[0]).clone();
        place.subject.set(open.key as i64);
        let list = (open.key > 0).then_some(open.key as i64);
        let time = subjects::time(db, list, today)?;
        data.set_subject(open.key);
        data.set_subject_title(open.title);
        let figure = |words: &str, value: SharedString| Figure { value, unit: "".into(), words: words.into() };
        let figures = vec![
            figure("Today", open.today),
            figure("Total", open.total),
            figure("Focus days", time.days.to_string().into()),
        ];
        data.set_subject_figures(ModelRc::new(VecModel::from(figures)));
        sync(&main.subjects, rows);

        let back = place.weeks_back.get();
        let monday = week_start(today) - Days::new(7 * back as u64);
        let minutes = subjects::week(db, list, monday)?;
        data.set_subject_bars(ModelRc::new(VecModel::from(view::bars(minutes, monday, today))));
        let which = if back == 0 { "This week" } else { "Week total" };
        data.set_subject_total(format!("Hours per day. {which}: {}", view::time_text(minutes.iter().sum())).into());
        let sunday = monday + Days::new(6);
        data.set_subject_week(format!("{} to {}", monday.format("%-d %b"), sunday.format("%-d %b")).into());
        data.set_earlier_week(subjects::first_day(db)?.is_some_and(|first| first < monday));
        data.set_later_week(back > 0);

        let rest = self.timer.borrow().rest();
        data.set_rest(rest.minutes as i32);
        data.set_rest_auto(rest.auto);
        if data.get_rest_text().trim().parse() != Ok(rest.minutes) {
            data.set_rest_text(rest.minutes.to_string().into());
        }
        data.set_eye_breaks(settings::flag(db, "eye_breaks")? == Some(true));
        let sentence = settings::get(db, "eye_sentence")?.unwrap_or_default();
        if eyes::own(&data.get_eye_sentence()) != sentence {
            data.set_eye_sentence(sentence.into());
        }
        self.show_clock(main);
        Ok(())
    }

    pub fn connect_eyes(self: &Rc<Self>, act: &Act) {
        on!(self, act, on_set_eye_breaks, |app, on| {
            app.set_eye_breaks(on);
            app.say(if on { "Eye breaks are on: 20 seconds every 20 minutes." } else { "Eye breaks are off." });
            app.refresh_main();
        });
        on!(self, act, on_set_eye_sentence, |app, text| {
            let own = eyes::own(&text);
            app.check(settings::set(&app.db, "eye_sentence", &own));
            if text.chars().count() > eyes::MOST
                && let Some(main) = &*app.main.borrow()
            {
                Data::get(&main.window).set_eye_sentence(own.into());
            }
        });
        on!(self, act, on_show_eye_break, |app| {
            let text = app.main.borrow().as_ref().map(|main| Data::get(&main.window).get_eye_sentence());
            app.show_eye_break(&text.unwrap_or_default());
        });
    }

    /// The stored session that the clock still counts for.
    fn running_row(&self) -> Option<i64> {
        let timer = self.timer.borrow();
        timer.row().filter(|_| matches!(timer.phase(), Phase::Running | Phase::Paused))
    }

    /// The part of the page that changes every second.
    pub fn show_clock(&self, main: &Main) {
        if self.place.tab.get() != FOCUS {
            return;
        }
        let data = Data::get(&main.window);
        let (now, timer) = (now_ms(), self.timer.borrow());
        let (phase, seconds, part) = timer.page(now);
        data.set_timer(state_of(phase));
        data.set_clock(view::clock(seconds).into());
        data.set_ring(view::ring(part).into());
        data.set_stopwatch(timer.length() == Length::Up);
        if let Length::Down(minutes) = timer.length() {
            data.set_length(minutes as i32);
        }
        if let Length::Down(minutes) = timer.length()
            && data.get_length_text().trim().parse() != Ok(minutes)
        {
            data.set_length_text(minutes.to_string().into());
        }
    }

    // ---- what a click does

    /// `index` as in `Data.focus-on`. The choice also moves the session that is on the clock.
    pub fn choose(self: &Rc<Self>, index: i32) {
        let Some(t) = self.choices.borrow().get(index as usize).cloned() else { return };
        self.chosen.replace(t.clone());
        // A session that is over keeps its subject. The choice is for the next one.
        if matches!(self.timer.borrow().phase(), Phase::Running | Phase::Paused) {
            self.timer.borrow_mut().set_target(t.clone());
        }
        if let Some(row) = self.running_row() {
            self.check(focus::assign(&self.db, row, &t));
        }
        self.refresh();
    }

    pub fn assign(self: &Rc<Self>, session: i64, index: i32) {
        let Some(t) = self.choices.borrow().get(index as usize).cloned() else { return };
        if self.timer.borrow().row() == Some(session) {
            self.timer.borrow_mut().set_target(t.clone());
        }
        self.change(focus::assign(&self.db, session, &t));
    }

    /// 0 starts without a subject.
    pub fn focus_subject(self: &Rc<Self>, key: i64) {
        let name = self.check(tasks::lists(&self.db)).and_then(|lists| lists.into_iter().find(|l| l.0 == key));
        let t = name.and_then(|(id, title)| self.check(view::subject_target(&self.db, id, title))).unwrap_or_else(Target::plain);
        self.chosen.replace(t.clone());
        self.place.subject.set(key);
        self.focus_on(t);
    }

    pub fn set_stopwatch(self: &Rc<Self>, on: bool) {
        let down = self.check(settings::get(&self.db, "timer_minutes")).flatten();
        let down = down.and_then(|m| Length::read(&m)).unwrap_or(Length::Down(55));
        self.set_length(if on { Length::Up } else { down });
    }

    /// The minutes typed on the page. Anything that is no number yet is left alone.
    pub fn type_length(self: &Rc<Self>, text: &str) {
        if let Some(minutes) = typed(text, 1, focus::MAX_MINUTES)
            && self.timer.borrow().length() != Length::Up
        {
            self.set_length(Length::Down(minutes));
        }
    }

    pub fn set_length(self: &Rc<Self>, length: Length) {
        self.timer.borrow_mut().set_length(length);
        if self.timer.borrow().length() != length {
            self.say("Stop the running session first.");
        } else {
            self.check(settings::set(&self.db, "timer_length", &length.stored()));
            if length != Length::Up {
                self.check(settings::set(&self.db, "timer_minutes", &length.stored()));
            }
        }
        self.refresh_timer();
    }

    pub fn type_rest(self: &Rc<Self>, text: &str) {
        if let Some(minutes) = typed(text, 0, focus::MAX_REST) {
            let rest = self.timer.borrow().rest();
            self.set_rest(Rest { minutes, ..rest });
        }
    }

    pub fn set_rest(self: &Rc<Self>, rest: Rest) {
        if self.timer.borrow().rest() == rest {
            return;
        }
        self.timer.borrow_mut().set_rest(rest);
        if self.timer.borrow().rest() == rest {
            self.check(settings::set(&self.db, "timer_rest", &rest.stored()));
        } else {
            self.say("End the break first.");
        }
        self.refresh_timer();
        self.refresh_main();
    }

    pub fn turn_week(self: &Rc<Self>, by: i32) {
        self.place.weeks_back.set((self.place.weeks_back.get() + by).max(0));
        self.refresh_main();
    }
}

/// A number the user is typing. Too large a one becomes the largest.
fn typed(text: &str, least: u32, most: u32) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|n| *n >= least).map(|n| n.min(most))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Gone;
    use crate::main_window::FOCUS;
    use crate::ui_tests::headless_app;
    use slint::ComponentHandle;
    use tasksteady::focus::Session;

    fn page<T>(app: &App, read: impl FnOnce(Data, Act) -> T) -> T {
        let main = app.main.borrow();
        let window = &main.as_ref().unwrap().window;
        read(Data::get(window), Act::get(window))
    }

    fn open(name: &str) -> Rc<App> {
        let app = headless_app(name);
        app.place.tab.set(FOCUS);
        app.open_main();
        app
    }

    /// What a click does, without holding the window meanwhile.
    fn invoke(app: &App, call: impl FnOnce(Act)) {
        let window = app.main.borrow().as_ref().unwrap().window.clone_strong();
        call(Act::get(&window));
    }

    #[test]
    fn the_eye_break_switch_is_stored_and_says_so() {
        let app = open("eyes-page");
        let told = |app: &App| page(app, |data, _| (data.get_message().to_string(), data.get_eye_breaks()));
        let stored = || settings::flag(&app.db, "eye_breaks").unwrap();
        invoke(&app, |act| act.invoke_set_eye_breaks(true));
        assert_eq!(told(&app), ("Eye breaks are on: 20 seconds every 20 minutes.".into(), true));
        assert_eq!(stored(), Some(true));
        invoke(&app, |act| act.invoke_set_eye_breaks(false));
        assert_eq!(told(&app), ("Eye breaks are off.".into(), false));
        assert_eq!(stored(), Some(false));
        let session = Session { row: None, target: Target::plain(), started: 0, ended: 60, seconds: 60, note: String::new() };
        app.offer("Session deleted", Gone::Session(session, app.day.get()), "Undo");
        invoke(&app, |act| act.invoke_set_eye_breaks(true));
        assert!(app.gone.borrow().is_some(), "an open Undo stays");
    }

    #[test]
    fn a_long_sentence_is_cut_while_typing() {
        let app = open("eyes-long");
        invoke(&app, |act| act.invoke_set_eye_sentence("x".repeat(100).into()));
        assert_eq!(page(&app, |data, _| data.get_eye_sentence().len()), 80);
        assert_eq!(settings::get(&app.db, "eye_sentence").unwrap().unwrap().len(), 80);
    }

    #[test]
    fn a_space_while_typing_stays() {
        let app = open("eyes-space");
        page(&app, |data, _| data.set_eye_sentence("Look ".into()));
        invoke(&app, |act| act.invoke_set_eye_sentence("Look ".into()));
        app.refresh_main();
        assert_eq!(page(&app, |data, _| data.get_eye_sentence()), "Look ");
    }

    #[test]
    fn preview_uses_what_is_in_the_field() {
        let app = open("eyes-preview");
        page(&app, |data, _| data.set_eye_sentence("Mine".into()));
        invoke(&app, |act| act.invoke_show_eye_break());
        assert_eq!(app.eye_sentence_shown().as_deref(), Some("Mine"));
    }

    #[test]
    fn typed_numbers() {
        assert_eq!(["", "x", "0", "7", " 40 ", "500", "-3"].map(|t| typed(t, 1, 180)), [None, None, None, Some(7), Some(40), Some(180), None]);
    }
}
