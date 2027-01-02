//! The main window: filling the pages, and everything a click there does.
//! Today, Home, Focus, Review, Notes and Settings have their own files for what goes beyond that.

use crate::app::{App, Gone, on, when_created};
use crate::{Act, Data, Date, Form, FormKind, MainWindow, TodayKind, today, view, win};
use crate::{BookRow, CheckRow, CopyRow, GoalRow, HomeDay, ListRow, NoteRow, PinRow, QuarterRow, SessionRow, SubjectRow, TaskRow, TodayGoal, TodayLine, TodayRow, WeekLine};
use chrono::{Datelike, Days};
use tasksteady::day::{Day, Quarter, week_start};
use tasksteady::db::Db;
use tasksteady::focus::{self, Phase, Rest, Source, Target};
use tasksteady::reading::{Logged, NewBook};
use tasksteady::routines::{Kind, Part, Routine};
use tasksteady::tasks::{Task, TaskInput, clean_title};
use tasksteady::{goals, reading, routines, score, settings, tasks};
use slint::{ComponentHandle, DataTransfer, Global, Model, ModelRc, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Rows<T> = Rc<VecModel<T>>;

/// Page numbers, as in `Data.tab`.
pub const HOME: i32 = 4;
pub const FOCUS: i32 = 5;
pub const NOTES: i32 = 6;
pub const SETTINGS: i32 = 7;
pub const REVIEW: i32 = 8;

/// What the user looks at. Kept while the window is closed, so it opens at the same place.
pub struct Place {
    pub tab: Cell<i32>,
    pub list: Cell<i32>,
    /// Today shows suggestions.
    choosing: Cell<bool>,
    /// The task in the form gets a star.
    for_today: Cell<bool>,
    year: Cell<i32>,
    picked: Cell<Option<Day>>,
    /// Home shows a month, not a week.
    pub month: Cell<bool>,
    /// The subject shown on Focus. 0 is all focus time.
    pub subject: Cell<i64>,
    pub weeks_back: Cell<i32>,
    /// The Monday of the week on Review. `None` is this week.
    pub review: Cell<Option<Day>>,
}

impl Place {
    pub fn new(today: Day) -> Self {
        Place {
            tab: Cell::new(HOME),
            list: Cell::new(view::PRIORITIES),
            choosing: Cell::new(false),
            for_today: Cell::new(false),
            year: Cell::new(today.year()),
            picked: Cell::new(None),
            month: Cell::new(false),
            subject: Cell::new(0),
            weeks_back: Cell::new(0),
            review: Cell::new(None),
        }
    }

    /// Goals moves on to the new year if it showed the current one. An open Review keeps its week, as someone may be writing.
    pub fn new_day(&self, before: Day, now: Day) {
        if self.year.get() == before.year() {
            self.year.set(now.year());
        }
        if self.tab.get() == REVIEW {
            let shown = self.review.get().unwrap_or(week_start(before));
            self.review.set(Some(shown).filter(|week| *week != week_start(now)));
        }
    }
}

/// What the choices in the form's lists stand for, in the same order.
#[derive(Default)]
struct Choices {
    lists: Vec<Option<i64>>,
    goals: Vec<Option<i64>>,
    books: Vec<Option<i64>>,
    quarters: Vec<Quarter>,
}

pub struct Main {
    pub window: MainWindow,
    pub today_rows: Rows<TodayRow>,
    today_goals: Rows<TodayGoal>,
    today_lines: Rows<TodayLine>,
    boxes: [Rows<TaskRow>; 4],
    lists: Rows<ListRow>,
    tasks: Rows<TaskRow>,
    books: Rows<BookRow>,
    finished: Rows<BookRow>,
    week: Rows<WeekLine>,
    pub week_goals: Rows<CheckRow>,
    wishes: Rows<CheckRow>,
    pub review_progress: Rows<TodayGoal>,
    pub review_still: Rows<TodayGoal>,
    quarters: Rows<QuarterRow>,
    pub plan: Rows<PinRow>,
    pub home_days: Rows<HomeDay>,
    pub home_goals: Rows<TodayGoal>,
    pub focus_on: Rows<SharedString>,
    pub sessions: Rows<SessionRow>,
    pub subjects: Rows<SubjectRow>,
    pub notes: Rows<NoteRow>,
    pub copies: Rows<CopyRow>,
    /// The whole year, then its four quarters.
    goals: [Rows<GoalRow>; 5],
    choices: RefCell<Choices>,
}

/// Changes only the rows that differ, so the keyboard focus and the scroll position stay.
pub fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, new: Vec<T>) {
    // New rows on top push the others down, together with the keyboard.
    let more = new.len().saturating_sub(model.row_count());
    if more > 0 && model.iter().eq(new[more..].iter().cloned()) {
        new.into_iter().take(more).enumerate().for_each(|(i, row)| model.insert(i, row));
        return;
    }
    while model.row_count() > new.len() {
        model.remove(model.row_count() - 1);
    }
    for (i, row) in new.into_iter().enumerate() {
        match model.row_data(i) {
            None => model.push(row),
            Some(old) if old != row => model.set_row_data(i, row),
            Some(_) => {}
        }
    }
}

/// How a closed group is remembered.
fn group(tab: i32, heading: &str) -> String {
    format!("{tab}/{heading}")
}

fn texts<'a>(items: impl IntoIterator<Item = &'a str>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from_iter(items.into_iter().map(SharedString::from)))
}

/// Up to a million, which is enough for pages and minutes.
fn number(text: &str) -> Option<u32> {
    text.trim().parse().ok().filter(|n| *n <= 1_000_000)
}

fn position(ids: &[Option<i64>], id: Option<i64>) -> i32 {
    ids.iter().position(|i| *i == id).unwrap_or(0) as i32
}

/// Fills the goals of the form. A finished goal stays in the list of what belongs to it.
fn offer_goals(db: &Db, form: &Form, chosen: Option<i64>) -> rusqlite::Result<Vec<Option<i64>>> {
    let mut open = goals::open_goals(db)?;
    if let Some(goal) = chosen
        && open.iter().all(|g| g.id != goal)
    {
        open.push(goals::get(db, goal)?);
    }
    form.set_goals(texts(["None"].into_iter().chain(open.iter().map(|g| g.title.as_str()))));
    let ids: Vec<_> = [None].into_iter().chain(open.iter().map(|g| Some(g.id))).collect();
    form.set_goal(position(&ids, chosen));
    Ok(ids)
}

