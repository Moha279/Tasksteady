//! Runs the real screens without a native window.

use crate::main_window::sync;
use crate::{main_window, view, Act, Bar, CopyRow, Data, EdgeWindow, EyeWarningWindow, Figure, Form, FormKind, HomeDay, LineKind, MainWindow, NoteRow, SessionRow, NoteWindow, PinnedWindow, SubjectRow, TaskRow, TimerState, TimerWindow, TodayKind};
use crate::app::App;
use tasksteady::day::{self, Day};
use tasksteady::db::Db;
use tasksteady::routines::{self, EVERY_DAY, Kind, Part, Routine};
use tasksteady::tasks::{self, TaskInput};
use tasksteady::reading::{self, NewBook};
use tasksteady::{db, goals, notes, review, settings};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Global, LogicalPosition, Model, ModelRc, PhysicalSize, PlatformError, Rgb8Pixel, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

const WIDTH: usize = 1000;

struct Screen {
    main: MainWindow,
    window: Rc<MinimalSoftwareWindow>,
    pixels: RefCell<Vec<Rgb8Pixel>>,
}

impl Screen {
    fn open(tab: i32, tasks: usize) -> Self {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
        let main = MainWindow::new().unwrap();
        let row = |id| TaskRow { id, title: format!("Task {id}").into(), quadrant: 1, ..Default::default() };
        let rows = ModelRc::from(Rc::new(VecModel::from_iter((1..=tasks as i32).map(row))));
        let data = Data::get(&main);
        data.set_tab(tab);
        data.set_tasks(rows.clone());
        data.set_boxes(ModelRc::from(Rc::new(VecModel::from(vec![rows, ModelRc::default(), ModelRc::default(), ModelRc::default()]))));
        main.show().unwrap();
        window.set_size(PhysicalSize::new(WIDTH as u32, 700));
        window.dispatch_event(WindowEvent::WindowActiveChanged(true));
        let screen = Screen { main, window, pixels: RefCell::new(vec![Rgb8Pixel::default(); WIDTH * 700]) };
        screen.draw();
        screen
    }

    /// The four boxes, with these tasks in the first one.
    fn boxes(tasks: usize) -> Self {
        let screen = Self::open(1, tasks);
        Data::get(&screen.main).set_list(view::PRIORITIES);
        screen.draw();
        screen
    }

    fn draw(&self) {
        slint::platform::update_timers_and_animations();
        self.window.request_redraw();
        self.window.draw_if_needed(|r| {
            r.render(&mut self.pixels.borrow_mut(), WIDTH);
        });
    }

    fn press(&self, key: impl Into<slint::SharedString>) {
        let text = key.into();
        self.window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        self.window.dispatch_event(WindowEvent::KeyReleased { text });
        self.draw();
    }

    /// The tasks whose name can be reached and opened with the given key and Enter.
    fn reached(&self, key: Key, presses: usize) -> usize {
        let seen = Rc::new(RefCell::new(BTreeSet::new()));
        let found = seen.clone();
        Act::get(&self.main).on_edit(move |kind, id| {
            if kind == FormKind::Task {
                found.borrow_mut().insert(id);
            }
        });
        for _ in 0..presses {
            self.press(key);
            self.press(Key::Return);
        }
        seen.borrow().len()
    }

    /// Dark petrol pixels in an area: x, y, width, height.
    fn petrol(&self, (x, y, w, h): (usize, usize, usize, usize)) -> usize {
        let pixels = self.pixels.borrow();
        let is_petrol = |p: &Rgb8Pixel| p.r < 60 && (60..130).contains(&p.g) && (60..130).contains(&p.b);
        (y..y + h).map(|row| pixels[row * WIDTH + x..row * WIDTH + x + w].iter().filter(|p| is_petrol(p)).count()).sum()
    }

    fn point_at(&self, x: f32, y: f32) {
        self.window.dispatch_event(WindowEvent::PointerMoved { position: LogicalPosition::new(x, y) });
        self.draw();
    }
}

#[test]
fn tab_reaches_every_task_in_a_long_list() {
    assert_eq!(Screen::open(1, 24).reached(Key::Tab, 115), 24);
}

#[test]
fn shift_tab_goes_back_up_a_long_list() {
    let screen = Screen::open(1, 24);
    screen.reached(Key::Tab, 104);
    screen.window.dispatch_event(WindowEvent::KeyPressed { text: Key::Shift.into() });
    assert!(screen.reached(Key::Backtab, 95) >= 22);
}

#[test]
fn tab_reaches_every_task_in_a_box() {
    assert_eq!(Screen::boxes(12).reached(Key::Tab, 70), 12);
}

#[test]
fn pointing_at_a_task_shows_its_play_button() {
    let screen = Screen::boxes(1);
    // The first box's first row; its play button is left of the star.
    let play = (570, 105, 30, 32);
    screen.point_at(5.0, 695.0);
    assert_eq!(screen.petrol(play), 0);
    screen.point_at(450.0, 121.0);
    assert!(screen.petrol(play) > 10);
}

#[test]
fn the_play_button_shows_while_the_keyboard_is_in_its_row() {
    let screen = Screen::boxes(1);
    let ticked = Rc::new(RefCell::new(false));
    let seen = ticked.clone();
    Act::get(&screen.main).on_finish_task(move |_, _| *seen.borrow_mut() = true);
    let play = (570, 105, 30, 32);
    screen.point_at(5.0, 695.0);
    for _ in 0..40 {
        screen.press(Key::Tab);
        screen.press(Key::Return);
        if *ticked.borrow() {
            break;
        }
    }
    assert!(*ticked.borrow(), "Tab reaches the checkbox");
    assert!(screen.petrol(play) > 10);
}

#[test]
fn a_subject_dropdown_follows_its_row_after_a_choice() {
    let screen = Screen::open(5, 0);
    Data::get(&screen.main).set_focus_on(ModelRc::new(VecModel::from_iter(["A", "B", "C", "D"].map(Into::into))));
    let rows = sessions(&screen, &[7]);
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let seen = chosen.clone();
    Act::get(&screen.main).on_assign(move |_, i| seen.borrow_mut().push(i));
    let choose_next = || {
        // Opens the list of the first row, goes one down and takes it.
        drag(&screen.window, &[(200.0, 455.0)]);
        screen.press(Key::DownArrow);
        screen.press(Key::Return);
    };
    choose_next();
    rows.set_row_data(0, SessionRow { pick: 2, ..session(7) });
    screen.draw();
    choose_next();
    assert_eq!(*chosen.borrow(), [1, 3]);
}

/// Home with a week whose days are all in this band. Today is a Thursday.
fn rings(band: i32) -> Screen {
    let screen = Screen::open(4, 0);
    let day = |i: i32| HomeDay { name: "Mon".into(), part: 0.8, band, now: i == 3, words: format!("Day {i}").into(), ..Default::default() };
    let data = Data::get(&screen.main);
    data.set_weekday(3);
    data.set_home_days(ModelRc::new(VecModel::from_iter((0..7).map(day))));
    screen.draw();
    screen
}

/// The dark ink frame around the day the keyboard is on: its left edge.
fn framed(screen: &Screen) -> Option<usize> {
    let pixels = screen.pixels.borrow();
    let ink = |x: usize, y: usize| pixels[y * WIDTH + x] == Rgb8Pixel::new(0x12, 0x28, 0x2a);
    (20..980).find(|x| (200..290).all(|y| ink(*x, y)))
}

#[test]
fn the_keyboard_reads_the_rings() {
    let screen = rings(1);
    screen.point_at(5.0, 695.0);
    assert_eq!(framed(&screen), None);
    for _ in 0..20 {
        screen.press(Key::Tab);
        if framed(&screen).is_some() {
            break;
        }
    }
    let today = framed(&screen).expect("Tab reaches the rings");
    assert!((420..480).contains(&today), "it begins with today: {today}");
    screen.press(Key::LeftArrow);
    assert!(framed(&screen).unwrap() < today - 100, "the arrow goes to the day before");
    (0..9).for_each(|_| screen.press(Key::RightArrow));
    assert!(framed(&screen).unwrap() > 800, "and stops at Sunday");
    screen.press(Key::Tab);
    assert_eq!(framed(&screen), None, "one stop for all days");
}

#[test]
fn a_good_day_has_a_check() {
    // The middle of today's ring, without the ring itself.
    let check = (485, 210, 30, 30);
    let screen = rings(2);
    assert_eq!(screen.petrol(check), 0);
    let days = Data::get(&screen.main).get_home_days();
    days.set_row_data(3, HomeDay { band: 3, ..days.row_data(3).unwrap() });
    screen.draw();
    assert!(screen.petrol(check) > 40);
}

#[test]
fn a_long_message_stays_inside_the_window() {
    let screen = Screen::open(0, 1);
    Data::get(&screen.main).set_message("Added a very long name ".repeat(20).into());
    screen.draw();
    let pixels = screen.pixels.borrow();
    let row = &pixels[655 * WIDTH..656 * WIDTH];
    let dark = |p: &Rgb8Pixel| p.r < 40 && p.g < 60 && p.b < 60;
    assert!(dark(&row[40]), "the message is shown");
    assert!(!dark(&row[5]) && !dark(&row[WIDTH - 5]), "its box ends before the window does");
}

/// Reports what the callback of a slider or button was given.
type Fades = Rc<RefCell<Vec<(i32, bool)>>>;

#[test]
fn only_skip_closes_the_eye_break_warning() {
    let window = headless(270, 62);
    let warning = EyeWarningWindow::new().unwrap();
    warning.set_left(5);
    let skipped = Rc::new(Cell::new(0));
    let count = skipped.clone();
    warning.on_skip(move || count.set(count.get() + 1));
    warning.show().unwrap();
    drag(&window, &[(60.0, 22.0)]);
    drag(&window, &[(60.0, 42.0)]);
    assert_eq!(skipped.get(), 0, "the text is no button");
    drag(&window, &[(240.0, 31.0)]);
    assert_eq!(skipped.get(), 1);
}

struct HeadlessApp;

