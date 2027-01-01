//! The line that opens over any app with the quick add shortcut.

use crate::app::{App, when_created};
use crate::{QuickAddWindow, win};
use tasksteady::tasks::{self, TaskInput};
use slint::ComponentHandle;
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use std::rc::Rc;

pub struct QuickAdd {
    window: QuickAddWindow,
    /// The app that had the keyboard before.
    before: isize,
}

impl App {
    pub fn quick_add(self: &Rc<Self>) {
        self.check_day();
        if self.quick.borrow().is_none() {
            let result = self.open_quick_add();
            *self.quick.borrow_mut() = self.check(result);
        }
    }

    fn open_quick_add(self: &Rc<Self>) -> Result<QuickAdd, slint::PlatformError> {
        let window = QuickAddWindow::new()?;
        let weak = Rc::downgrade(self);
        window.on_save(move |text| {
            if let Some(app) = weak.upgrade() {
                app.save_quick_add(&text);
            }
        });
        let weak = Rc::downgrade(self);
        window.on_cancel(move || {
            if let Some(app) = weak.upgrade() {
                app.close_quick_add(true);
            }
        });
        let weak = Rc::downgrade(self);
        window.window().on_winit_window_event(move |_, event| {
            if let (WindowEvent::Focused(false), Some(app)) = (event, weak.upgrade()) {
                app.close_quick_add(false);
            }
            EventResult::Propagate
        });
        let before = win::foreground();
        window.show()?;
        when_created(window.as_weak(), move |_, h| {
            win::make_floating(h);
            win::set_opacity(h, 0);
            win::center(h, win::screen_of(before));
            win::to_front(h);
        });
        Ok(QuickAdd { window, before })
    }

    fn save_quick_add(self: &Rc<Self>, text: &str) {
        if let Some((title, quadrant)) = tasks::parse_quick(text) {
            let task = TaskInput { title, quadrant, list_id: None, due: None, goal_id: None };
            // Stays open when saving fails, so the text is not lost.
            if self.check(tasks::add(&self.db, &task)).is_none() {
                return;
            }
            self.refresh();
        }
        self.close_quick_add(true);
    }

    fn close_quick_add(self: &Rc<Self>, give_back: bool) {
        // A window cannot be dropped inside its own event.
        let Some(quick) = self.quick.take() else { return };
        self.check(quick.window.hide());
        if give_back {
            win::to_front_again(quick.before);
        }
        slint::Timer::single_shot(std::time::Duration::ZERO, move || drop(quick));
    }
}