fn check_book_pages(id: i64, page: u32, total: u32) -> Option<&'static str> {
    if id == 0 && page >= total {
        Some("The current page must be lower than the total.")
    } else if page > total {
        Some("The current page cannot be higher than the total.")
    } else {
        None
    }
}

impl App {
    pub fn open_main(self: &Rc<Self>) {
        self.check_day();
        if let Some(main) = &*self.main.borrow() {
            if let Some(h) = win::hwnd(main.window.window()) {
                win::to_front(h);
            }
            return;
        }
        self.place.choosing.set(false);
        self.place.review.set(None);
        let result = (|| {
            let window = MainWindow::new()?;
            window.set_picture(crate::app::icon(64));
            crate::tips::connect(&window);
            let main = Main {
                today_rows: Rows::default(),
                today_goals: Rows::default(),
                today_lines: Rows::default(),
                boxes: Default::default(),
                lists: Rows::default(),
                tasks: Rows::default(),
                books: Rows::default(),
                finished: Rows::default(),
                week: Rows::default(),
                week_goals: Rows::default(),
                wishes: Rows::default(),
                review_progress: Rows::default(),
                review_still: Rows::default(),
                quarters: Rows::default(),
                plan: Rows::default(),
                home_days: Rows::default(),
                home_goals: Rows::default(),
                focus_on: Rows::default(),
                sessions: Rows::default(),
                subjects: Rows::default(),
                notes: Rows::default(),
                copies: Rows::default(),
                goals: Default::default(),
                choices: RefCell::default(),
                window,
            };
            main.show_models();
            self.connect_main(&main.window);
            let weak = Rc::downgrade(self);
            main.window.window().on_close_requested(move || {
                crate::tips::hide();
                if let Some(app) = weak.upgrade() {
                    // Dropping the component gives its memory back. It cannot be dropped inside its own event.
                    app.wait_for_keys(false);
                    app.later(|app| drop(app.main.take()));
                }
                slint::CloseRequestResponse::HideWindow
            });
            main.window.show()?;
            when_created(main.window.as_weak(), |_, h| {
                win::make_light(h);
                win::center(h, win::screens().first().copied());
                win::to_front(h);
            });
            *self.main.borrow_mut() = Some(main);
            Ok::<_, slint::PlatformError>(())
        })();
        self.check(result);
        self.refresh_main();
        self.look_for_update(false);
    }

    /// Fills the open tab. The others are filled when they are opened.
    pub fn refresh_main(self: &Rc<Self>) {
        if let Some(main) = &*self.main.borrow() {
            self.check(self.fill(main));
        }
    }

    fn fill(&self, main: &Main) -> rusqlite::Result<()> {
        let (db, today, place) = (&self.db, self.day.get(), &self.place);
        let data = Data::get(&main.window);
        data.set_tab(place.tab.get());
        // For the dot beside Settings, which every page shows.
        data.set_update_new(self.new_version()?.map(|v| v.to_string()).unwrap_or_default().into());
        data.set_pinned(view::pin_key(settings::pinned_list(db)?));
        let closed = settings::folded(db)?;
        let closed = |heading: &str| closed.contains(&group(place.tab.get(), heading));
        match place.tab.get() {
            0 => {
                let score = self.score.get();
                data.set_date(view::long_date(today).into());
                data.set_kept(score.kept as i32);
                data.set_planned(score.planned as i32);
                data.set_today_words(today::summary(&score).into());
                data.set_choosing(place.choosing.get());
                let page = today::page(db, today, place.choosing.get(), closed)?;
                data.set_today_height(page.height);
                sync(&main.today_rows, page.rows);
                sync(&main.today_goals, page.goals);
                // A line that goes to another row is made anew, because a change of the old one would look like a tick.
                for (i, line) in page.lines.iter().enumerate() {
                    if main.today_lines.row_data(i).is_some_and(|old| old.row != line.row) {
                        main.today_lines.remove(i);
                        main.today_lines.insert(i, line.clone());
                    }
                }
                sync(&main.today_lines, page.lines);
            }
            1 => {
                let lists = view::list_rows(db, today)?;
                let current = lists.iter().find(|l| l.key == place.list.get() && !l.title.is_empty());
                let (key, title) = current.map_or((view::INBOX, "Inbox".into()), |l| (l.key, l.title.clone()));
                place.list.set(key);
                data.set_list(key);
                data.set_list_title(title);
                if key == view::PRIORITIES {
                    for (model, rows) in main.boxes.iter().zip(view::boxes(db, today)?) {
                        sync(model, rows);
                    }
                } else {
                    sync(&main.tasks, view::task_rows(db, key, today)?);
                }
                sync(&main.lists, view::fold(lists, closed));
            }
            2 => {
                data.set_weekday(view::weekday(today));
                sync(&main.books, view::book_rows(db, false)?);
                sync(&main.finished, view::book_rows(db, true)?);
                sync(&main.week, view::fold(view::week_lines(db, today)?, closed));
            }
            HOME => self.fill_home(main)?,
            FOCUS => self.fill_focus(main)?,
            NOTES => self.fill_notes(main)?,
            SETTINGS => self.fill_settings(main)?,
            REVIEW => self.fill_review(main)?,
            _ => self.fill_goals(main, &data)?,
        }
        Ok(())
    }