impl Platform for HeadlessApp {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

/// The whole app without its main window, with data from yesterday and the shortcut off. Its timers never run,
/// so nothing reaches the screen or the tray.
pub(crate) fn headless_app(name: &str) -> Rc<App> {
    let dir = std::env::temp_dir().join(format!("tasksteady-app-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("tasksteady.db");
    let db = db::open(&path, crate::app::today() - chrono::Days::new(1)).unwrap();
    settings::set_flag(&db, "quick_add_on", false).unwrap();
    slint::platform::set_platform(Box::new(HeadlessApp)).unwrap();
    App::start(db, path).unwrap()
}

fn headless(width: u32, height: u32) -> Rc<MinimalSoftwareWindow> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    window.set_size(PhysicalSize::new(width, height));
    window
}

/// Presses at the first point, moves through the others and lets go at the last.
fn drag(window: &MinimalSoftwareWindow, path: &[(f32, f32)]) {
    let at = |(x, y): (f32, f32)| LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    window.dispatch_event(WindowEvent::PointerMoved { position: at(path[0]) });
    window.dispatch_event(WindowEvent::PointerPressed { position: at(path[0]), button });
    for point in &path[1..] {
        slint::platform::update_timers_and_animations();
        window.dispatch_event(WindowEvent::PointerMoved { position: at(*point) });
    }
    window.dispatch_event(WindowEvent::PointerReleased { position: at(path[path.len() - 1]), button });
    slint::platform::update_timers_and_animations();
}

fn timer_window() -> (TimerWindow, Rc<MinimalSoftwareWindow>, Fades) {
    let window = headless(290, 128);
    let timer = TimerWindow::new().unwrap();
    let fades = Fades::default();
    let seen = fades.clone();
    let weak = timer.as_weak();
    timer.on_fade(move |value, last| {
        weak.unwrap().set_transparency(value);
        seen.borrow_mut().push((value, last));
    });
    timer.show().unwrap();
    (timer, window, fades)
}

#[test]
fn the_timers_slider_follows_the_mouse() {
    let (timer, window, fades) = timer_window();
    timer.set_slider_open(true);
    drag(&window, &[(115.0, 104.0), (130.0, 104.0), (160.0, 104.0), (225.0, 104.0)]);
    let seen = fades.borrow();
    assert!(seen.len() >= 5, "every step of the mouse counts: {seen:?}");
    assert!(seen.last().unwrap().1 && seen.last().unwrap().0 >= 75, "it ends where the mouse was let go: {seen:?}");
}

#[test]
fn holding_the_timers_transparency_button_and_moving_changes_it() {
    let (timer, window, fades) = timer_window();
    timer.set_transparency(30);
    // Idle card: play, transparency, smaller, put away, close.
    drag(&window, &[(179.0, 28.0), (191.0, 28.0), (219.0, 28.0)]);
    assert_eq!(fades.borrow().last(), Some(&(50, true)), "2 pixels are 1 percent");
    assert!(!timer.get_slider_open(), "moving is not a click");
    drag(&window, &[(179.0, 28.0)]);
    assert!(timer.get_slider_open(), "a click still opens the slider");
}

#[test]
fn the_lists_transparency_button_and_slider_can_be_dragged() {
    let window = headless(300, 200);
    let list = PinnedWindow::new().unwrap();
    let fades = Fades::default();
    let (seen, weak) = (fades.clone(), list.as_weak());
    list.on_fade(move |value, last| {
        weak.unwrap().set_transparency(value);
        seen.borrow_mut().push((value, last));
    });
    list.set_transparency(20);
    list.show().unwrap();
    drag(&window, &[(219.0, 22.0), (229.0, 22.0), (259.0, 22.0)]);
    assert_eq!(fades.borrow().last(), Some(&(40, true)));
    fades.borrow_mut().clear();
    drag(&window, &[(219.0, 22.0)]);
    drag(&window, &[(115.0, 52.0), (150.0, 52.0), (240.0, 52.0)]);
    let seen = fades.borrow();
    assert!(seen.len() >= 4 && seen.last().unwrap().0 >= 75, "{seen:?}");
}

#[test]
fn a_click_beside_the_form_closes_it() {
    let screen = Screen::open(0, 1);
    let closed = Rc::new(RefCell::new(0));
    let count = closed.clone();
    let weak = screen.main.as_weak();
    Form::get(&screen.main).on_cancel(move || {
        *count.borrow_mut() += 1;
        weak.unwrap().invoke_close_form();
    });
    Form::get(&screen.main).set_kind(FormKind::Wish);
    screen.main.invoke_open_form();
    screen.draw();
    drag(&screen.window, &[(500.0, 290.0)]);
    assert_eq!(*closed.borrow(), 0, "a click on an empty part of the form keeps it open");
    drag(&screen.window, &[(500.0, 350.0), (600.0, 350.0), (900.0, 350.0)]);
    assert_eq!(*closed.borrow(), 0, "selecting text and letting go outside keeps it open");
    drag(&screen.window, &[(100.0, 600.0)]);
    assert_eq!(*closed.borrow(), 1);
}

/// The Notes page with one note that is saved into the row, as the app does it.
fn note_page(title: &str, text: &str) -> (Screen, Rc<VecModel<NoteRow>>) {
    let screen = Screen::open(6, 0);
    let rows = Rc::new(VecModel::from(vec![NoteRow { id: 1, title: title.into(), text: text.into(), at: "Today, 09:00".into() }]));
    Data::get(&screen.main).set_notes(rows.clone().into());
    let save = |rows: &VecModel<NoteRow>, title: &str, text: &str| {
        rows.set_row_data(0, NoteRow { title: title.into(), text: text.into(), ..rows.row_data(0).unwrap() });
    };
    let all = rows.clone();
    Act::get(&screen.main).on_note_typed(move |_, title, text, cursor| {
        // Every key replaces the row, as in the app.
        let split = notes::split_title(&title, &text, cursor.max(0) as usize);
        let at = split.as_ref().map_or(-1, |s| s.2 as i32);
        let (title, text, _) = split.unwrap_or((title.into(), text.into(), 0));
        save(&all, &title, &text);
        at
    });
    let all = rows.clone();
    Act::get(&screen.main).on_note_joined(move |_, title, text| {
        let (title, text, at) = notes::join_title(&title, &text);
        save(&all, &title, &text);
        at as i32
    });
    Data::get(&screen.main).set_fresh_note(1);
    screen.draw();
    std::thread::sleep(std::time::Duration::from_millis(5));
    screen.draw();
    (screen, rows)
}

fn type_text(screen: &Screen, text: &str) {
    for letter in text.chars() {
        screen.press(letter);
    }
}

fn note(rows: &VecModel<NoteRow>) -> (String, String) {
    let row = rows.row_data(0).unwrap();
    (row.title.into(), row.text.into())
}

#[test]
fn a_new_note_takes_the_first_line_as_its_title() {
    let (screen, rows) = note_page("", "");
    type_text(&screen, "Shop");
    screen.press(Key::Return);
    type_text(&screen, "oats");
    screen.press(Key::Return);
    type_text(&screen, "tea");
    assert_eq!(note(&rows), ("Shop".into(), "oats\ntea".into()));
}

#[test]
fn enter_and_backspace_split_and_join_the_title() {
    let (screen, rows) = note_page("Shoplist", "oats");
    screen.press(Key::Home);
    (0..4).for_each(|_| screen.press(Key::RightArrow));
    screen.press(Key::Return);
    assert_eq!(note(&rows), ("Shop".into(), "list\noats".into()));
    screen.press(Key::Backspace);
    assert_eq!(note(&rows), ("Shoplist".into(), "oats".into()));
    type_text(&screen, "-");
    assert_eq!(note(&rows).0, "Shop-list", "the cursor stays where the lines met");
}

#[test]
fn arrow_keys_move_between_title_and_text() {
    let (screen, rows) = note_page("A", "b");
    screen.press(Key::DownArrow);
    type_text(&screen, "x");
    screen.press(Key::UpArrow);
    screen.press(Key::End);
    type_text(&screen, "y");
    assert_eq!(note(&rows), ("Ay".into(), "xb".into()));
}

#[test]
fn copying_a_note_puts_title_and_text_on_the_clipboard() {
    struct Clip(Rc<MinimalSoftwareWindow>, Rc<RefCell<String>>);
    impl Platform for Clip {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
            Ok(self.0.clone())
        }
        fn set_clipboard_text(&self, text: &str, clipboard: slint::platform::Clipboard) {
            if clipboard == slint::platform::Clipboard::DefaultClipboard {
                self.1.replace(text.into());
            }
        }
    }
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    let copied = Rc::new(RefCell::new(String::new()));
    slint::platform::set_platform(Box::new(Clip(window.clone(), copied.clone()))).unwrap();
    window.set_size(PhysicalSize::new(270, 190));
    let note = NoteWindow::new().unwrap();
    note.set_note_title("Shop".into());
    note.set_note_text("oats\ntea".into());
    note.show().unwrap();
    slint::platform::update_timers_and_animations();
    // Copy, transparency, put away, close, from the right: 6 px, then 28 px each.
    drag(&window, &[(167.0, 17.0)]);
    assert_eq!(*copied.borrow(), "Shop\noats\ntea");
    assert_eq!((note.get_note_title().as_str(), note.get_note_text().as_str()), ("Shop", "oats\ntea"));
}

#[test]
fn undo_is_offered_only_with_its_message() {
    let screen = Screen::open(6, 0);
    let undone = Rc::new(RefCell::new(0));
    let count = undone.clone();
    Act::get(&screen.main).on_undo(move || *count.borrow_mut() += 1);
    let data = Data::get(&screen.main);
    data.set_message("Note deleted".into());
    screen.draw();
    let click = |from: usize, to: usize| {
        undone.replace(0);
        (from..to).step_by(6).for_each(|x| drag(&screen.window, &[(x as f32, 660.0)]));
        *undone.borrow()
    };
    assert_eq!(click(380, 620), 0);
    data.set_answer("Undo".into());
    screen.draw();
    assert_eq!(click(380, 530), 0, "the words stay free");
    assert!(click(530, 620) > 0, "the button is behind them");
}

#[test]
fn start_needs_no_choice_and_the_buttons_follow_the_timer() {
    let screen = Screen::open(5, 0);
    let data = Data::get(&screen.main);
    data.set_rest(5);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let act = Act::get(&screen.main);
    let note = |name: &'static str| {
        let calls = calls.clone();
        move || calls.borrow_mut().push(name)
    };
    act.on_play_pause(note("play"));
    act.on_stop(note("stop"));
    act.on_reset(note("reset"));
    act.on_take_break(note("break"));
    // The large button in the ring, then the row of small ones below it.
    let clicks = |state| {
        data.set_timer(state);
        screen.draw();
        calls.borrow_mut().clear();
        for y in [261.0, 298.0] {
            (130..245).step_by(8).for_each(|x| drag(&screen.window, &[(x as f32, y)]));
        }
        let mut seen = calls.borrow().clone();
        seen.dedup();
        seen
    };
    assert_eq!(clicks(TimerState::Idle), ["play"]);
    assert_eq!(clicks(TimerState::Running), ["play", "reset"]);
    assert_eq!(clicks(TimerState::Offer), ["break", "stop"]);
    assert_eq!(clicks(TimerState::Break), ["stop"]);
    data.set_stopwatch(true);
    assert_eq!(clicks(TimerState::Paused), ["play", "reset", "stop"], "a stopwatch can be saved");
}

