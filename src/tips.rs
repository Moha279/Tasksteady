//! The small text that names a button while the pointer rests on it.

use crate::{Tips, win};
use slint::{ComponentHandle, Global, SharedString, Timer, TimerMode};
use std::time::Duration;

thread_local! {
    static WAIT: Timer = Timer::default();
}

/// Every window has its own `Tips`, so each new window is connected once.
pub fn connect<T: ComponentHandle>(window: &T)
where
    for<'a> Tips<'a>: Global<'a, T>,
{
    Tips::get(window).on_over(over);
}

/// An empty text means that the pointer has left or pressed.
fn over(text: SharedString) {
    win::hide_tip();
    WAIT.with(|wait| {
        if text.is_empty() {
            wait.stop();
        } else {
            wait.start(TimerMode::SingleShot, Duration::from_millis(400), move || {
                win::show_tip(&text);
                // A button that disappears under the pointer never reports that the pointer left.
                Timer::single_shot(Duration::ZERO, || {
                    WAIT.with(|wait| wait.start(TimerMode::SingleShot, Duration::from_secs(6), win::hide_tip));
                });
            });
        }
    });
}

pub fn hide() {
    over(SharedString::default());
}