    fn fill_goals(&self, main: &Main, data: &Data) -> rusqlite::Result<()> {
        let (db, today) = (&self.db, self.day.get());
        let year = self.place.year.get();
        let picked = self.place.picked.get();
        sync(&main.week_goals, view::week_goal_rows(db, today)?);
        sync(&main.wishes, view::wish_rows(db)?);
        data.set_year(year);
        data.set_earlier(year > score::first_year(db)?.unwrap_or(today.year()));
        // One year ahead, so January can be planned in December.
        data.set_later(year <= today.year());
        data.set_totals(view::totals_line(db, year)?.into());
        data.set_day_line(match picked {
            Some(day) => view::day_line(db, day)?.into(),
            None => "Each square is a day. Darker means more of the plan was done. Click one for details.".into(),
        });
        let mut rows = Vec::new();
        for (i, model) in main.goals.iter().enumerate() {
            let q = Quarter { year, q: i as u8 };
            let goals = view::goal_rows(db, q, today)?;
            let picture = if i == 0 {
                Default::default()
            } else {
                let cells = view::quarter_cells(q, &score::days(db, q.first_day(), q.last_day())?, today);
                let mut marked = vec![(today, [0x12, 0x28, 0x2a])];
                marked.extend(picked.map(|day| (day, [0xb2, 0x73, 0x00])));
                view::paint(q, &cells, &marked, main.window.window().scale_factor())
            };
            let (second, third) = if i == 0 { (0, 0) } else { view::month_columns(q) };
            rows.push(QuarterRow {
                second,
                third,
                number: i as i32,
                title: q.label().into(),
                picture,
                current: q.first_day() <= today && today <= q.last_day(),
                open: q.last_day() >= today,
                goals: ModelRc::from(model.clone()),
            });
            sync(model, goals);
        }
        // Quarters that are over come last, so the running one is in sight. An earlier year keeps its order.
        rows.sort_by_key(|row| year == today.year() && row.number > 0 && !row.open);
        sync(&main.quarters, rows);
        Ok(())
    }

    /// Shows one line at the bottom of the main window for a moment. A button that is still open stays.
    pub fn say(self: &Rc<Self>, text: &str) {
        let line = match &*self.gone.borrow() {
            Some((open, _)) => format!("{}. {open}", text.trim_end_matches('.')),
            None => text.into(),
        };
        if let Some(main) = &*self.main.borrow() {
            Data::get(&main.window).set_message(line.into());
            if self.gone.borrow().is_none() {
                Data::get(&main.window).set_answer("".into());
            }
        }
        let weak = Rc::downgrade(self);
        self.message.start(slint::TimerMode::SingleShot, std::time::Duration::from_secs(5), move || {
            let Some(app) = weak.upgrade() else { return };
            app.gone.take();
            app.close_message();
        });
    }

    pub fn close_message(&self) {
        if let Some(main) = &*self.main.borrow() {
            Data::get(&main.window).set_message("".into());
            Data::get(&main.window).set_answer("".into());
        }
    }

    /// The line with a button that brings `gone` back.
    pub fn offer(self: &Rc<Self>, text: &str, gone: Gone, button: &str) {
        self.gone.take();
        self.say(text);
        self.gone.replace(Some((text.into(), gone)));
        if let Some(main) = &*self.main.borrow() {
            Data::get(&main.window).set_answer(button.into());
        }
    }

    // ---- what a click does