#[test]
fn the_times_open_below_the_ring_and_escape_closes_them() {
    let screen = Screen::open(5, 0);
    let data = Data::get(&screen.main);
    data.set_length(55);
    data.set_rest(5);
    let set = Rc::new(RefCell::new(Vec::new()));
    let seen = set.clone();
    Act::get(&screen.main).on_set_length(move |text| seen.borrow_mut().push(text.to_string()));
    let choices = || {
        // Opening takes a moment.
        std::thread::sleep(std::time::Duration::from_millis(170));
        screen.draw();
        set.borrow_mut().clear();
        // Up to the field for any other number.
        (150..262).step_by(6).for_each(|x| drag(&screen.window, &[(x as f32, 432.0)]));
        let mut seen = set.borrow().clone();
        seen.dedup();
        seen
    };
    assert!(choices().is_empty());
    drag(&screen.window, &[(185.0, 212.0)]);
    assert_eq!(choices(), ["25", "45", "55"], "a click on the clock opens them");
    screen.press(Key::Escape);
    assert!(choices().is_empty());
    drag(&screen.window, &[(230.0, 386.0)]);
    data.set_timer(TimerState::Running);
    assert!(choices().is_empty(), "the length is fixed while the clock runs");
}

#[test]
fn the_filled_ring_covers_the_empty_one() {
    let screen = Screen::open(5, 0);
    let empty = || {
        let pixels = screen.pixels.borrow();
        let rows = (150..392).flat_map(|y| y * WIDTH + 60..y * WIDTH + 310);
        rows.filter(|i| (pixels[*i].r, pixels[*i].g, pixels[*i].b) == (0xdb, 0xe5, 0xe5)).count()
    };
    let before = empty();
    assert!(before > 4000, "{before}");
    Data::get(&screen.main).set_ring(crate::view::ring(1.0).into());
    screen.draw();
    assert!(empty() * 20 < before, "{} of {before} left", empty());
}

#[test]
fn start_closes_the_times() {
    let screen = Screen::open(5, 0);
    let set = Rc::new(RefCell::new(0));
    let seen = set.clone();
    Act::get(&screen.main).on_set_length(move |_| *seen.borrow_mut() += 1);
    for start in [false, true] {
        drag(&screen.window, &[(185.0, 212.0)]);
        if start {
            drag(&screen.window, &[(185.0, 261.0)]);
        }
        std::thread::sleep(std::time::Duration::from_millis(170));
        screen.draw();
        set.replace(0);
        (150..262).step_by(6).for_each(|x| drag(&screen.window, &[(x as f32, 432.0)]));
        assert_eq!(*set.borrow() > 0, !start);
        // Closes them again, so that the next round starts the same way.
        if !start {
            screen.press(Key::Escape);
        }
    }
}

/// Every call about eye breaks, and those of the two timer kinds beside them.
fn eye_calls(screen: &Screen) -> Rc<RefCell<Vec<String>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let act = Act::get(&screen.main);
    let seen = calls.clone();
    act.on_set_eye_breaks(move |on| seen.borrow_mut().push(format!("eyes {on}")));
    let seen = calls.clone();
    act.on_set_stopwatch(move |on| seen.borrow_mut().push(format!("stopwatch {on}")));
    let seen = calls.clone();
    act.on_show_eye_break(move || seen.borrow_mut().push("preview".into()));
    calls
}

/// Clicks all over the space that the open times take, except on the field, and returns how often "Preview" was hit.
fn previews(screen: &Screen, calls: &RefCell<Vec<String>>) -> usize {
    std::thread::sleep(std::time::Duration::from_millis(170));
    screen.draw();
    calls.borrow_mut().clear();
    for y in (410..560).step_by(8) {
        drag(&screen.window, &[(310.0, y as f32)]);
    }
    calls.borrow().iter().filter(|c| *c == "preview").count()
}

#[test]
fn eye_breaks_stand_beside_the_timer_kinds() {
    let screen = Screen::open(5, 0);
    let (data, calls) = (Data::get(&screen.main), eye_calls(&screen));
    let click = |x: f32| {
        calls.borrow_mut().clear();
        drag(&screen.window, &[(x, 92.0)]);
        calls.borrow().join(",")
    };
    assert_eq!(click(280.0), "eyes true");
    assert_eq!((click(60.0), click(190.0)), ("stopwatch false".into(), "stopwatch true".into()));
    data.set_eye_breaks(true);
    data.set_timer(TimerState::Running);
    screen.draw();
    assert_eq!(click(280.0), "eyes false", "also while a session runs");
}

#[test]
fn eye_breaks_add_a_row_to_the_times_but_do_not_open_them() {
    let screen = Screen::open(5, 0);
    let (data, calls) = (Data::get(&screen.main), eye_calls(&screen));
    let typed = Rc::new(RefCell::new(String::new()));
    let seen = typed.clone();
    Act::get(&screen.main).on_set_eye_sentence(move |text| *seen.borrow_mut() = text.to_string());
    data.set_eye_breaks(true);
    assert_eq!(previews(&screen, &calls), 0, "switching on opens nothing");
    data.set_eye_breaks(false);
    drag(&screen.window, &[(230.0, 386.0)]);
    assert_eq!(previews(&screen, &calls), 0, "no row without eye breaks");
    data.set_eye_breaks(true);
    assert!(previews(&screen, &calls) > 0);
    drag(&screen.window, &[(100.0, 528.0)]);
    type_text(&screen, "Blink");
    assert_eq!(*typed.borrow(), "Blink");
    drag(&screen.window, &[(185.0, 261.0)]);
    assert_eq!(previews(&screen, &calls), 0, "start closes the times");
}

#[test]
fn the_times_fit_the_smallest_window() {
    let screen = Screen::open(5, 0);
    let (data, calls) = (Data::get(&screen.main), eye_calls(&screen));
    data.set_eye_breaks(true);
    sessions(&screen, &[8, 7, 6, 5, 4, 3, 2, 1]);
    screen.window.set_size(PhysicalSize::new(900, 600));
    screen.draw();
    let deleted = Rc::new(Cell::new(0));
    let seen = deleted.clone();
    Act::get(&screen.main).on_delete_session(move |_| seen.set(seen.get() + 1));
    let toggle = || {
        drag(&screen.window, &[(230.0, 346.0)]);
        std::thread::sleep(std::time::Duration::from_millis(170));
        screen.draw();
    };
    let clicks = |x: f32| {
        calls.borrow_mut().clear();
        deleted.set(0);
        // The white area ends at 541.
        (370..541).step_by(6).for_each(|y| drag(&screen.window, &[(x, y as f32)]));
        (calls.borrow().iter().filter(|c| *c == "preview").count(), deleted.get())
    };
    toggle();
    let (preview, sessions) = clicks(313.0);
    assert!(preview > 1, "all of it can be reached: {preview}");
    assert_eq!(sessions, 0, "the sessions give their place");
    toggle();
    let (preview, sessions) = clicks(313.0);
    assert!(preview == 0 && sessions > 0);
}

fn sessions(screen: &Screen, ids: &[i32]) -> Rc<VecModel<SessionRow>> {
    let rows = Rc::new(VecModel::from_iter(ids.iter().map(|id| session(*id))));
    Data::get(&screen.main).set_sessions(rows.clone().into());
    screen.draw();
    rows
}

fn session(id: i32) -> SessionRow {
    SessionRow { id, at: "12:05".into(), minutes: "25 min".into(), ..Default::default() }
}

#[test]
fn a_session_can_be_deleted_unless_the_clock_runs_on_it() {
    let screen = Screen::open(5, 0);
    let rows = sessions(&screen, &[8, 7]);
    let deleted = Rc::new(RefCell::new(Vec::new()));
    let seen = deleted.clone();
    Act::get(&screen.main).on_delete_session(move |id| seen.borrow_mut().push(id));
    rows.set_row_data(0, SessionRow { running: true, ..session(8) });
    screen.draw();
    drag(&screen.window, &[(313.0, 455.0)]);
    drag(&screen.window, &[(313.0, 492.0)]);
    assert_eq!(*deleted.borrow(), [7]);
}

#[test]
fn a_note_on_a_session_keeps_the_keyboard_when_the_next_one_begins() {
    let screen = Screen::open(5, 0);
    let rows = sessions(&screen, &[7, 6]);
    let saved = Rc::new(RefCell::new(None));
    let seen = saved.clone();
    Act::get(&screen.main).on_session_note(move |id, text| {
        seen.replace(Some((id, text.to_string())));
    });
    drag(&screen.window, &[(283.0, 455.0)]);
    let wait = || {
        std::thread::sleep(std::time::Duration::from_millis(5));
        screen.draw();
    };
    wait();
    type_text(&screen, "ab");
    assert_eq!(*saved.borrow(), Some((7, "ab".into())));
    let noted = SessionRow { note: "ab".into(), ..session(7) };
    sync(&rows, vec![session(8), noted, session(6)]);
    wait();
    type_text(&screen, "c");
    assert_eq!(*saved.borrow(), Some((7, "abc".into())));
    let notes: Vec<_> = rows.iter().map(|row| row.note.to_string()).collect();
    assert_eq!(notes, ["", "abc", ""]);
}

#[test]
fn every_floating_window_can_be_put_away_and_closed() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let note = |name: &'static str| {
        let calls = calls.clone();
        move || calls.borrow_mut().push(name)
    };
    // The last two buttons of the top row.
    let click = |window: &MinimalSoftwareWindow, right: f32, y: f32| {
        calls.borrow_mut().clear();
        drag(window, &[(right - 28.0, y)]);
        drag(window, &[(right, y)]);
        calls.borrow().clone()
    };
    let (timer, window, _) = timer_window();
    timer.on_to_edge(note("away"));
    timer.on_put_out(note("close"));
    assert_eq!(click(&window, 263.0, 28.0), ["away", "close"]);
    timer.set_state(TimerState::Running);
    assert_eq!(click(&window, 263.0, 28.0), ["away", "close"]);
    timer.set_pill(true);
    window.set_size(PhysicalSize::new(270, 40));
    assert_eq!(click(&window, 249.0, 20.0), ["away", "close"]);
    timer.hide().unwrap();
}

#[test]
fn the_list_and_the_note_can_be_put_away_and_closed() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let note = |name: &'static str| {
        let calls = calls.clone();
        move || calls.borrow_mut().push(name)
    };
    let window = headless(300, 200);
    let list = PinnedWindow::new().unwrap();
    list.on_to_edge(note("away"));
    list.on_unpin(note("close"));
    list.show().unwrap();
    drag(&window, &[(247.0, 22.0)]);
    drag(&window, &[(275.0, 22.0)]);
    list.hide().unwrap();
    let paper = NoteWindow::new().unwrap();
    paper.on_to_edge(note("note away"));
    paper.on_unfloat(note("note closed"));
    paper.show().unwrap();
    window.set_size(PhysicalSize::new(270, 190));
    drag(&window, &[(225.0, 17.0)]);
    drag(&window, &[(251.0, 17.0)]);
    assert_eq!(*calls.borrow(), ["away", "close", "note away", "note closed"]);
}

