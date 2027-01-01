//! What the timer, the pinned list and the floating note share: they stay on top, turn transparent, remember their
//! place, and can be put away as a line at the top of the screen.

use crate::app::{App, when_created};
use crate::{EdgeWindow, LineKind, win};
use tasksteady::settings::{self, Floating, Mode};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PhysicalPosition, PlatformError, Timer, TimerMode, Weak};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak as RcWeak};
use std::time::Duration;

/// About the size of a small floating window, to tell which screen it is on.
const SMALL: (i32, i32) = (200, 40);

pub struct Floater<T: ComponentHandle + 'static> {
    app: RcWeak<App>,
    window: Weak<T>,
    /// Name of its setting.
    key: &'static str,
    state: RefCell<Floating>,
    kind: LineKind,
    /// What a click on the line does.
    open: fn(&Rc<App>),
    line: RefCell<Option<EdgeWindow>>,
    pointer_over: Cell<bool>,
    has_keyboard: Cell<bool>,
    /// Asks for attention, so it is not transparent.
    solid: Cell<bool>,
    save_soon: Timer,
}

impl<T: ComponentHandle + 'static> Floater<T> {
    pub fn new(app: RcWeak<App>, window: &T, key: &'static str, state: Floating, kind: LineKind, open: fn(&Rc<App>)) -> Rc<Self> {
        let me = Rc::new(Floater {
            app,
            window: window.as_weak(),
            key,
            state: RefCell::new(state),
            kind,
            open,
            line: RefCell::default(),
            pointer_over: Cell::default(),
            has_keyboard: Cell::default(),
            solid: Cell::default(),
            save_soon: Timer::default(),
        });
        let weak = Rc::downgrade(&me);
        window.window().on_winit_window_event(move |_, event| {
            if let Some(me) = weak.upgrade() {
                me.handle(event);
            }
            EventResult::Propagate
        });
        me
    }

    pub fn state(&self) -> Floating {
        self.state.borrow().clone()
    }

    pub fn change(&self, change: impl FnOnce(&mut Floating)) {
        change(&mut self.state.borrow_mut());
        self.save();
    }

    fn handle(self: &Rc<Self>, event: &WindowEvent) {
        match event {
            WindowEvent::CursorEntered { .. } => self.pointer_over.set(true),
            WindowEvent::CursorLeft { .. } => self.pointer_over.set(false),
            WindowEvent::Focused(on) => {
                self.has_keyboard.set(*on);
                if let Some(app) = self.app.upgrade() {
                    app.later(|app| app.check_day());
                }
            }
            WindowEvent::Moved(to) => self.moved(to.x, to.y),
            // Slint knows the new size only after this event.
            WindowEvent::Resized(_) => {
                let weak = Rc::downgrade(self);
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(me) = weak.upgrade() {
                        me.keep_visible();
                    }
                });
            }
            _ => return,
        }
        self.update_opacity();
    }

    fn moved(self: &Rc<Self>, x: i32, y: i32) {
        // Windows parks minimised windows at -32000.
        if x < -30_000 || !self.window.upgrade().is_some_and(|w| w.window().is_visible()) {
            return;
        }
        let mut f = self.state.borrow_mut();
        if (f.x, f.y) != (x, y) {
            (f.x, f.y) = (x, y);
            let weak = Rc::downgrade(self);
            self.save_soon.start(TimerMode::SingleShot, Duration::from_millis(500), move || {
                if let Some(me) = weak.upgrade() {
                    me.save();
                }
            });
        }
    }

    pub fn save(&self) {
        if let Some(app) = self.app.upgrade() {
            app.check(settings::save_floating(&app.db, self.key, &self.state.borrow()));
        }
    }

    /// Moves the window back when a part of it lies outside every screen.
    fn keep_visible(&self) {
        let Some(w) = self.window.upgrade() else { return };
        let size = w.window().size();
        let from = { let f = self.state.borrow(); (f.x, f.y) };
        let to = settings::place(from, (size.width as i32, size.height as i32), &win::screens());
        if size.width > 0 && to != from {
            w.window().set_position(PhysicalPosition::new(to.0, to.1));
        }
    }

    pub fn set_solid(&self, solid: bool) {
        // Called every second. Only a change may touch the window, or it would spoil the slider's preview.
        if self.solid.replace(solid) != solid {
            self.update_opacity();
        }
    }

    fn update_opacity(&self) {
        let solid = self.solid.get() || self.pointer_over.get() || self.has_keyboard.get();
        self.show_opacity(if solid { 0 } else { self.state.borrow().transparency });
    }

    fn show_opacity(&self, transparency: u8) {
        if let Some(h) = self.window.upgrade().and_then(|w| win::hwnd(w.window())) {
            win::set_opacity(h, transparency);
        }
    }

    /// While the slider moves, the window shows the real transparency even under the pointer.
    /// Returns the value to show on the slider.
    pub fn fade(&self, value: i32, last: bool) -> i32 {
        let value = settings::clamp_transparency(value);
        self.state.borrow_mut().transparency = value;
        self.show_opacity(value);
        if last {
            self.save();
            // Under the pointer the window is solid again. The keyboard keeps the preview.
            if self.pointer_over.get() {
                self.update_opacity();
            }
        }
        value as i32
    }

    /// Shows the window, or its line while it is put away.
    pub fn show(self: &Rc<Self>) -> Result<(), PlatformError> {
        if self.state().mode == Mode::Edge {
            self.hide_window()?;
            return self.show_line();
        }
        self.hide_line()?;
        let Some(w) = self.window.upgrade().filter(|w| !w.window().is_visible()) else { return Ok(()) };
        let f = self.state();
        w.window().set_position(PhysicalPosition::new(f.x, f.y));
        w.show()?;
        let weak = Rc::downgrade(self);
        when_created(w.as_weak(), move |_, h| {
            win::make_floating(h);
            if let Some(me) = weak.upgrade() {
                me.keep_visible();
                me.update_opacity();
            }
        });
        Ok(())
    }

    pub fn put_away(self: &Rc<Self>) -> Result<(), PlatformError> {
        self.change(|f| f.mode = Mode::Edge);
        self.show()
    }

    /// Opens the window below its line. `width` is that of the window.
    pub fn open_below(self: &Rc<Self>, mode: Mode, width: i32) -> Result<(), PlatformError> {
        // Worked out, not read from the line: a line that was made a moment ago is not in its place yet.
        let scale = match (&*self.line.borrow(), self.window.upgrade()) {
            (Some(line), _) => line.window().scale_factor(),
            (None, Some(w)) => w.window().scale_factor(),
            (None, None) => 1.0,
        };
        let px = |length: i32| (length as f32 * scale) as i32;
        let below = self
            .screen()
            .map(|screen| settings::below_line(screen, self.sixths(), px(self.line_width()), px(width), px(150), px(19)));
        self.change(|f| {
            f.mode = mode;
            (f.x, f.y) = below.unwrap_or((f.x, f.y));
        });
        self.show()
    }

    /// The screen the window was last on, without its taskbar.
    fn screen(&self) -> Option<settings::Rect> {
        let f = self.state.borrow();
        settings::screen_for((f.x, f.y), SMALL, &win::screens())
    }

    /// Where along the top the line sits, in sixths of the screen.
    fn sixths(&self) -> i32 {
        match self.kind {
            LineKind::Tasks => 1,
            LineKind::Timer => 3,
            LineKind::Note => 5,
        }
    }

    /// As in timer.slint.
    fn line_width(&self) -> i32 {
        match self.kind {
            LineKind::Timer => 240,
            _ => 160,
        }
    }

    pub fn screens_changed(self: &Rc<Self>) -> Result<(), PlatformError> {
        if self.line.borrow().is_some() {
            self.hide_line()?;
            return self.show_line();
        }
        if self.window.upgrade().is_some_and(|w| w.window().is_visible()) {
            self.keep_visible();
        }
        Ok(())
    }

    fn show_line(self: &Rc<Self>) -> Result<(), PlatformError> {
        let Some(screen) = self.screen().filter(|_| self.line.borrow().is_none()) else { return Ok(()) };
        let line = EdgeWindow::new()?;
        line.set_kind(self.kind);
        crate::tips::connect(&line);
        let (app, open) = (self.app.clone(), self.open);
        line.on_open(move || {
            if let Some(app) = app.upgrade() {
                // Closes the line, so not before its click is over.
                app.later(open);
            }
        });
        line.window().set_position(PhysicalPosition::new(screen.x, screen.y));
        line.show()?;
        let sixths = self.sixths();
        when_created(line.as_weak(), move |line, h| {
            win::make_line(h);
            let corner = (150.0 * line.window().scale_factor()) as i32;
            let left = settings::line_place(screen, sixths, line.window().size().width as i32, corner);
            line.window().set_position(PhysicalPosition::new(left, screen.y));
            win::set_opacity(h, 0);
        });
        *self.line.borrow_mut() = Some(line);
        Ok(())
    }

    pub fn set_progress(&self, progress: f32) {
        if let Some(line) = &*self.line.borrow() {
            line.set_progress(progress);
        }
    }

    pub fn hide(&self) -> Result<(), PlatformError> {
        if self.window.upgrade().is_some_and(|w| w.window().is_visible()) {
            self.save_soon.stop();
            self.save();
        }
        self.hide_line()?;
        self.hide_window()
    }

    fn hide_line(&self) -> Result<(), PlatformError> {
        let Some(line) = self.line.take() else { return Ok(()) };
        crate::tips::hide();
        line.hide()
    }

    fn hide_window(&self) -> Result<(), PlatformError> {
        crate::tips::hide();
        self.pointer_over.set(false);
        self.has_keyboard.set(false);
        self.window.upgrade().map_or(Ok(()), |w| w.hide())
    }
}