    fn connect_main(self: &Rc<Self>, window: &MainWindow) {
        let act = Act::get(window);
        on!(self, act, on_tab, |app, tab| {
            app.place.tab.set(tab);
            app.place.choosing.set(false);
            app.wait_for_keys(false);
            app.check_day();
            // After the new day, which keeps the week of an open page.
            app.place.review.set(None);
            app.refresh_main();
        });
        on!(self, act, on_pin, |app, key| app.toggle_pin(key));
        on!(self, act, on_open_list, |app, key| {
            app.place.list.set(key);
            app.refresh_main();
        });
        on!(self, act, on_fold, |app, heading| {
            app.check(settings::toggle_fold(&app.db, &group(app.place.tab.get(), &heading)));
            app.refresh_main();
        });
        on!(self, act, on_add_line, |app, text| app.add_line(&text));
        on!(self, act, on_finish_task, |app, id, done| app.finish_task(id as i64, done));
        on!(self, act, on_star, |app, id, star| app.star(id as i64, star));
        on!(self, act, on_suggest, |app, on, keys| app.suggest(on, keys));
        on!(self, act, on_pick_task, |app, id, keys| {
            app.star(id as i64, true);
            app.keyboard_to_today(keys);
        });
        on!(self, act, on_keep_keyboard, |app, row| {
            let gone = app.main.borrow().as_ref().is_some_and(|m| m.today_rows.row_data(row as usize).is_none_or(|r| r.kind != TodayKind::Task));
            app.keyboard_to_today(gone);
        });
        on!(self, act, on_new_today, |app| {
            app.open_form(FormKind::Task, 0, 0);
            app.place.for_today.set(true);
        });
        on!(self, act, on_show_due, |app| {
            app.place.tab.set(1);
            app.place.list.set(view::NEXT7);
            app.refresh_main();
        });
        on!(self, act, on_tomorrow, |app, id| app.move_to_tomorrow(id as i64));
        on!(self, act, on_focus_task, |app, id| app.focus_task(id as i64));
        on!(self, act, on_restore, |app, id| app.change(tasks::restore(&app.db, id as i64)));
        act.on_carry(|id| {
            let mut data = DataTransfer::default();
            data.set_user_data(Rc::new(id as i64));
            data
        });
        on!(self, act, on_drop_task, |app, data, quadrant| {
            if let Some(id) = data.user_data().and_then(|id| id.downcast_ref::<i64>().copied()) {
                app.move_to_box(id, quadrant as u8);
            }
        });
        on!(self, act, on_show_month, |app, on| {
            app.place.month.set(on);
            app.refresh_main();
        });
        on!(self, act, on_play_pause, |app| app.play_pause());
        on!(self, act, on_stop, |app| app.stop_focus());
        on!(self, act, on_reset, |app| app.reset_focus());
        on!(self, act, on_delete_session, |app, session| app.delete_session(session as i64));
        // The row on screen has the text already.
        on!(self, act, on_session_note, |app, session, text| {
            app.check(focus::set_note(&app.db, session as i64, &text));
        });
        on!(self, act, on_take_break, |app| app.take_break());
        on!(self, act, on_set_stopwatch, |app, on| app.set_stopwatch(on));
        on!(self, act, on_set_length, |app, text| app.type_length(&text));
        on!(self, act, on_set_rest, |app, text| app.type_rest(&text));
        on!(self, act, on_set_rest_auto, |app, auto| {
            let rest = app.timer.borrow().rest();
            app.set_rest(Rest { auto, ..rest });
        });
        self.connect_eyes(&act);
        on!(self, act, on_choose, |app, index| app.choose(index));
        on!(self, act, on_assign, |app, session, index| app.assign(session as i64, index));
        on!(self, act, on_open_subject, |app, key| {
            app.place.subject.set(key as i64);
            app.refresh_main();
        });
        on!(self, act, on_focus_subject, |app, key| app.focus_subject(key as i64));
        on!(self, act, on_turn_week, |app, by| app.turn_week(by));
        on!(self, act, on_add_note, |app| app.add_note());
        let weak = Rc::downgrade(self);
        act.on_note_typed(move |id, title, text, cursor| {
            weak.upgrade().map_or(-1, |app| app.note_typed(id as i64, &title, &text, cursor))
        });
        on!(self, act, on_note_joined, |app, id, title, text| app.note_joined(id as i64, &title, &text));
        on!(self, act, on_note_copied, |app| app.say("Copied"));
        on!(self, act, on_delete_note, |app, id| app.delete_note(id as i64));
        on!(self, act, on_float_note, |app, id| app.float_from_page(id as i64));
        self.connect_settings(&act);
        self.connect_review(&act);
        on!(self, act, on_undo, |app| app.undo());
        on!(self, act, on_tick_routine, |app, id, on| app.change(routines::set_tick(&app.db, id as i64, app.day.get(), on)));
        on!(self, act, on_focus_routine, |app, id| app.focus_routine(id as i64));
        on!(self, act, on_read_again, |app, id| app.change(reading::read_again(&app.db, id as i64, app.day.get())));
        on!(self, act, on_finish_week_goal, |app, id, done| {
            app.change(goals::set_week_done(&app.db, id as i64, done.then_some(app.day.get())))
        });
        on!(self, act, on_finish_goal, |app, id, done| {
            app.change(goals::set_done(&app.db, id as i64, done.then_some(app.day.get())))
        });
        on!(self, act, on_move_goal, |app, id| {
            app.change(goals::move_to_now(&app.db, id as i64, app.day.get()))
        });
        on!(self, act, on_promote, |app, id| {
            if let Some(q) = app.check(goals::promote_wish(&app.db, id as i64, app.day.get())) {
                app.say(&format!("Added to {}", q.label()));
            }
            app.refresh();
        });
        on!(self, act, on_turn_year, |app, by| {
            app.place.year.set(app.place.year.get() + by);
            app.place.picked.set(None);
            app.refresh_main();
        });
        on!(self, act, on_pick_day, |app, quarter, column, row| {
            let q = Quarter { year: app.place.year.get(), q: quarter as u8 };
            if let Some(day) = view::day_at(q, column, row).filter(|d| *d <= app.day.get()) {
                app.place.picked.set(Some(day));
                app.refresh_main();
            }
        });
        on!(self, act, on_step_day, |app, by| {
            let last = Quarter { year: app.place.year.get(), q: 4 }.last_day();
            let from = app.place.picked.get().unwrap_or(app.day.get().min(last));
            let to = from + chrono::TimeDelta::days(by as i64);
            if to <= app.day.get() && to.year() == app.place.year.get() {
                app.place.picked.set(Some(to));
                app.refresh_main();
            }
        });
        on!(self, act, on_add, |app, kind, preset| app.open_form(kind, 0, preset));
        on!(self, act, on_edit, |app, kind, id| app.open_form(kind, id as i64, 0));

        let form = Form::get(window);
        on!(self, form, on_cancel, |app| app.close_form());
        on!(self, form, on_save, |app| app.save_form());
        on!(self, form, on_delete, |app| app.delete_form());
        on!(self, form, on_due_in, |app, after| app.set_due(Some(app.day.get() + Days::new(after as u64))));
        on!(self, form, on_date_text, |app, date| view::day_text(view::from_date(date), app.day.get()).into());
        form.on_month_text(|date| view::from_date(date).format("%B %Y").to_string().into());
        form.on_blanks_before(|date| view::weekday(view::from_date(Date { day: 1, ..date })));
        form.on_days_in(|date| view::from_date(date).num_days_in_month() as i32);
        form.on_moved(|date, months, days| view::to_date(view::moved(view::from_date(date), months, days)));
    }

    /// Reports a failed change, then shows the new state.
    pub fn change(self: &Rc<Self>, result: rusqlite::Result<()>) {
        self.check(result);
        self.refresh();
    }

    fn add_line(self: &Rc<Self>, text: &str) {
        let Some(title) = clean_title(text) else { return };
        let list = self.place.list.get();
        let due = (list == view::NEXT7).then_some(self.day.get());
        let list_id = (list > 0).then_some(list as i64);
        let task = TaskInput { title, quadrant: 4, list_id, due, goal_id: None };
        self.change(tasks::add(&self.db, &task).map(|_| ()));
    }

    pub fn finish_task(self: &Rc<Self>, id: i64, done: bool) {
        if self.check(tasks::set_done(&self.db, id, done.then_some(self.day.get()))).is_some() && done {
            self.offer("Task done", Gone::Done(id), "Undo");
        }
        self.refresh();
    }

    fn move_to_box(self: &Rc<Self>, id: i64, quadrant: u8) {
        let Some(Some(old)) = self.check(tasks::get(&self.db, id)) else { return };
        if old.quadrant != quadrant && self.check(tasks::set_quadrant(&self.db, id, quadrant)).is_some() {
            let name = self.main.borrow().as_ref().and_then(|m| Data::get(&m.window).get_priorities().row_data(quadrant as usize - 1));
            self.offer(&format!("Moved to {}", name.unwrap_or_default()), Gone::Box(id, old.quadrant), "Undo");
        }
        self.refresh();
    }

    fn suggest(self: &Rc<Self>, on: bool, keys: bool) {
        self.place.choosing.set(on);
        self.refresh_main();
        self.keyboard_to_today(keys);
    }

