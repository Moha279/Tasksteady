//! What the timer and the pinned list share: they stay on top, turn transparent, and remember their place.

use crate::app::{App, when_created};
use crate::win;
use tasksteady::settings::{self, Floating};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, PhysicalPosition, PlatformError, Timer, TimerMode, Weak};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak as RcWeak};
use std::time::Duration;

pub struct Floater<T: ComponentHandle + 'static> {
    app: RcWeak<App>,
    window: Weak<T>,
    /// Name of its setting.
    key: &'static str,
    state: RefCell<Floating>,
    pointer_over: Cell<bool>,
    has_keyboard: Cell<bool>,
    /// Asks for attention, so it is not transparent.
    solid: Cell<bool>,
    save_soon: Timer,
}

impl<T: ComponentHandle + 'static> Floater<T> {
    pub fn new(app: RcWeak<App>, window: &T, key: &'static str, state: Floating) -> Rc<Self> {
        let me = Rc::new(Floater {
            app,
            window: window.as_weak(),
            key,
            state: RefCell::new(state),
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
        }
        value as i32
    }

    pub fn show(self: &Rc<Self>) -> Result<(), PlatformError> {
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

    pub fn hide(&self) -> Result<(), PlatformError> {
        crate::tips::hide();
        self.pointer_over.set(false);
        self.has_keyboard.set(false);
        self.window.upgrade().map_or(Ok(()), |w| w.hide())
    }
}