#[test]
fn a_long_title_scrolls_with_the_cursor() {
    let (screen, rows) = note_page(&"A long line that was pasted without a break. ".repeat(12), "end");
    // The first note stands beside "New note": count the letters in the lower half of its card.
    let ink = || {
        let pixels = screen.pixels.borrow();
        let rows = (230..345).flat_map(|y| (330..620).map(move |x| y * WIDTH + x));
        rows.filter(|i| pixels[*i].r < 60).count()
    };
    assert!(ink() > 500, "the title goes on below its third line");
    let before = screen.pixels.borrow().clone();
    screen.press(Key::DownArrow);
    type_text(&screen, "x");
    assert_eq!(note(&rows).1, "end", "the title has more lines");
    (0..40).for_each(|_| screen.press(Key::DownArrow));
    type_text(&screen, "y");
    assert!(note(&rows).1.contains('y'));
    let same = screen.pixels.borrow().iter().zip(&before).filter(|(a, b)| a == b).count();
    assert!(before.len() - same > 1000, "the note scrolls to the text");
}

#[test]
fn a_click_on_the_line_brings_the_timer_back() {
    let window = headless(240, 7);
    let edge = EdgeWindow::new().unwrap();
    let clicks = Rc::new(RefCell::new(0));
    let count = clicks.clone();
    edge.on_open(move || *count.borrow_mut() += 1);
    edge.show().unwrap();
    // The pointer stops at the very top of the screen.
    drag(&window, &[(3.0, 0.0)]);
    drag(&window, &[(236.0, 6.0)]);
    assert_eq!(*clicks.borrow(), 2);
    for kind in [LineKind::Tasks, LineKind::Note] {
        edge.set_kind(kind);
        window.set_size(PhysicalSize::new(160, 7));
        drag(&window, &[(80.0, 0.0)]);
    }
    assert_eq!(*clicks.borrow(), 4);
}

#[test]
fn a_subject_can_be_opened_to_delete_it() {
    let screen = Screen::open(5, 0);
    let data = Data::get(&screen.main);
    let row = |key, title: &str| SubjectRow { key, title: title.into(), ..Default::default() };
    data.set_subjects(ModelRc::from(Rc::new(VecModel::from(vec![row(0, "All focus"), row(7, "Math")]))));
    // The app always fills these. An empty row keeps the page narrow.
    data.set_subject_bars(ModelRc::from(Rc::new(VecModel::from(vec![Bar::default(); 7]))));
    data.set_subject_figures(ModelRc::from(Rc::new(VecModel::from(vec![Figure::default(); 3]))));
    let opened = Rc::new(RefCell::new(BTreeSet::new()));
    let seen = opened.clone();
    Act::get(&screen.main).on_edit(move |kind, id| {
        assert_eq!(kind, FormKind::List);
        seen.borrow_mut().insert(id);
    });
    let click_right_side = || {
        for x in [880, 910, 940] {
            (60..700).step_by(8).for_each(|y| drag(&screen.window, &[(x as f32, y as f32)]));
        }
    };
    click_right_side();
    assert!(opened.borrow().is_empty(), "all focus time is no subject");
    data.set_subject(7);
    screen.draw();
    click_right_side();
    assert_eq!(*opened.borrow(), BTreeSet::from([7]));
}

#[test]
fn priority_picker_selects_all_four_with_quadrant_dots() {
    let screen = Screen::open(0, 0);
    let form = Form::get(&screen.main);
    form.set_kind(FormKind::Task);
    form.set_priority(3);
    form.set_heading("New task".into());
    form.set_save_text("Add".into());
    screen.main.invoke_open_form();
    screen.draw();
    let find_dot = |rgb: (u8, u8, u8), ys: std::ops::RangeInclusive<usize>| -> (usize, f32, f32) {
        let pixels = screen.pixels.borrow();
        let (mut count, mut sx, mut sy) = (0usize, 0usize, 0usize);
        for y in ys {
            for x in 280..720 {
                let p = pixels[y * WIDTH + x];
                if p.r.abs_diff(rgb.0) <= 2 && p.g.abs_diff(rgb.1) <= 2 && p.b.abs_diff(rgb.2) <= 2 {
                    count += 1;
                    sx += x;
                    sy += y;
                }
            }
        }
        if count == 0 { (0, 0.0, 0.0) } else { (count, sx as f32 / count as f32, sy as f32 / count as f32) }
    };
    let (c1, q1_x, q1_y) = find_dot((0xcf, 0x3d, 0x3d), 100..=600);
    let (c2, _q2_x, q2_y) = find_dot((0xb2, 0x73, 0x00), 100..=600);
    let (c3, q3_x, q3_y) = find_dot((0x3a, 0x6b, 0xd0), 100..=600);
    assert!(c1 > 20 && c2 > 20 && c3 > 20, "dots visible: {c1}, {c2}, {c3}");
    assert!((q1_y - q2_y).abs() <= 2.0, "q1 ({q1_y}) and q2 ({q2_y}) share the top row");
    assert!(q3_y > q1_y + 20.0, "q3 ({q3_y}) sits on the second row below q1 ({q1_y})");
    let (_, q2_x, q2_y) = find_dot((0xb2, 0x73, 0x00), 100..=600);

    drag(&screen.window, &[(q1_x + 15.0, q1_y)]);
    screen.draw();
    assert_eq!(form.get_priority(), 0);
    assert_eq!(find_dot((0xcf, 0x3d, 0x3d), 100..=600).0, 0, "selected dot turns white");

    drag(&screen.window, &[(q2_x + 15.0, q2_y)]);
    screen.draw();
    assert_eq!(form.get_priority(), 1);

    drag(&screen.window, &[(q3_x + 15.0, q3_y)]);
    screen.draw();
    assert_eq!(form.get_priority(), 2);

    let y_lo = (q3_y as usize).saturating_sub(6);
    let y_hi = q3_y as usize + 6;
    let (c4, q4_x, q4_y) = find_dot((0x7f, 0x8c, 0x8e), y_lo..=y_hi);
    assert!(c4 > 20, "q4 dot visible on row 2: {c4}");
    drag(&screen.window, &[(q4_x + 15.0, q4_y)]);
    screen.draw();
    assert_eq!(form.get_priority(), 3);
}

#[test]
fn done_list_shows_truncation_note_at_limit() {
    let screen = Screen::open(1, 2);
    let data = Data::get(&screen.main);
    data.set_list(-2);
    data.set_list_title("Done".into());
    screen.draw();
    let header_ink = || -> usize {
        let pixels = screen.pixels.borrow();
        let white = Rgb8Pixel::new(255, 255, 255);
        (72..106).map(|y| pixels[y * WIDTH + 650..y * WIDTH + 960].iter().filter(|p| **p != white).count()).sum()
    };
    assert_eq!(header_ink(), 0);
    let row = |id| TaskRow { id, title: format!("Task {id}").into(), quadrant: 1, ..Default::default() };
    data.set_tasks(ModelRc::from(Rc::new(VecModel::from_iter((1..=500).map(row)))));
    screen.draw();
    assert!(header_ink() > 40, "expected truncation note in Panel header");
}

type Seen<T> = Rc<RefCell<Vec<T>>>;

/// Clicks everywhere on the right of the open page, at this size of the window.
fn click_all_over(screen: &Screen, width: u32, height: u32) {
    screen.window.set_size(PhysicalSize::new(width, height));
    screen.draw();
    for y in (60..height - 20).step_by(9) {
        for x in (width / 2..width - 20).step_by(18) {
            drag(&screen.window, &[(x as f32, y as f32)]);
        }
    }
}

/// Notes down what a switch or button of Settings reports, each answer once.
macro_rules! seen {
    ($screen:expr, $event:ident $(, $arg:ident)?) => {{
        let seen = Seen::default();
        let list = seen.clone();
        Act::get(&$screen.main).$event(move |$($arg)?| {
            #[allow(unused_mut, unused_assignments)]
            let mut value = Default::default();
            $(value = $arg.into();)?
            if list.borrow().last() != Some(&value) {
                list.borrow_mut().push(value);
            }
        });
        seen
    }};
}

#[test]
fn every_tab_stays_where_it_was_and_settings_is_at_the_right_end() {
    let screen = Screen::open(4, 0);
    let tabs: Seen<i32> = seen!(screen, on_tab, key);
    // As in tools/measure.ps1.
    for x in [40, 118, 186, 253, 332, 411, 481, 557, 950] {
        drag(&screen.window, &[(x as f32, 24.0)]);
    }
    assert_eq!(*tabs.borrow(), [4, 0, 1, 5, 2, 3, 8, 6, 7]);
}

#[test]
fn the_general_switches_report_the_opposite_state() {
    let screen = Screen::open(7, 0);
    Data::get(&screen.main).set_sound(true);
    let start: Seen<bool> = seen!(screen, on_set_autostart, on);
    let sound: Seen<bool> = seen!(screen, on_set_sound, on);
    click_all_over(&screen, 900, 600);
    assert_eq!((start.borrow().as_slice(), sound.borrow().as_slice()), ([true].as_slice(), [false].as_slice()));
}

#[test]
fn the_licence_row_needs_its_file() {
    let screen = Screen::open(7, 0);
    Data::get(&screen.main).set_settings_part(3);
    let source: Seen<()> = seen!(screen, on_open_source);
    let licences: Seen<()> = seen!(screen, on_open_licences);
    click_all_over(&screen, 900, 600);
    assert_eq!((source.borrow().len(), licences.borrow().len()), (1, 0));
    Data::get(&screen.main).set_licences(true);
    click_all_over(&screen, 900, 600);
    assert_eq!(licences.borrow().len(), 1);
}

#[test]
fn the_parts_of_settings_open_from_the_list() {
    let screen = Screen::open(7, 0);
    let data = Data::get(&screen.main);
    let mut parts = vec![data.get_settings_part()];
    for y in (70..400).step_by(6) {
        drag(&screen.window, &[(100.0, y as f32)]);
        parts.push(data.get_settings_part());
    }
    parts.dedup();
    assert_eq!(parts, [0, 1, 2, 3]);
}

/// Settings with the shortcut on. What the page asks for, it gets: `waits` is also shown.
fn shortcut_page(on: bool) -> (Screen, Seen<bool>, Seen<()>, (f32, f32)) {
    let screen = Screen::open(7, 0);
    let data = Data::get(&screen.main);
    data.set_quick_on(on);
    data.set_quick_keys("Ctrl+Shift+Space".into());
    data.set_quick_words("Add a task from any app. Click the keys to change them.".into());
    let (waits, keys) = (Seen::default(), Seen::default());
    let (seen, weak) = (waits.clone(), screen.main.as_weak());
    Act::get(&screen.main).on_wait_for_keys(move |on| {
        seen.borrow_mut().push(on);
        Data::get(&weak.unwrap()).set_quick_waiting(on);
    });
    let seen = keys.clone();
    Act::get(&screen.main).on_keys_pressed(move || seen.borrow_mut().push(()));
    screen.draw();
    // Left of the switch, in the second row.
    (screen, waits, keys, (840.0, 200.0))
}