    /// The row that had the keyboard may be gone. It goes on at the first suggestion, or at the button that opens them.
    fn keyboard_to_today(&self, keys: bool) {
        if let Some(main) = self.main.borrow().as_ref().filter(|_| keys) {
            let place = main.today_rows.iter().position(|r| matches!(r.kind, TodayKind::Option | TodayKind::Choose | TodayKind::ChooserEnd));
            Data::get(&main.window).set_today_focus(place.map_or(-1, |i| i as i32));
        }
    }

    pub fn move_to_tomorrow(self: &Rc<Self>, id: i64) {
        let Some(Some(old)) = self.check(tasks::get(&self.db, id)) else { return };
        if self.check(tasks::set_due(&self.db, id, Some(self.day.get() + Days::new(1)))).is_some() {
            self.offer("Moved to tomorrow", Gone::Due(id, old.due), "Undo");
        }
        self.refresh();
    }

    fn star(self: &Rc<Self>, id: i64, on: bool) {
        self.change(tasks::set_star(&self.db, id, on));
    }

    pub fn focus_task(self: &Rc<Self>, id: i64) {
        if let Some(Some(t)) = self.check(tasks::get(&self.db, id)) {
            self.focus_on(view::task_target(&t));
        }
    }

    pub fn focus_routine(self: &Rc<Self>, id: i64) {
        if let Some(r) = self.check(routines::get(&self.db, id)) {
            self.focus_on(view::routine_target(&r));
        }
    }

    /// Pressing play on what is already running must not start it from the beginning.
    pub fn focus_on(self: &Rc<Self>, target: Target) {
        let (phase, same) = {
            let timer = self.timer.borrow();
            (timer.phase(), timer.target().is_some_and(|t| t.same_as(&target)))
        };
        match phase {
            Phase::Running if same => {}
            Phase::Paused if same => self.play_pause(),
            _ => self.start_focus(target),
        }
        if !self.timer_shown() {
            self.show_timer(true);
        }
    }

    // ---- the form

    fn set_due(&self, due: Option<Day>) {
        if let Some(main) = &*self.main.borrow() {
            self.set_due_in(&Form::get(&main.window), due);
        }
    }

    fn close_form(self: &Rc<Self>) {
        if let Some(main) = &*self.main.borrow() {
            main.window.invoke_close_form();
        }
        self.refresh();
    }

    /// `id` is 0 for something new. `preset` is what the button that was pressed belongs to.
    pub fn open_form(self: &Rc<Self>, kind: FormKind, id: i64, preset: i32) {
        self.place.for_today.set(false);
        if let Some(main) = &*self.main.borrow()
            && self.check(self.fill_form(main, kind, id, preset)).is_some()
        {
            main.window.invoke_open_form();
        }
    }

    fn fill_form(&self, main: &Main, kind: FormKind, id: i64, preset: i32) -> rusqlite::Result<()> {
        let db = &self.db;
        let form = Form::get(&main.window);
        let own: Vec<(i64, String)> = tasks::lists(db)?;
        let (noun, verb) = match kind {
            FormKind::Task => ("task", "Add task"),
            FormKind::Routine => ("routine", "Add routine"),
            FormKind::Book => ("book", "Add book"),
            FormKind::Goal => ("goal", "Add goal"),
            FormKind::WeekGoal => ("weekly goal", "Add goal"),
            FormKind::Wish => ("wish", "Add wish"),
            // On the Focus page a list is called what it is there.
            FormKind::List if self.place.tab.get() == FOCUS => ("subject", "Add subject"),
            FormKind::List => ("list", "Add list"),
            FormKind::LogPages => ("", "Log pages"),
        };
        form.set_kind(kind);
        form.set_id(id as i32);
        form.set_error("".into());
        form.set_name("".into());
        form.set_amount("".into());
        form.set_heading(format!("{} {noun}", if id == 0 { "Add" } else { "Edit" }).into());
        form.set_save_text(if id == 0 { verb.into() } else { "Save".into() });

        let mut choices = Choices::default();
        match kind {
            FormKind::Task => {
                let list = self.place.list.get();
                let on_tasks = self.place.tab.get() == 1;
                let old = if id == 0 { None } else { tasks::get(db, id)? };
                let t = old.unwrap_or(Task {
                    id: 0,
                    title: String::new(),
                    quadrant: if preset == 0 { 4 } else { preset as u8 },
                    list_id: (on_tasks && list > 0).then_some(list as i64),
                    due: (on_tasks && list == view::NEXT7).then_some(self.day.get()),
                    goal_id: None,
                    star: false,
                    done_day: None,
                    deleted_day: None,
                });
                form.set_name((&t.title).into());
                form.set_priority(t.quadrant as i32 - 1);
                form.set_lists(texts(["Inbox"].into_iter().chain(own.iter().map(|l| l.1.as_str()))));
                choices.lists = [None].into_iter().chain(own.iter().map(|l| Some(l.0))).collect();
                form.set_list(position(&choices.lists, t.list_id));
                choices.goals = offer_goals(db, &form, t.goal_id)?;
                self.set_due_in(&form, t.due);
            }
            FormKind::Routine => {
                let r = if id == 0 {
                    let (part, kind) = (Part::Morning, Kind::Tick);
                    Routine { id, title: String::new(), part, kind, weekdays: routines::EVERY_DAY, goal_id: None, stopped: false }
                } else {
                    routines::get(db, id)?
                };
                form.set_name((&r.title).into());
                form.set_part(r.part as i32);
                form.set_days(ModelRc::new(VecModel::from_iter((0..7).map(|i| r.weekdays >> i & 1 == 1))));
                let (measure, amount, list_id, book_id) = match r.kind {
                    Kind::Tick => (0, None, None, None),
                    Kind::Minutes { target, list_id } => (1, Some(target), list_id, None),
                    Kind::Pages { target, book_id } => (2, Some(target), None, book_id),
                };
                choices.goals = offer_goals(db, &form, r.goal_id)?;
                form.set_measure(measure);
                form.set_amount(amount.map(|n| n.to_string()).unwrap_or_default().into());
                form.set_lists(texts(["No list"].into_iter().chain(own.iter().map(|l| l.1.as_str()))));
                choices.lists = [None].into_iter().chain(own.iter().map(|l| Some(l.0))).collect();
                form.set_list(position(&choices.lists, list_id));
                let mut books = reading::books(db, false)?;
                books.extend(reading::books(db, true)?.into_iter().filter(|b| Some(b.id) == book_id));
                form.set_books(texts(books.iter().map(|b| b.title.as_str())));
                choices.books = books.iter().map(|b| Some(b.id)).collect();
                form.set_book(position(&choices.books, book_id));
            }
            FormKind::Book => {
                form.set_total("".into());
                form.set_page("0".into());
                form.set_per_day("".into());
                if let Some(b) = self.find_book(id)? {
                    form.set_name(b.title.into());
                    form.set_total(b.total.to_string().into());
                    form.set_page(b.page.to_string().into());
                }
            }
            FormKind::Goal => {
                let old = if id == 0 { None } else { Some(goals::get(db, id)?) };
                let book_id = old.as_ref().and_then(|g| g.book_id);
                form.set_name(old.map(|g| g.title).unwrap_or_default().into());
                let mut books = reading::books(db, false)?;
                books.extend(reading::books(db, true)?.into_iter().filter(|b| Some(b.id) == book_id));
                let names: Vec<String> = books.iter().map(|b| format!("Pages of {}", b.title)).collect();
                form.set_books(texts(["Linked tasks"].into_iter().chain(names.iter().map(String::as_str))));
                choices.books = [None].into_iter().chain(books.iter().map(|b| Some(b.id))).collect();
                form.set_book(position(&choices.books, book_id));
                let year = self.place.year.get();
                let quarters = (0..=4).map(|q| Quarter { year, q });
                choices.quarters = quarters.filter(|q| q.last_day() >= self.day.get()).collect();
                let labels: Vec<String> = choices.quarters.iter().map(|q| q.label()).collect();
                form.set_quarters(texts(labels.iter().map(String::as_str)));
                form.set_quarter(choices.quarters.iter().position(|q| q.q as i32 == preset).unwrap_or(0) as i32);
            }
            FormKind::WeekGoal => {
                if id != 0 {
                    form.set_name(goals::week_title(db, id)?.into());
                }
            }
            FormKind::Wish => {
                let old = goals::wishes(db)?.into_iter().find(|w| w.0 == id);
                form.set_name(old.map(|w| w.1).unwrap_or_default().into());
            }
            FormKind::List => {
                form.set_name(own.into_iter().find(|l| l.0 == id).map(|l| l.1).unwrap_or_default().into());
            }
            FormKind::LogPages => {
                let title = self.find_book(preset as i64)?.map(|b| b.title).unwrap_or_default();
                form.set_heading(format!("Pages read in {title}").into());
                choices.books = vec![Some(preset as i64)];
            }
        }
        *main.choices.borrow_mut() = choices;
        Ok(())
    }

    fn set_due_in(&self, form: &Form, due: Option<Day>) {
        form.set_has_due(due.is_some());
        form.set_due(view::to_date(due.unwrap_or(self.day.get())));
    }

    fn find_book(&self, id: i64) -> rusqlite::Result<Option<reading::Book>> {
        let mut all = reading::books(&self.db, false)?;
        all.extend(reading::books(&self.db, true)?);
        Ok(all.into_iter().find(|b| b.id == id))
    }

    fn save_form(self: &Rc<Self>) {
        let answer = {
            let main = self.main.borrow();
            let Some(main) = &*main else { return };
            match self.save_answers(main) {
                Ok(message) => Ok(message),
                Err(Refusal::Say(why)) => {
                    Form::get(&main.window).set_error(why.into());
                    return;
                }
                Err(Refusal::Failed(e)) => Err(e),
            }
        };
        if let Some((message, gone)) = self.check(answer) {
            self.end_old_offer();
            self.close_form();
            match gone {
                Some(gone) => self.offer(&message, gone, "Undo"),
                None => self.say(&message),
            }
        }
    }

    /// Undo must not overwrite what the form has just changed.
    fn end_old_offer(&self) {
        let main = self.main.borrow();
        let Some(form) = main.as_ref().map(|m| Form::get(&m.window)).filter(|f| f.get_id() != 0) else { return };
        let (kind, id) = (form.get_kind(), form.get_id() as i64);
        self.gone.borrow_mut().take_if(|(_, gone)| match gone {
            Gone::Box(task, _) | Gone::Due(task, _) => kind == FormKind::Task && *task == id,
            Gone::Pages(..) => matches!(kind, FormKind::Routine | FormKind::Book | FormKind::Goal),
            _ => false,
        });
    }