#[test]
fn the_keyboard_starts_the_waiting_for_keys_and_tab_ends_it() {
    let (screen, waits, keys, _) = shortcut_page(true);
    for _ in 0..30 {
        screen.press(Key::Tab);
        // Enter on a tab or a part would leave the page, so only the button is tried: it is the one after "About".
        if waits.borrow().is_empty() && Data::get(&screen.main).get_settings_part() == 0 {
            screen.press(" ");
            Data::get(&screen.main).set_settings_part(0);
        }
    }
    assert_eq!(*waits.borrow(), [true, false], "Tab ends the waiting");
    assert!(keys.borrow().is_empty());
}

#[test]
fn the_keys_button_works_with_the_mouse() {
    let (screen, waits, keys, button) = shortcut_page(true);
    drag(&screen.window, &[button]);
    screen.draw();
    screen.press("a");
    assert_eq!((waits.borrow().as_slice(), keys.borrow().len()), ([true].as_slice(), 1));
    screen.press(Key::Escape);
    assert_eq!(*waits.borrow(), [true, false]);
    // Empty space, the switch in the first row, and another tab.
    for elsewhere in [(600.0, 600.0), (950.0, 137.0), (118.0, 24.0)] {
        waits.borrow_mut().clear();
        drag(&screen.window, &[button]);
        screen.draw();
        drag(&screen.window, &[elsewhere]);
        screen.draw();
        assert_eq!(*waits.borrow(), [true, false], "{elsewhere:?}");
    }
}

#[test]
fn while_waiting_space_is_a_key_and_a_held_key_or_shift_is_not() {
    let (screen, waits, keys, button) = shortcut_page(true);
    drag(&screen.window, &[button]);
    screen.draw();
    for text in [Key::Return.into(), slint::SharedString::from(" ")] {
        screen.window.dispatch_event(WindowEvent::KeyPressRepeated { text });
    }
    for held in [Key::Shift, Key::Control, Key::Alt] {
        screen.press(held);
    }
    assert!(keys.borrow().is_empty());
    screen.press(" ");
    assert_eq!((waits.borrow().as_slice(), keys.borrow().len()), ([true].as_slice(), 1));
}

#[test]
fn the_keys_cannot_be_changed_while_off() {
    let (screen, waits, _, button) = shortcut_page(false);
    let on: Seen<bool> = seen!(screen, on_set_quick_on, on);
    drag(&screen.window, &[button]);
    click_all_over(&screen, 1000, 700);
    assert!(waits.borrow().is_empty());
    assert_eq!(*on.borrow(), [true]);
}

#[test]
fn going_back_asks_first() {
    let screen = Screen::open(7, 0);
    let data = Data::get(&screen.main);
    data.set_settings_part(1);
    let copy = |day: &str| CopyRow { day: day.into(), text: day.into() };
    data.set_copies(ModelRc::new(VecModel::from(vec![copy("2027-02-11"), copy("2027-02-10")])));
    let days: Seen<String> = seen!(screen, on_go_back, day);
    let click = |x, y| {
        drag(&screen.window, &[(x, y)]);
        screen.draw();
    };
    let (choose, second, go, cancel) = ((930.0, 263.0), (400.0, 197.0), (280.0, 280.0), (365.0, 280.0));
    screen.draw();
    click(choose.0, choose.1);
    click(go.0, go.1);
    assert!(days.borrow().is_empty(), "no day is chosen yet");
    click(second.0, second.1);
    assert!(days.borrow().is_empty(), "choosing only asks");
    click(cancel.0, cancel.1);
    click(go.0, go.1);
    assert!(days.borrow().is_empty(), "cancelled");
    click(choose.0, choose.1);
    click(second.0, second.1);
    click(go.0, go.1);
    assert_eq!(*days.borrow(), ["2027-02-10"]);
}

#[test]
fn the_data_part_opens_the_folder_and_copies_but_cannot_go_back_without_copies() {
    let screen = Screen::open(7, 0);
    Data::get(&screen.main).set_settings_part(1);
    let days: Seen<String> = seen!(screen, on_go_back, day);
    let folder: Seen<()> = seen!(screen, on_open_folder);
    let copied: Seen<()> = seen!(screen, on_copy_now);
    click_all_over(&screen, 900, 600);
    assert_eq!((folder.borrow().len(), copied.borrow().len(), days.borrow().len()), (1, 1, 0));
}

#[test]
fn the_data_part_names_the_backup_from_before_an_upgrade() {
    let screen = Screen::open(7, 0);
    let data = Data::get(&screen.main);
    data.set_settings_part(1);
    let picture = |name: &str| {
        data.set_upgrade_copy(name.into());
        screen.draw();
        screen.pixels.borrow().clone()
    };
    let (none, one, other) = (picture(""), picture("tasksteady-version-4-2027-02-11.db"), picture("tasksteady-version-5-2027-02-11.db"));
    assert!(none != one, "a row appears");
    assert!(one != other, "and it shows the name");
}

#[test]
fn home_asks_about_updates_until_it_is_answered() {
    let screen = Screen::open(4, 0);
    let answers: Seen<bool> = seen!(screen, on_set_update_check, on);
    click_all_over(&screen, 900, 600);
    assert!(answers.borrow().is_empty(), "already answered");
    Data::get(&screen.main).set_update_ask(true);
    click_all_over(&screen, 900, 600);
    assert!(answers.borrow().starts_with(&[true, false]), "Yes, and No on its right");
}

#[test]
fn a_waiting_version_shows_a_dot_and_two_buttons() {
    let screen = Screen::open(7, 0);
    let data = Data::get(&screen.main);
    data.set_settings_part(2);
    let check: Seen<()> = seen!(screen, on_check_now);
    let download: Seen<()> = seen!(screen, on_download);
    let news: Seen<()> = seen!(screen, on_what_is_new);
    let clicks = || {
        // The two buttons are on the left, below the rows.
        for x in (260..480).step_by(20) {
            (180..330).step_by(9).for_each(|y| drag(&screen.window, &[(x as f32, y as f32)]));
        }
        click_all_over(&screen, 1000, 700);
        (check.take().len(), download.take().len(), news.take().len())
    };
    // Right above the end of the name.
    let dot = || screen.petrol((976, 6, 10, 14));
    assert_eq!(clicks(), (1, 0, 0));
    screen.point_at(5.0, 695.0);
    assert_eq!(dot(), 0);
    data.set_update_new("1.3.0".into());
    assert_eq!(clicks(), (1, 1, 1));
    screen.point_at(5.0, 695.0);
    assert!(dot() > 30);
}

#[test]
fn settings_fits_the_smallest_window() {
    let screen = Screen::open(7, 0);
    let data = Data::get(&screen.main);
    data.set_settings_part(1);
    let copy = |d| CopyRow { day: format!("2027-02-{d}").into(), text: format!("{d} September 2026, 08:12").into() };
    data.set_copies(ModelRc::new(VecModel::from_iter((10..17).map(copy))));
    data.set_update_new("1.3.0".into());
    data.set_update_text("Could not check for updates. Check your connection and try again.".into());
    let days: Seen<String> = seen!(screen, on_go_back, day);
    let news: Seen<()> = seen!(screen, on_what_is_new);
    screen.window.set_size(PhysicalSize::new(900, 600));
    screen.draw();
    // "Choose a day", the last of seven days, then down the left side to "Restore".
    for (x, y) in [(830.0, 263.0), (400.0, 367.0)] {
        drag(&screen.window, &[(x, y)]);
        screen.draw();
    }
    // A third line of the explanation would reach down to the buttons, which begin at 434.
    let row = |y: usize| screen.pixels.borrow()[y * WIDTH + 240..y * WIDTH + 870].to_vec();
    assert!((425..433).all(|y| row(y).iter().all(|p| *p == Rgb8Pixel::new(255, 255, 255))));
    (430..570).step_by(8).for_each(|y| drag(&screen.window, &[(280.0, y as f32)]));
    assert_eq!(*days.borrow(), ["2027-02-16"]);
    data.set_settings_part(2);
    screen.draw();
    (200..570).step_by(8).for_each(|y| drag(&screen.window, &[(380.0, y as f32)]));
    assert_eq!(news.borrow().len(), 1);
}

#[test]
fn the_option_under_the_mouse_is_the_marked_one() {
    let screen = Screen::open(5, 0);
    let names = ["No subject", "Math", "Physics", "History"].map(Into::into);
    Data::get(&screen.main).set_focus_on(ModelRc::new(VecModel::from_iter(names)));
    let chosen: Seen<i32> = seen!(screen, on_choose, index);
    screen.draw();
    drag(&screen.window, &[(115.0, 386.0)]);
    screen.draw();
    screen.point_at(115.0, 483.0);
    slint::platform::update_timers_and_animations();
    screen.press(Key::Return);
    assert_eq!(*chosen.borrow(), [2]);
}

#[test]
fn home_names_the_tasks_that_are_due() {
    let (app, screen) = app_screen("home-due", 4, |_| ());
    let words = || Data::get(&screen.main).get_plan_words().to_string();
    assert_eq!(words(), "Nothing planned yet.");
    for (i, text) in ["1 task is due.", "2 tasks are due."].into_iter().enumerate() {
        let due = Some(app.day.get());
        let task = TaskInput { title: format!("Task {i}"), quadrant: 2, list_id: None, due, goal_id: None };
        tasks::add(&app.db, &task).unwrap();
        app.refresh();
        assert_eq!(words(), text);
    }
}