    /// Saves what the form holds. Returns the line to show, and what Undo takes back.
    fn save_answers(&self, main: &Main) -> Result<(String, Option<Gone>), Refusal> {
        let (db, today) = (&self.db, self.day.get());
        let form = Form::get(&main.window);
        let choices = main.choices.borrow();
        let chosen = |ids: &[Option<i64>], i: i32| ids.get(i as usize).copied().flatten();
        let id = form.get_id() as i64;
        let kind = form.get_kind();
        let say = |why: &'static str| Err(Refusal::Say(why));

        if kind == FormKind::LogPages {
            let Some(pages) = number(&form.get_amount()).filter(|n| *n > 0) else {
                return say("Enter how many pages you read.");
            };
            let Some(book) = chosen(&choices.books, 0) else { return say("This book no longer exists.") };
            let title = self.find_book(book)?.map(|b| b.title).unwrap_or_default();
            let before = reading::before(db, book, today)?;
            let logged = reading::log_pages(db, book, pages, today)?;
            let message = match logged {
                Logged { finished: true, .. } => format!("Finished {title}"),
                Logged { added: 0, .. } => return Ok((format!("{title} is already finished"), None)),
                Logged { added: 1, .. } => "1 page logged".into(),
                Logged { added, .. } => format!("{added} pages logged"),
            };
            return Ok((message, Some(Gone::Pages(before, logged.added))));
        }

        let Some(title) = clean_title(&form.get_name()) else { return say("Enter a name.") };
        let message = if id == 0 { format!("Added {title}") } else { "Saved".into() };
        match kind {
            FormKind::Task => {
                let task = TaskInput {
                    title,
                    quadrant: form.get_priority() as u8 + 1,
                    list_id: chosen(&choices.lists, form.get_list()),
                    due: form.get_has_due().then(|| view::from_date(form.get_due())),
                    goal_id: chosen(&choices.goals, form.get_goal()),
                };
                if id == 0 {
                    let id = tasks::add(db, &task)?;
                    tasks::set_star(db, id, self.place.for_today.get())?;
                } else {
                    let before = tasks::get(db, id)?.and_then(|t| t.goal_id);
                    tasks::update(db, id, &task)?;
                    self.first_goal(Source::Task(id), before, task.goal_id)?;
                }
            }
            FormKind::Routine => {
                let weekdays = form.get_days().iter().enumerate().fold(0, |bits, (i, on)| bits | (on as u8) << i);
                if weekdays == 0 {
                    return say("Choose at least one day.");
                }
                let target = number(&form.get_amount()).filter(|n| *n > 0);
                let kind = match (form.get_measure(), target) {
                    (0, _) => Kind::Tick,
                    (_, None) => return say("Enter the amount per day."),
                    (1, Some(target)) => Kind::Minutes { target, list_id: chosen(&choices.lists, form.get_list()) },
                    (_, Some(target)) => match chosen(&choices.books, form.get_book()) {
                        None => return say("Add the book first, on the Routines page."),
                        book_id => Kind::Pages { target, book_id },
                    },
                };
                let part = [Part::Morning, Part::Day, Part::Evening][form.get_part() as usize];
                let r = Routine { id, title, part, kind, weekdays, goal_id: chosen(&choices.goals, form.get_goal()), stopped: false };
                if id == 0 {
                    routines::add(db, &r, today)?;
                } else {
                    let before = routines::get(db, id)?.goal_id;
                    routines::update(db, &r, today)?;
                    self.first_goal(Source::Routine(id), before, r.goal_id)?;
                }
            }
            FormKind::Book => {
                let Some(total) = number(&form.get_total()).filter(|n| *n > 0) else {
                    return say("Enter how many pages the book has.");
                };
                let page = form.get_page();
                let Some(page) = (if page.trim().is_empty() { Some(0) } else { number(&page) }) else {
                    return say("Enter the current page as a number.");
                };
                if let Some(error) = check_book_pages(id, page, total) {
                    return say(error);
                }
                let per_day = form.get_per_day();
                let per_day = match number(&per_day) {
                    None if !per_day.trim().is_empty() => return say("Enter the pages per day as a number."),
                    n => n,
                };
                if id == 0 {
                    reading::add_book(db, &NewBook { title, total, page, per_day }, today)?;
                } else if reading::change_book(db, id, &title, total, page, today)?.finished {
                    return Ok((format!("Finished {title}"), None));
                }
            }
            FormKind::Goal => {
                let book = chosen(&choices.books, form.get_book());
                let (goal, before) = if id != 0 {
                    let before = goals::get(db, id)?.book_id;
                    goals::update(db, id, &title, book)?;
                    (id, before)
                } else {
                    let Some(q) = choices.quarters.get(form.get_quarter() as usize) else {
                        return say("This year is over.");
                    };
                    (goals::add(db, &title, *q, book)?, None)
                };
                if let Some(book) = book.filter(|_| book != before) {
                    goals::link_book(db, goal, book)?;
                }
            }
            FormKind::WeekGoal if id != 0 => goals::rename_week(db, id, &title)?,
            FormKind::WeekGoal => goals::add_week(db, &title).map(|_| ())?,
            FormKind::Wish if id != 0 => goals::rename_wish(db, id, &title)?,
            FormKind::Wish => goals::add_wish(db, &title).map(|_| ())?,
            FormKind::List if id != 0 => tasks::rename_list(db, id, &title)?,
            FormKind::List => self.place.list.set(tasks::add_list(db, &title)? as i32),
            FormKind::LogPages => {}
        }
        Ok((message, None))
    }

    /// The first goal of a task or routine also gets the focus time from before, and the session on the clock.
    fn first_goal(&self, source: Source, before: Option<i64>, now: Option<i64>) -> rusqlite::Result<()> {
        let (None, Some(goal)) = (before, now) else { return Ok(()) };
        goals::claim(&self.db, source, goal)?;
        let mut timer = self.timer.borrow_mut();
        if let Some(t) = timer.target().filter(|t| t.source == source && t.goal_id.is_none()).cloned() {
            timer.set_target(Target { goal_id: Some(goal), ..t });
        }
        Ok(())
    }

    fn delete_form(self: &Rc<Self>) {
        let (kind, id) = {
            let main = self.main.borrow();
            let Some(main) = &*main else { return };
            let form = Form::get(&main.window);
            (form.get_kind(), form.get_id() as i64)
        };
        let (db, today) = (&self.db, self.day.get());
        let star = kind == FormKind::Task && self.check(tasks::get(db, id)).flatten().is_some_and(|t| t.star);
        let result = match kind {
            FormKind::Task => tasks::delete(db, id, today),
            FormKind::Routine => routines::delete(db, id),
            FormKind::Book => reading::delete_book(db, id, today),
            FormKind::Goal => goals::delete(db, id),
            FormKind::WeekGoal => goals::delete_week(db, id),
            FormKind::Wish => goals::delete_wish(db, id),
            FormKind::List => tasks::delete_list(db, id),
            FormKind::LogPages => Ok(()),
        };
        if self.check(result).is_some() {
            self.close_form();
            // The message takes the place of an older one, so its button must not come back.
            self.gone.take();
            self.say(match kind {
                FormKind::Task => return self.offer("Moved to Trash", Gone::Trash(id, star), "Undo"),
                FormKind::List => "Deleted. Its tasks are in Inbox, and its hours still count in All focus.",
                _ => "Deleted",
            });
        }
    }
}

/// Why the form was not saved.
enum Refusal {
    Say(&'static str),
    Failed(rusqlite::Error),
}

impl From<rusqlite::Error> for Refusal {
    fn from(e: rusqlite::Error) -> Self {
        Refusal::Failed(e)
    }
}

impl Main {
    /// The place of an open goal in the form's list.
    pub fn goal_choice(&self, id: i64) -> i32 {
        position(&self.choices.borrow().goals, Some(id))
    }