/// The whole app with its main window on this tab, and with what `fill` stores.
fn app_screen(name: &str, tab: i32, fill: impl Fn(&Db)) -> (Rc<App>, Screen) {
    let dir = std::env::temp_dir().join(format!("tasksteady-app-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("tasksteady.db");
    let db = db::open(&path, crate::app::today() - chrono::Days::new(1)).unwrap();
    settings::set_flag(&db, "quick_add_on", false).unwrap();
    fill(&db);
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).unwrap();
    let app = App::start(db, path).unwrap();
    app.place.tab.set(tab);
    app.open_main();
    let main = app.main.borrow().as_ref().unwrap().window.clone_strong();
    window.set_size(PhysicalSize::new(WIDTH as u32, 700));
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let screen = Screen { main, window, pixels: RefCell::new(vec![Rgb8Pixel::default(); WIDTH * 700]) };
    screen.draw();
    screen.draw();
    (app, screen)
}

fn new_task(db: &Db, title: &str, goal_id: Option<i64>, star: bool) -> i64 {
    let id = tasks::add(db, &TaskInput { title: title.into(), quadrant: 2, list_id: None, due: None, goal_id }).unwrap();
    tasks::set_star(db, id, star).unwrap();
    id
}

fn new_goal(db: &Db, title: &str) -> i64 {
    goals::add(db, title, tasksteady::day::Quarter::of(crate::app::today()), None).unwrap()
}

fn planned(app: &App) -> Vec<String> {
    tasks::starred(&app.db, app.day.get()).unwrap().into_iter().map(|t| t.title).collect()
}

#[test]
fn tab_reaches_every_row_of_today() {
    let (_app, screen) = app_screen("today-tab", 0, |db| {
        let goal = new_goal(db, "Run a half marathon");
        (1..=20).for_each(|i| _ = new_task(db, &format!("Task {i}"), (i == 20).then_some(goal), true));
    });
    let seen = Rc::new(RefCell::new(BTreeSet::new()));
    let found = seen.clone();
    Act::get(&screen.main).on_edit(move |kind, id| _ = found.borrow_mut().insert((kind as i32, id)));
    for _ in 0..110 {
        screen.press(Key::Tab);
        // Only names, so that nothing is ticked, moved or started.
        let before = seen.borrow().len();
        if before < 21 {
            Act::get(&screen.main).on_finish_task(|_, _| ());
            Act::get(&screen.main).on_star(|_, _| ());
            Act::get(&screen.main).on_focus_task(|_| ());
            Act::get(&screen.main).on_tab(|_| ());
            Act::get(&screen.main).on_pin(|_| ());
            Act::get(&screen.main).on_suggest(|_, _| ());
            Act::get(&screen.main).on_add(|_, _| ());
            screen.press(Key::Return);
        }
    }
    assert_eq!(seen.borrow().len(), 21, "20 tasks and the goal of the last one");
}

/// Gives a timer of the page the time to run.
fn settle(screen: &Screen) {
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        screen.draw();
    }
}

#[test]
fn the_chooser_stays_open_after_a_pick() {
    let (app, screen) = app_screen("today-choose", 0, |db| (1..=3).for_each(|i| _ = new_task(db, &format!("Task {i}"), None, false)));
    let choosing = || Data::get(&screen.main).get_choosing();
    Act::get(&screen.main).invoke_suggest(true, true);
    settle(&screen);
    for picked in 1..=3 {
        screen.press(Key::Return);
        settle(&screen);
        assert_eq!((planned(&app).len(), choosing()), (picked, true), "Enter adds the next one");
    }
    assert!(Data::get(&screen.main).get_today_rows().iter().any(|r| r.kind == TodayKind::Nothing));
    screen.press(Key::Escape);
    settle(&screen);
    assert!(!choosing(), "Escape closes the suggestions");
    screen.press(Key::Return);
    assert!(choosing(), "the keyboard is on the button that opens them");
    Act::get(&screen.main).invoke_tab(1);
    Act::get(&screen.main).invoke_tab(0);
    assert!(!choosing(), "another page closes them too");
}

#[test]
fn escape_closes_a_chooser_that_was_opened_with_the_mouse() {
    let (_app, screen) = app_screen("today-escape", 0, |db| _ = new_task(db, "Task 1", None, false));
    let choosing = || Data::get(&screen.main).get_choosing();
    drag(&screen.window, &[(200.0, 171.0)]);
    settle(&screen);
    assert!(choosing(), "the click opens them");
    screen.press(Key::Escape);
    assert!(!choosing());
}

#[test]
fn the_keyboard_stays_on_today_when_the_last_due_row_leaves() {
    let (app, screen) = app_screen("today-due", 0, |db| {
        let due = Some(crate::app::today());
        tasks::add(db, &TaskInput { title: "Pay rent".into(), quadrant: 2, list_id: None, due, goal_id: None }).unwrap();
    });
    let moved = || tasks::get(&app.db, 1).unwrap().unwrap().due != Some(app.day.get());
    // From the button above: checkbox, name, "Tomorrow".
    Act::get(&screen.main).invoke_suggest(false, true);
    settle(&screen);
    (0..3).for_each(|_| screen.press(Key::Tab));
    screen.press(Key::Return);
    settle(&screen);
    assert!(moved());
    screen.press(Key::Return);
    assert!(Data::get(&screen.main).get_choosing(), "the keyboard is on the button above");
}

#[test]
fn a_newer_edit_of_the_date_ends_its_undo() {
    let (app, screen) = app_screen("today-newer", 0, |db| _ = new_task(db, "Pay rent", None, true));
    let form = Form::get(&screen.main);
    app.move_to_tomorrow(1);
    Act::get(&screen.main).invoke_edit(FormKind::Task, 1);
    form.set_has_due(false);
    form.invoke_save();
    assert!(app.gone.borrow().is_none());
    app.move_to_tomorrow(1);
    Act::get(&screen.main).invoke_add(FormKind::Task, 0);
    form.set_name("Another".into());
    form.invoke_save();
    assert!(app.gone.borrow().is_some(), "another task leaves the offer open");
}

#[test]
fn a_new_task_from_the_chooser_is_for_today() {
    let (app, screen) = app_screen("today-new", 0, |_| ());
    let form = Form::get(&screen.main);
    let act = Act::get(&screen.main);
    act.invoke_new_today();
    form.invoke_cancel();
    act.invoke_add(FormKind::Task, 0);
    form.set_name("Water the plants".into());
    form.invoke_save();
    assert!(planned(&app).is_empty(), "an ordinary task after a canceled one");
    act.invoke_new_today();
    form.set_name("Call the dentist".into());
    form.invoke_save();
    assert_eq!(planned(&app), ["Call the dentist"]);
}

/// Where a colour begins and ends from left to right: x and the middle y of each.
fn ends(screen: &Screen, colour: (u8, u8, u8), xs: std::ops::Range<usize>) -> Option<[(usize, f32); 2]> {
    let pixels = screen.pixels.borrow();
    let near = |p: Rgb8Pixel| p.r.abs_diff(colour.0) < 12 && p.g.abs_diff(colour.1) < 12 && p.b.abs_diff(colour.2) < 12;
    let mut found = xs.filter_map(|x| {
        let ys: Vec<usize> = (60..690).filter(|y| near(pixels[y * WIDTH + x])).collect();
        (!ys.is_empty()).then(|| (x, ys.iter().sum::<usize>() as f32 / ys.len() as f32))
    });
    let first = found.next()?;
    Some([first, found.next_back().unwrap_or(first)])
}

#[test]
fn a_line_is_drawn_from_row_to_goal() {
    let (_app, screen) = app_screen("today-line", 0, |db| {
        let goal = new_goal(db, "Run a half marathon");
        (1..=11).for_each(|i| _ = new_task(db, &format!("Task {i}"), None, true));
        new_task(db, "Buy running shoes", Some(goal), true);
        new_task(db, "Sign up", Some(goal), true);
    });
    let lines: Vec<_> = Data::get(&screen.main).get_today_lines().iter().collect();
    assert_eq!(lines.len(), 2);
    let pale = (171, 178, 227);
    let full = (0x2e, 0x40, 0xb9);
    // Only the space between the rows and the goals.
    let space = 592..668;
    let check = |place: &str| {
        let [left, right] = ends(&screen, pale, space.clone()).expect(place);
        assert!(right.0 - left.0 > 60, "{place}: {left:?} {right:?}");
        // Two lines leave their rows and meet at the goal.
        let middle = (lines[0].from + lines[1].from) / 2.0 - lines[0].to;
        assert!((left.1 - right.1 - middle).abs() < 3.0, "{place}: {left:?} {right:?} {middle}");
        right
    };
    let before = check("as opened");
    assert!(ends(&screen, full, space.clone()).is_none(), "nothing is done yet");
    screen.window.dispatch_event(WindowEvent::PointerScrolled { position: LogicalPosition::new(300.0, 400.0), delta_x: 0.0, delta_y: -60.0 });
    screen.draw();
    let after = check("scrolled");
    assert!((before.1 - after.1 - 60.0).abs() < 2.0, "{before:?} {after:?}");
}

#[test]
fn a_finished_row_has_its_whole_line_when_the_page_opens() {
    let (app, screen) = app_screen("today-done", 0, |db| {
        let id = new_task(db, "Buy running shoes", Some(new_goal(db, "Run a half marathon")), true);
        tasks::set_done(db, id, Some(crate::app::today())).unwrap();
    });
    assert_eq!(planned(&app).len(), 1);
    let [left, right] = ends(&screen, (0x2e, 0x40, 0xb9), 592..668).expect("the full colour");
    assert!(right.0 - left.0 > 60, "{left:?} {right:?}");
}

#[test]
fn a_line_moves_only_for_its_own_row() {
    let (app, screen) = app_screen("today-shift", 0, |db| {
        let (run, exam) = (new_goal(db, "Run a half marathon"), new_goal(db, "Pass the exam"));
        new_task(db, "Summarise chapter 3", Some(exam), false);
        let done = new_task(db, "Buy running shoes", Some(run), true);
        tasks::set_done(db, done, Some(crate::app::today())).unwrap();
    });
    tasks::set_star(&app.db, 1, true).unwrap();
    app.refresh();
    screen.draw();
    let lines: Vec<_> = Data::get(&screen.main).get_today_lines().iter().map(|l| (l.tint, l.done)).collect();
    assert_eq!(lines, [(1, false), (0, true)], "the open one pushes the finished one down");
    let full = |colour| ends(&screen, colour, 592..668).map_or(0, |[left, right]| right.0 - left.0);
    assert_eq!(full((0xd5, 0x7a, 0x16)), 0, "the open one is not shown as done");
    assert!(full((0x2e, 0x40, 0xb9)) > 60, "and the finished one not as just ticked");
}

#[test]
fn today_fits_the_smallest_window() {
    let long = "Write the very long report about everything that happened ".repeat(4);
    let (app, screen) = app_screen("today-small", 0, |db| _ = new_task(db, &long, Some(new_goal(db, &long)), true));
    screen.window.set_size(PhysicalSize::new(900, 600));
    screen.draw();
    let edited: Seen<i32> = Seen::default();
    let seen = edited.clone();
    Act::get(&screen.main).on_edit(move |kind, _| seen.borrow_mut().push(kind as i32));
    drag(&screen.window, &[(845.0, 171.0)]);
    assert_eq!(edited.take(), [FormKind::Goal as i32], "the goal reaches almost to the edge");
    let pixels = screen.pixels.borrow().clone();
    let edge = |y: usize| &pixels[y * WIDTH + 866..y * WIDTH + 879];
    assert!((115..565).all(|y| edge(y).iter().all(|p| *p == Rgb8Pixel::new(255, 255, 255))), "and not over it");
    (485..620).step_by(5).for_each(|x| {
        if !planned(&app).is_empty() {
            drag(&screen.window, &[(x as f32, 171.0)]);
        }
    });
    assert!(planned(&app).is_empty(), "the star can be clicked");
}

#[test]
fn tasks_opens_with_the_priorities() {
    let (_app, screen) = app_screen("tasks-first", 1, |db| _ = new_task(db, "Task 1", None, false));
    let data = Data::get(&screen.main);
    let first = data.get_lists().row_data(0).unwrap();
    assert_eq!((first.key, first.title.as_str(), data.get_list()), (view::PRIORITIES, "Priorities", view::PRIORITIES));
    assert_eq!(data.get_boxes().row_data(1).unwrap().row_count(), 1);
    Act::get(&screen.main).invoke_open_list(view::INBOX);
    assert_eq!(data.get_tasks().row_count(), 1, "the lists still fill");
}

#[test]
fn the_longest_form_fits_the_smallest_window() {
    let screen = Screen::open(2, 0);
    screen.window.set_size(PhysicalSize::new(900, 600));
    let form = Form::get(&screen.main);
    form.set_kind(FormKind::Routine);
    form.set_measure(1);
    form.set_error("Please enter a name.".into());
    form.set_days(ModelRc::new(VecModel::from(vec![true; 7])));
    screen.main.invoke_open_form();
    screen.draw();
    let pixels = screen.pixels.borrow();
    let white = |y: usize| pixels[y * WIDTH + 250].r > 250;
    assert!(white(300) && !white(3) && !white(596), "the form ends inside the window");
}

#[test]
fn home_fits_the_smallest_window() {
    let long = "Write the very long report about everything that happened ".repeat(4);
    let (app, screen) = app_screen("home-small", 4, |db| {
        (0..12).for_each(|_| _ = new_task(db, &long, None, true));
        (0..5).for_each(|_| _ = new_goal(db, &long));
    });
    assert!(Data::get(&screen.main).get_update_ask());
    screen.window.set_size(PhysicalSize::new(900, 600));
    screen.draw();
    let at = |x: usize, y: usize| screen.pixels.borrow()[y * WIDTH + x];
    let (paper, ground) = (Rgb8Pixel::new(255, 255, 255), Rgb8Pixel::new(0xe9, 0xef, 0xef));
    assert_eq!((at(400, 577), at(400, 584)), (paper, ground), "the page ends with the figures, inside the window");
    let open = || app.score.get().planned - app.score.get().kept;
    (440..500).step_by(8).for_each(|y| drag(&screen.window, &[(46.0, y as f32)]));
    assert!(open() < 12, "a row of the list can be ticked");
}

#[test]
fn ticking_on_home_fills_the_ring() {
    let (app, screen) = app_screen("home-tick", 4, |db| {
        settings::set_flag(db, "update_check", false).unwrap();
        new_task(db, "Buy running shoes", None, true);
    });
    let data = Data::get(&screen.main);
    assert_eq!(data.get_home_bold(), "Your first ring fills today.");
    screen.point_at(5.0, 695.0);
    let week = (20, 145, 960, 130);
    assert_eq!(screen.petrol(week), 0);
    app.finish_task(1, true);
    screen.draw();
    let first = screen.petrol(week);
    std::thread::sleep(std::time::Duration::from_millis(350));
    screen.draw();
    let full = screen.petrol(week);
    assert!(full > 600 && first < full / 2, "it fills in steps: {first} of {full}");
    assert_eq!((data.get_home_bold().as_str(), data.get_home_words().as_str()), ("1 good day so far.", "It is today."));
    assert_eq!((data.get_plan().row_count(), data.get_plan_words().as_str()), (0, "All done for today."));
    Act::get(&screen.main).invoke_tab(0);
    screen.draw();
    Act::get(&screen.main).invoke_tab(4);
    screen.draw();
    assert_eq!(screen.petrol(week), full, "no movement when the page opens");
}

#[test]
fn a_goal_on_home_opens() {
    let (_app, screen) = app_screen("home-goal", 4, |db| _ = new_goal(db, "Run a half marathon"));
    let opened = Rc::new(Cell::new(None));
    let seen = opened.clone();
    Act::get(&screen.main).on_edit(move |kind, id| seen.set(Some((kind, id))));
    (400..640).step_by(8).for_each(|y| drag(&screen.window, &[(560.0, y as f32)]));
    assert_eq!(opened.get(), Some((FormKind::Goal, 1)));
}

/// Home with two tasks, or with one task and then this routine. Ticks them with the keyboard until `left` of the day are open.
fn tick_with_keys(name: &str, routine: Option<Kind>, left: u32) -> (Rc<App>, Screen) {
    let (app, screen) = app_screen(name, 4, |db| {
        settings::set_flag(db, "update_check", false).unwrap();
        (1..=if routine.is_some() { 1 } else { 2 }).for_each(|i| _ = new_task(db, &format!("Task {i}"), None, true));
        if let Some(kind) = routine {
            let r = Routine { id: 0, title: "Exercise".into(), part: Part::Day, kind, weekdays: EVERY_DAY, goal_id: None, stopped: false };
            routines::add(db, &r, crate::app::today()).unwrap();
        }
    });
    let open = || app.score.get().planned - app.score.get().kept;
    for _ in 0..50 {
        if open() == left {
            break;
        }
        screen.press(Key::Tab);
        // Only the rows, so that nothing else is switched.
        let act = Act::get(&screen.main);
        act.on_tab(|_| ());
        act.on_show_month(|_| ());
        act.on_focus_task(|_| ());
        act.on_focus_routine(|_| ());
        act.on_undo(|| ());
        screen.press(" ");
    }
    assert_eq!(open(), left);
    (app, screen)
}

#[test]
fn the_keyboard_is_not_lost_when_something_else_clicks_its_row() {
    // The keyboard is on the last task. The mouse stands for a screen reader, which clicks without a key as well.
    let (app, screen) = tick_with_keys("home-mouse-last", None, 1);
    (400..640).step_by(8).for_each(|y| drag(&screen.window, &[(46.0, y as f32)]));
    screen.draw();
    assert_eq!(app.score.get().kept, 2);
    assert!(framed(&screen).is_some());
}

#[test]
fn the_tip_of_a_day_goes_with_its_ring() {
    let screen = rings(1);
    let tips: Seen<String> = Seen::default();
    let seen = tips.clone();
    crate::Tips::get(&screen.main).on_over(move |text| seen.borrow_mut().push(text.into()));
    screen.point_at(500.0, 225.0);
    screen.draw();
    assert_eq!(tips.borrow().last().unwrap(), "Day 3");
    Data::get(&screen.main).set_month(true);
    screen.draw();
    screen.draw();
    assert_eq!(tips.borrow().last().unwrap(), "");
}

#[test]
fn the_keyboard_goes_to_the_rings_when_the_last_row_of_home_leaves() {
    assert!(framed(&tick_with_keys("home-last", None, 0).1).is_some());
}

#[test]
fn the_keyboard_is_not_lost_when_a_routine_follows_the_last_task_of_home() {
    assert!(framed(&tick_with_keys("home-tick-next", Some(Kind::Tick), 1).1).is_some());
}

#[test]
fn the_keyboard_is_not_lost_when_a_counted_routine_follows_on_home() {
    assert!(framed(&tick_with_keys("home-count-next", Some(Kind::Minutes { target: 20, list_id: None }), 1).1).is_some());
}

#[test]
fn home_says_when_all_goals_of_the_quarter_are_reached() {
    let (app, screen) = app_screen("home-goals", 4, |_| ());
    let words = || Data::get(&screen.main).get_home_goals_words();
    assert_eq!(words(), "No goals for this quarter yet.");
    let goal = new_goal(&app.db, "Run a half marathon");
    goals::set_done(&app.db, goal, Some(crate::app::today())).unwrap();
    app.refresh_main();
    assert_eq!(words(), "All goals for this quarter are reached.");
}

/// The Monday this many weeks ago.
fn monday(weeks_ago: u64) -> Day {
    day::week_start(crate::app::today()) - chrono::Days::new(7 * weeks_ago)
}

/// The Review page of someone who began two weeks ago.
fn review_page(name: &str, fill: impl Fn(&Db)) -> (Rc<App>, Screen) {
    app_screen(name, main_window::REVIEW, |db| {
        db.conn.execute("INSERT INTO day(day, kept, planned) VALUES(?1, 1, 1)", [monday(2)]).unwrap();
        fill(db);
    })
}

/// A place in "What worked?".
const WORKED: (f32, f32) = (700.0, 195.0);

#[test]
fn a_note_is_saved_to_the_week_it_was_typed_in() {
    let (app, screen) = review_page("review-notes", |db| review::set_notes(db, monday(1), "Long walks", "").unwrap());
    let act = Act::get(&screen.main);
    let turn = |by| {
        act.invoke_turn_review(by);
        screen.draw();
        drag(&screen.window, &[WORKED]);
    };
    drag(&screen.window, &[WORKED]);
    type_text(&screen, "Mornings");
    screen.press(Key::Tab);
    type_text(&screen, "Sleep");
    turn(-1);
    assert_eq!(Data::get(&screen.main).get_review_title(), "Last week");
    // Undo of the other week must not reach this one.
    screen.window.dispatch_event(WindowEvent::KeyPressed { text: Key::Control.into() });
    (0..3).for_each(|_| screen.press("z"));
    screen.window.dispatch_event(WindowEvent::KeyReleased { text: Key::Control.into() });
    screen.press(Key::End);
    type_text(&screen, "!");
    turn(1);
    screen.press(Key::End);
    type_text(&screen, "!");
    let notes = |weeks| review::notes(&app.db, monday(weeks)).unwrap();
    assert_eq!(notes(0), ("Mornings!".into(), "Sleep".into()));
    assert_eq!(notes(1), ("Long walks!".into(), "".into()));
    // The arrow leaves the keyboard in the box, which belongs to the other week now.
    drag(&screen.window, &[(936.0, 76.0)]);
    screen.draw();
    screen.press(Key::End);
    type_text(&screen, "?");
    assert_eq!((notes(0).0.as_str(), notes(1).0.as_str()), ("Mornings!", "Long walks!?"));
    act.invoke_tab(0);
    screen.draw();
    act.invoke_tab(main_window::REVIEW);
    screen.draw();
    assert_eq!(Data::get(&screen.main).get_review_worked(), "Mornings!", "also after another page");
}

#[test]
fn a_goal_with_every_kind_of_progress_keeps_room_for_its_name() {
    let (_app, screen) = review_page("review-wide", |db| {
        let today = crate::app::today();
        let book = NewBook { title: "Walden".into(), total: 300, page: 0, per_day: None };
        let book = reading::add_book(db, &book, monday(0)).unwrap();
        let goal = goals::add(db, "Pass the physics exam in spring", day::Quarter::of(today), Some(book)).unwrap();
        reading::log_pages(db, book, 140, today).unwrap();
        (0..12).for_each(|_| tasks::set_done(db, new_task(db, "Task", Some(goal), false), Some(today)).unwrap());
        for _ in 0..2 {
            let r = Routine { id: 0, title: "Study".into(), part: Part::Day, kind: Kind::Tick, weekdays: EVERY_DAY, goal_id: Some(goal), stopped: false };
            let id = routines::add(db, &r, monday(0)).unwrap();
            for day in monday(0).iter_days().take(7) {
                db.conn.execute("INSERT OR REPLACE INTO routine_day(routine_id, day, amount, target) VALUES(?1, ?2, 1, 1)", (id, day)).unwrap();
            }
        }
        db.conn.execute("INSERT INTO session(day, started, ended, seconds, title, goal_id) VALUES(?1, 0, 0, 44400, 's', ?2)", (today, goal)).unwrap();
        goals::set_done(db, goal, Some(today)).unwrap();
    });
    assert_eq!(Data::get(&screen.main).get_review_progress().row_data(0).unwrap().words, "Reached, 12 tasks, 14 routine days, 140 pages, 12:20 focus");
    screen.window.set_size(PhysicalSize::new(900, 600));
    screen.draw();
    let opened = Rc::new(Cell::new(false));
    let seen = opened.clone();
    Act::get(&screen.main).on_edit(move |_, _| seen.set(true));
    (240..300).step_by(6).for_each(|y| drag(&screen.window, &[(200.0, y as f32)]));
    assert!(opened.get());
}