    fn show_models(&self) {
        let data = Data::get(&self.window);
        data.set_today_rows(self.today_rows.clone().into());
        data.set_today_goals(self.today_goals.clone().into());
        data.set_today_lines(self.today_lines.clone().into());
        let boxes = self.boxes.iter().map(|b| ModelRc::from(b.clone()));
        data.set_boxes(ModelRc::new(VecModel::from_iter(boxes)));
        data.set_lists(self.lists.clone().into());
        data.set_tasks(self.tasks.clone().into());
        data.set_books(self.books.clone().into());
        data.set_finished(self.finished.clone().into());
        data.set_week(self.week.clone().into());
        data.set_week_goals(self.week_goals.clone().into());
        data.set_wishes(self.wishes.clone().into());
        data.set_review_progress(self.review_progress.clone().into());
        data.set_review_still(self.review_still.clone().into());
        data.set_quarters(self.quarters.clone().into());
        data.set_plan(self.plan.clone().into());
        data.set_home_days(self.home_days.clone().into());
        data.set_home_goals(self.home_goals.clone().into());
        data.set_focus_on(self.focus_on.clone().into());
        data.set_sessions(self.sessions.clone().into());
        data.set_subjects(self.subjects.clone().into());
        data.set_notes(self.notes.clone().into());
        data.set_copies(self.copies.clone().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tasksteady::notes;

    #[test]
    fn a_first_goal_reaches_the_running_timer() {
        let app = crate::ui_tests::headless_app("first-goal");
        let goal = goals::add(&app.db, "Run a half marathon", Quarter { year: 2027, q: 1 }, None).unwrap();
        let task = TaskInput { title: "Buy running shoes".into(), quadrant: 2, list_id: None, due: None, goal_id: None };
        let id = tasks::add(&app.db, &task).unwrap();
        app.focus_task(id);
        app.open_main();
        app.open_form(FormKind::Task, id, 0);
        Form::get(&app.main.borrow().as_ref().unwrap().window).set_goal(1);
        app.save_form();
        assert_eq!(app.timer.borrow().target().unwrap().goal_id, Some(goal));
    }

    #[test]
    fn undo_takes_back_only_what_was_done() {
        let app = crate::ui_tests::headless_app("undo-tasks");
        let task = TaskInput { title: "Buy running shoes".into(), quadrant: 2, list_id: None, due: None, goal_id: None };
        let id = tasks::add(&app.db, &task).unwrap();
        tasks::set_star(&app.db, id, true).unwrap();
        let old = || tasks::get(&app.db, id).unwrap().unwrap();
        let first = old();
        app.open_main();
        app.open_form(FormKind::Task, id, 0);
        let acts: [fn(&Rc<App>, i64); 4] =
            [|app, id| app.finish_task(id, true), |app, id| app.move_to_box(id, 4), App::move_to_tomorrow, |app, _| app.delete_form()];
        for act in acts {
            tasks::update(&app.db, id, &task).unwrap();
            act(&app, id);
            assert_ne!(old(), first);
            // Something else changes before the click on Undo.
            app.db.conn.execute("UPDATE task SET title = 'Buy red shoes' WHERE id = ?1", [id]).unwrap();
            app.undo();
            assert_eq!(old(), Task { title: "Buy red shoes".into(), ..first.clone() });
            app.undo();
            assert_eq!(old().title, "Buy red shoes", "a second click does nothing");
        }
    }

    #[test]
    fn a_deletion_without_undo_ends_the_offer_before_it() {
        let app = crate::ui_tests::headless_app("delete-offer");
        let task = TaskInput { title: "Buy running shoes".into(), quadrant: 2, list_id: None, due: None, goal_id: None };
        let id = tasks::add(&app.db, &task).unwrap();
        let wish = goals::add_wish(&app.db, "See the northern lights").unwrap();
        app.open_main();
        app.finish_task(id, true);
        app.open_form(FormKind::Wish, wish, 0);
        app.delete_form();
        let main = app.main.borrow().as_ref().unwrap().window.clone_strong();
        assert_eq!((Data::get(&main).get_message().as_str(), Data::get(&main).get_answer().as_str()), ("Deleted", ""));
        app.undo();
        assert!(tasks::get(&app.db, id).unwrap().unwrap().done_day.is_some());
    }

    #[test]
    fn a_note_that_floated_floats_again_after_undo() {
        let app = crate::ui_tests::headless_app("undo-note");
        let floating = || notes::floating(&app.db).unwrap().map(|n| n.text);
        for floats in [true, false] {
            let id = notes::add(&app.db, 0).unwrap();
            notes::set_text(&app.db, id, "Room B 14", 0).unwrap();
            notes::set_floating(&app.db, if floats { id } else { 0 }).unwrap();
            app.delete_note(id);
            assert_eq!(floating(), None);
            app.undo();
            assert_eq!(floating(), floats.then(|| "Room B 14".into()));
        }
    }

    #[test]
    fn goals_move_on_to_the_new_year() {
        let day = |y, m, d| Day::from_ymd_opt(y, m, d).unwrap();
        let place = Place::new(day(2026, 12, 31));
        place.new_day(day(2026, 12, 31), day(2027, 1, 1));
        assert_eq!(place.year.get(), 2027);
        place.year.set(2025);
        place.new_day(day(2027, 12, 31), day(2028, 1, 1));
        assert_eq!(place.year.get(), 2025, "a year the user turned to stays");
    }

    #[test]
    fn book_pages_validation_distinguishes_add_and_edit() {
        assert_eq!(check_book_pages(0, 9, 10), None);
        assert_eq!(check_book_pages(0, 10, 10), Some("The current page must be lower than the total."));
        assert_eq!(check_book_pages(0, 11, 10), Some("The current page must be lower than the total."));
        assert_eq!(check_book_pages(1, 10, 10), None);
        assert_eq!(check_book_pages(1, 11, 10), Some("The current page cannot be higher than the total."));
    }
}