#[test]
fn a_new_week_does_not_take_the_page_away_while_writing() {
    let (app, screen) = review_page("review-new-week", |_| ());
    let data = Data::get(&screen.main);
    let shown = || data.get_review_week().to_string();
    drag(&screen.window, &[WORKED]);
    type_text(&screen, "Morn");
    // The clock said last week until now.
    app.day.set(monday(0) - chrono::Days::new(1));
    app.refresh_main();
    assert_eq!(shown(), monday(1).to_string());
    drag(&screen.window, &[WORKED]);
    type_text(&screen, "Li");
    app.check_day();
    screen.draw();
    assert_eq!((shown(), data.get_review_title().as_str()), (monday(1).to_string(), "Last week"));
    type_text(&screen, "sts");
    assert_eq!(review::notes(&app.db, monday(1)).unwrap().0, "Lists", "the keyboard stays in the text");
    Act::get(&screen.main).invoke_tab(main_window::REVIEW);
    assert_eq!((shown(), data.get_review_worked().as_str()), (monday(0).to_string(), "Morn"));
    app.day.set(monday(0) - chrono::Days::new(1));
    app.refresh_main();
    Act::get(&screen.main).invoke_tab(main_window::REVIEW);
    assert_eq!(shown(), monday(0).to_string(), "also when the click is what finds the new week");
}

#[test]
fn a_refresh_leaves_the_typed_text_alone() {
    let (app, screen) = review_page("review-refresh", |_| ());
    drag(&screen.window, &[WORKED]);
    screen.press(" ");
    app.refresh();
    screen.draw();
    type_text(&screen, "x");
    assert_eq!(review::notes(&app.db, monday(0)).unwrap().0, " x");
}

#[test]
fn add_task_fills_in_the_goal() {
    let (app, screen) = review_page("review-step", |db| ["Sail", "Run a half marathon"].into_iter().for_each(|t| _ = new_goal(db, t)));
    let data = Data::get(&screen.main);
    assert_eq!(data.get_review_still().iter().map(|g| g.id).collect::<Vec<_>>(), [1, 2]);
    Act::get(&screen.main).invoke_add_step(2);
    let form = Form::get(&screen.main);
    assert_eq!((form.get_kind(), form.get_id()), (FormKind::Task, 0));
    assert_eq!(form.get_goals().row_data(form.get_goal() as usize).unwrap(), "Run a half marathon");
    form.set_name("Buy running shoes".into());
    form.invoke_save();
    let task = tasks::get(&app.db, 1).unwrap().unwrap();
    assert_eq!(task.goal_id, Some(2));
    app.finish_task(1, true);
    assert_eq!(data.get_review_still().iter().map(|g| g.id).collect::<Vec<_>>(), [1]);
    let moved = data.get_review_progress().row_data(0).unwrap();
    assert_eq!((moved.id, moved.words.as_str()), (2, "1 task"));
}

#[test]
fn the_arrows_stop_at_the_first_week_and_at_this_one() {
    let (_app, screen) = review_page("review-arrows", |_| ());
    let data = Data::get(&screen.main);
    let state = || (data.get_review_week().to_string(), data.get_review_earlier(), data.get_review_now());
    assert_eq!(state(), (monday(0).to_string(), true, true));
    // The arrows are at the right end of the first line.
    let (back, next) = ((936.0, 76.0), (967.0, 76.0));
    for (arrow, weeks, earlier, now) in [(next, 0, true, true), (back, 1, true, false), (back, 2, false, false), (back, 2, false, false), (next, 1, true, false)] {
        drag(&screen.window, &[arrow]);
        screen.draw();
        assert_eq!(state(), (monday(weeks).to_string(), earlier, now));
    }
}

#[test]
fn tab_leaves_the_notes_of_the_review() {
    let (app, screen) = review_page("review-tab", |_| ());
    let added = Rc::new(Cell::new(None));
    let seen = added.clone();
    Act::get(&screen.main).on_add(move |kind, _| seen.set(Some(kind)));
    drag(&screen.window, &[WORKED]);
    screen.press("a");
    screen.press(Key::Return);
    screen.press("b");
    screen.press(Key::Tab);
    screen.press("c");
    screen.press(Key::Tab);
    screen.press(Key::Return);
    assert_eq!(review::notes(&app.db, monday(0)).unwrap(), ("a\nb".into(), "c".into()));
    assert_eq!(added.get(), Some(FormKind::WeekGoal));
}

#[test]
fn review_fits_the_smallest_window() {
    let long = "Write the very long report about everything that happened ".repeat(4);
    let (app, screen) = review_page("review-small", |db| {
        (0..10).for_each(|_| _ = new_goal(db, &long));
        (0..10).for_each(|_| _ = goals::add_week(db, &long).unwrap());
        // Three goals moved.
        (1..=3).for_each(|goal| tasks::set_done(db, new_task(db, &long, Some(goal), false), Some(crate::app::today())).unwrap());
        review::set_notes(db, monday(0), &long, &long).unwrap();
    });
    screen.window.set_size(PhysicalSize::new(900, 600));
    screen.draw();
    let at = |x: usize, y: usize| screen.pixels.borrow()[y * WIDTH + x];
    let (paper, ground) = (Rgb8Pixel::new(255, 255, 255), Rgb8Pixel::new(0xe9, 0xef, 0xef));
    for x in [30, 870] {
        assert_eq!((at(x, 575), at(x, 584)), (paper, ground), "both sides end inside the window");
    }
    let seen = Rc::new(RefCell::new(BTreeSet::new()));
    let found = seen.clone();
    let act = Act::get(&screen.main);
    act.on_edit(move |kind, id| _ = found.borrow_mut().insert((kind as i32, id)));
    let steps = Rc::new(RefCell::new(BTreeSet::new()));
    let found = steps.clone();
    act.on_add_step(move |goal| _ = found.borrow_mut().insert(goal));
    act.on_add(|_, _| ());
    act.on_tab(|_| ());
    act.on_turn_review(|_| ());
    act.on_finish_week_goal(|_, _| ());
    for _ in 0..70 {
        screen.press(Key::Tab);
        screen.press(Key::Return);
    }
    assert_eq!(seen.borrow().len(), 20, "10 goals and 10 weekly goals");
    assert_eq!(*steps.borrow(), BTreeSet::from_iter(4..=10));
    assert!(review::notes(&app.db, monday(0)).unwrap().0.contains('\n'), "the keyboard went through the notes");
}

#[test]
fn weekly_goals_of_a_past_week_can_all_be_reached_and_read() {
    let long = "Write the summary of chapters 3 to 5 for the physics exam ".repeat(2);
    let (_app, screen) = review_page("review-past-long", |db| {
        for _ in 0..10 {
            let id = goals::add_week(db, &long).unwrap();
            goals::set_week_done(db, id, Some(monday(1))).unwrap();
        }
    });
    screen.window.set_size(PhysicalSize::new(900, 600));
    let act = Act::get(&screen.main);
    act.invoke_turn_review(-1);
    let form = Form::get(&screen.main);
    act.invoke_edit(FormKind::WeekGoal, 1);
    assert_eq!((form.get_heading().as_str(), form.get_name().as_str()), ("Edit weekly goal", long.as_str()));
    form.invoke_cancel();
    let seen = Rc::new(RefCell::new(BTreeSet::new()));
    let found = seen.clone();
    act.on_edit(move |kind, id| _ = found.borrow_mut().insert((kind as i32, id)));
    act.on_tab(|_| ());
    act.on_turn_review(|_| ());
    for _ in 0..50 {
        screen.press(Key::Tab);
        screen.press(Key::Return);
    }
    assert_eq!(seen.borrow().len(), 10);
}

#[test]
fn past_weeks_show_what_was_reached_without_a_checkbox() {
    let (_app, screen) = review_page("review-past", |db| {
        for (title, day) in [("Run twice", Some(monday(1))), ("Call the library", None)] {
            let id = goals::add_week(db, title).unwrap();
            goals::set_week_done(db, id, day).unwrap();
        }
        new_goal(db, "Sail");
    });
    let data = Data::get(&screen.main);
    let titles = || data.get_week_goals().iter().map(|g| g.title.to_string()).collect::<Vec<_>>();
    let ticked: Seen<i32> = Seen::default();
    let seen = ticked.clone();
    Act::get(&screen.main).on_finish_week_goal(move |id, _| seen.borrow_mut().push(id));
    let click_list = || {
        screen.draw();
        (400..660).step_by(6).for_each(|y| drag(&screen.window, &[(591.0, y as f32)]));
    };
    assert_eq!(titles(), ["Call the library"]);
    click_list();
    assert!(!ticked.take().is_empty(), "the checkbox of this week is there");
    Act::get(&screen.main).invoke_turn_review(-1);
    assert_eq!(titles(), ["Run twice"]);
    click_list();
    assert!(ticked.take().is_empty());
    assert_eq!(data.get_review_still().row_count(), 0);
    assert_eq!(data.get_review_empty(), "No progress on goals that week.");
}

#[test]
fn review_without_goals_leads_to_them() {
    let (app, screen) = review_page("review-empty", |_| ());
    let data = Data::get(&screen.main);
    let tabs: Seen<i32> = seen!(screen, on_tab, key);
    let open_goals = || {
        screen.draw();
        (180..330).step_by(6).for_each(|y| drag(&screen.window, &[(50.0, y as f32)]));
        tabs.take()
    };
    Act::get(&screen.main).invoke_turn_review(-1);
    assert_eq!((data.get_review_empty().as_str(), open_goals()), ("No goals yet.", vec![3]));
    Act::get(&screen.main).invoke_turn_review(1);
    assert_eq!(data.get_review_empty(), "No goals yet.");
    let goal = new_goal(&app.db, "Sail");
    app.refresh_main();
    assert_eq!(data.get_review_empty(), "");
    goals::set_done(&app.db, goal, Some(monday(2))).unwrap();
    app.refresh_main();
    assert_eq!(data.get_review_empty(), "No open goals for this quarter.");
    assert_eq!(open_goals(), [3]);
}
