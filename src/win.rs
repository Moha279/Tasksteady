//! Every Win32 call lives here.

use tasksteady::eyes::{self, Dot};
use tasksteady::settings::Rect;
use tasksteady::shortcut::{self, Keys, Pressed};
use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Dwm::*, Gdi::*};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::System::{Diagnostics::Debug::MessageBeep, Registry::*, SystemInformation::GetTickCount, Threading::*};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, w};

pub fn hwnd(w: &slint::Window) -> Option<HWND> {
    w.with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    })?
}

/// No taskbar button, not in Alt+Tab, present on every virtual desktop, rounded corners.
pub fn make_floating(h: HWND) {
    float(h, WS_EX_TOOLWINDOW | WS_EX_LAYERED, DWMWCP_ROUND);
}

/// The same for the thin line, but a click on it takes the keyboard from nobody, and it is nothing but the line:
/// the frame and shadow that Windows adds would show as an empty bar 20 pixels high.
pub fn make_line(h: HWND) {
    float(h, WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE, DWMWCP_DONOTROUND);
}

/// The warning before an eye break, at the bottom right of the screen in use. A click on it takes the
/// keyboard from nobody.
pub fn make_warning(h: HWND) {
    float(h, WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE, DWMWCP_ROUND);
    set_opacity(h, 0);
    let Some(s) = screen_of(foreground()) else { return };
    // Twice, because the window gets another size when it reaches a screen with another scale.
    for _ in 0..2 {
        let mut r = RECT::default();
        if unsafe { GetWindowRect(h, &mut r) }.is_ok() {
            let (w, height) = (r.right - r.left, r.bottom - r.top);
            // 16 from the edges, where the window is 62 high.
            let gap = height * 16 / 62;
            let (x, y) = (s.x + s.w - w - gap, s.y + s.h - height - gap);
            let _ = unsafe { SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
        }
    }
}

fn float(h: HWND, bits: WINDOW_EX_STYLE, corners: DWM_WINDOW_CORNER_PREFERENCE) {
    // Windows reads the tool-window style only when a window appears.
    unsafe {
        let _ = ShowWindow(h, SW_HIDE);
        let _ = SetWindowSubclass(h, Some(keep_style), 1, bits.0 as usize);
        SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE));
        SetWindowLongPtrW(h, GWL_STYLE, GetWindowLongPtrW(h, GWL_STYLE));
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corners as *const _ as _, 4);
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
    }
}

/// winit rewrites the whole style when a window changes size. This keeps our bits in it.
/// `WS_EX_APPWINDOW` has to go: with it, the window stays behind on its own virtual desktop.
unsafe extern "system" fn keep_style(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, bits: usize) -> LRESULT {
    if msg == WM_DISPLAYCHANGE {
        crate::app::App::from_thread(crate::app::App::screens_changed);
    }
    if msg == WM_STYLECHANGING && l.0 != 0 && w.0 as i32 == GWL_EXSTYLE.0 {
        let style = unsafe { &mut (*(l.0 as *mut STYLESTRUCT)).styleNew };
        *style = (*style | bits as u32) & !WS_EX_APPWINDOW.0;
        return LRESULT(0);
    }
    // The line and the eye break warning have this bit. They have no frame at all.
    if msg == WM_STYLECHANGING && l.0 != 0 && w.0 as i32 == GWL_STYLE.0 && bits as u32 & WS_EX_NOACTIVATE.0 != 0 {
        let style = unsafe { &mut (*(l.0 as *mut STYLESTRUCT)).styleNew };
        *style = *style & WS_VISIBLE.0 | WS_POPUP.0;
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}

/// Shows a window that is hidden behind others or minimised, and gives it the keyboard.
pub fn to_front(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

/// Lets a program that was just started come to the front after this one has closed.
pub fn let_to_front(process: u32) {
    let _ = unsafe { AllowSetForegroundWindow(process) };
}

/// The window that has the keyboard now, as a number that is safe to keep.
pub fn foreground() -> isize {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Gives the keyboard back. Does nothing if that window is gone.
pub fn to_front_again(window: isize) {
    let _ = unsafe { SetForegroundWindow(HWND(window as *mut _)) };
}

/// The screen a window is on, or the main one.
pub fn screen_of(window: isize) -> Option<Rect> {
    screen(unsafe { MonitorFromWindow(HWND(window as *mut _), MONITOR_DEFAULTTOPRIMARY) }).map(|i| to_rect(i.rcWork))
}

/// Without this, Windows opens each window lower than the one before, partly below the screen.
pub fn center(h: HWND, screen: Option<Rect>) {
    let mut r = RECT::default();
    if let (Some(s), Ok(())) = (screen, unsafe { GetWindowRect(h, &mut r) }) {
        let (x, y) = (s.x + (s.w - r.right + r.left) / 2, s.y + ((s.h - r.bottom + r.top) / 2).max(0));
        let _ = unsafe { SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
    }
}

/// A white title bar with dark text, also when Windows is dark.
pub fn make_light(h: HWND) {
    for (attribute, colour) in [(DWMWA_CAPTION_COLOR, 0xffffff_u32), (DWMWA_TEXT_COLOR, 0x2a2812)] {
        let _ = unsafe { DwmSetWindowAttribute(h, attribute, &colour as *const _ as _, 4) };
    }
}

/// `transparency` is in percent. Works on floating windows only.
pub fn set_opacity(h: HWND, transparency: u8) {
    let alpha = 255 - (transparency as u32 * 255 / 100) as u8;
    let _ = unsafe { SetLayeredWindowAttributes(h, COLORREF(0), alpha, LWA_ALPHA) };
}

thread_local! {
    /// The one tooltip window, made when it is first needed.
    static TIP: Cell<isize> = const { Cell::new(0) };
}

fn tip_text(tip: HWND, words: &mut [u16]) -> TTTOOLINFOW {
    TTTOOLINFOW {
        // The size without the last field is the one that every version of the control accepts.
        cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: tip,
        lpszText: PWSTR(words.as_mut_ptr()),
        ..Default::default()
    }
}

/// Shows `text` below the pointer, above every other window.
pub fn show_tip(text: &str) {
    let mut words: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let mut tip = HWND(TIP.get() as *mut _);
        let new = tip.is_invalid();
        if new {
            let classes = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES };
            let _ = InitCommonControlsEx(&classes);
            let style = WS_POPUP | WINDOW_STYLE(TTS_NOPREFIX | TTS_ALWAYSTIP);
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
            let Ok(made) = CreateWindowExW(ex, TOOLTIPS_CLASSW, None, style, 0, 0, 0, 0, None, None, None, None) else { return };
            tip = made;
            TIP.set(tip.0 as isize);
        }
        let info = tip_text(tip, &mut words);
        let info = LPARAM(&info as *const _ as isize);
        if new {
            SendMessageW(tip, TTM_ADDTOOLW, None, Some(info));
            SendMessageW(tip, TTM_SETMAXTIPWIDTH, None, Some(LPARAM(420)));
            // White on petrol. Windows wants blue, green, red.
            SendMessageW(tip, TTM_SETTIPBKCOLOR, Some(WPARAM(0x5e5a0e)), None);
            SendMessageW(tip, TTM_SETTIPTEXTCOLOR, Some(WPARAM(0xffffff)), None);
            let margin = RECT { left: 6, top: 4, right: 6, bottom: 4 };
            SendMessageW(tip, TTM_SETMARGIN, None, Some(LPARAM(&margin as *const _ as isize)));
        }
        SendMessageW(tip, TTM_UPDATETIPTEXTW, None, Some(info));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let place = |x: i32, y: i32| {
            let to = LPARAM(((y as u16 as u32) << 16 | x as u16 as u32) as isize);
            SendMessageW(tip, TTM_TRACKPOSITION, None, Some(to));
        };
        let (x, y) = (at.x + 10, at.y + 22);
        place(x, y);
        SendMessageW(tip, TTM_TRACKACTIVATE, Some(WPARAM(1)), Some(info));
        // Its size is known only now. TTM_GETBUBBLESIZE, which should tell it earlier, crashes in this control.
        let mut r = RECT::default();
        if let (Some(s), Ok(())) = (screen(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST)), GetWindowRect(tip, &mut r)) {
            let (s, w, h) = (s.rcWork, r.right - r.left, r.bottom - r.top);
            place(x.min(s.right - w).max(s.left), if y + h > s.bottom { at.y - h - 10 } else { y });
        }
        let _ = SetWindowPos(tip, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

pub fn hide_tip() {
    let tip = HWND(TIP.get() as *mut _);
    if !tip.is_invalid() {
        let mut words = [0];
        let info = tip_text(tip, &mut words);
        unsafe { SendMessageW(tip, TTM_TRACKACTIVATE, Some(WPARAM(0)), Some(LPARAM(&info as *const _ as isize))) };
    }
}

/// Work areas (without the taskbar) in physical pixels, main screen first.
pub fn screens() -> Vec<Rect> {

    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        let list = unsafe { &mut *(list.0 as *mut Vec<MONITORINFO>) };
        list.extend(screen(m));
        true.into()
    }
    let mut found: Vec<MONITORINFO> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut found as *mut _ as isize)) };
    found.sort_by_key(|i| i.dwFlags & MONITORINFOF_PRIMARY == 0);
    found.iter().map(|i| to_rect(i.rcWork)).collect()
}

fn screen(m: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { GetMonitorInfoW(m, &mut info) }.as_bool().then_some(info)
}

fn to_rect(r: RECT) -> Rect {
    Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
}

/// The one shortcut that works in every app. Windows ties it to the thread that asked for it.
pub struct Hotkey {
    thread: u32,
    answer: Receiver<bool>,
    held: Cell<Option<Keys>>,
}

/// For the thread of a `Hotkey`: the modifiers, or 0 to release, and the key.
const CHANGE_KEYS: u32 = WM_APP;

impl Hotkey {
    pub fn start(on_press: impl Fn() + Send + 'static) -> Hotkey {
        let (tell, answer) = channel();
        let (tell_thread, thread) = channel();
        std::thread::spawn(move || {
            let mut msg = MSG::default();
            unsafe {
                // Makes the queue of this thread, so that no message to it gets lost.
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let _ = tell_thread.send(GetCurrentThreadId());
                let mut now = None;
                while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                    match msg.message {
                        WM_HOTKEY => on_press(),
                        CHANGE_KEYS => {
                            let release = msg.wParam.0 == 0;
                            // The new keys come first, so a refusal leaves the old ones as they are.
                            let next = if now == Some(1) { 2 } else { 1 };
                            let with = HOT_KEY_MODIFIERS(msg.wParam.0 as u32) | MOD_NOREPEAT;
                            let done = release || RegisterHotKey(None, next, with, msg.lParam.0 as u32).is_ok();
                            if done {
                                if let Some(id) = now {
                                    let _ = UnregisterHotKey(None, id);
                                }
                                now = (!release).then_some(next);
                            }
                            let _ = tell.send(done);
                        }
                        _ => {}
                    }
                }
            }
        });
        Hotkey { thread: thread.recv().unwrap_or(0), answer, held: Cell::new(None) }
    }

    /// `None` releases the keys. False: Windows refused, and the earlier keys still work.
    pub fn set(&self, keys: Option<Keys>) -> bool {
        if keys == self.held.get() {
            return true;
        }
        let (with, key) = keys.map_or((0, 0), |k| ((MOD_SHIFT | if k.alt { MOD_ALT } else { MOD_CONTROL }).0, k.key));
        let sent = unsafe { PostThreadMessageW(self.thread, CHANGE_KEYS, WPARAM(with as usize), LPARAM(key as isize)) };
        let done = sent.is_ok() && self.answer.recv().unwrap_or(false);
        if done {
            self.held.set(keys);
        }
        done
    }

    pub fn is_held(&self) -> bool {
        self.held.get().is_some()
    }
}

/// What is held down while a key event is handled. Asked from Windows, because the typed character
/// depends on the keyboard layout.
pub fn pressed() -> Pressed {
    let down = |key: u16| unsafe { GetKeyState(key as i32) } < 0;
    Pressed {
        shift: down(VK_SHIFT.0),
        ctrl: down(VK_CONTROL.0),
        alt: down(VK_MENU.0),
        win: down(VK_LWIN.0) || down(VK_RWIN.0),
        key: (0..=u8::MAX).find(|key| shortcut::usable(*key) && down(*key as u16)),
    }
}

/// What the black screen says.
pub struct DarkText {
    pub sentence: String,
    /// Whether a sound tells when it is over.
    pub sound: bool,
}

/// Every screen black, with the sentence and the dots on one of them. Runs on a thread of its own,
/// so that it always ends in time, also while the rest of the app is busy. Dropping it closes it.
pub struct Dark {
    thread: u32,
    // While this is held, Windows gives the number of the thread to no other one.
    _handle: std::thread::JoinHandle<()>,
}

/// For the thread of a `Dark`: a screen changed or, with a 1, the user clicked; and the app wants it closed.
const SKIP_DARK: u32 = WM_APP;
const CLOSE_DARK: u32 = WM_APP + 1;

struct Scene {
    text: DarkText,
    /// The one window with the text.
    main: HWND,
    lit: usize,
    esc: bool,
}

thread_local! {
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
}

impl Dark {
    /// The text is on the screen of the window `near`. `on_end` hears true after the full time, and false if
    /// it was skipped or Windows refused. It does not run when this is dropped first.
    pub fn start(text: DarkText, near: isize, on_end: impl FnOnce(bool) + Send + 'static) -> Dark {
        let (tell_thread, thread) = channel();
        let handle = std::thread::spawn(move || {
            unsafe {
                // Makes the queue of this thread, so that no message to it gets lost.
                let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
                let _ = tell_thread.send(GetCurrentThreadId());
            }
            if let Some(over) = turn_dark(text, HWND(near as *mut _)) {
                on_end(over);
            }
            // The key that skipped must not reach the app below, so it stays ours until it is up.
            for _ in 0..100 {
                if unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } >= 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = unsafe { UnregisterHotKey(None, 1) };
        });
        Dark { thread: thread.recv().unwrap_or(0), _handle: handle }
    }

    /// Stands for a black screen in tests, which must never make a real one.
    #[cfg(test)]
    pub fn none() -> Dark {
        Dark { thread: 0, _handle: std::thread::spawn(|| ()) }
    }
}

impl Drop for Dark {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread, CLOSE_DARK, WPARAM(0), LPARAM(0)) };
    }
}

/// Returns after the black is gone: true if the time was over, `None` if the app closed it.
fn turn_dark(text: DarkText, near: HWND) -> Option<bool> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        unsafe { &mut *(list.0 as *mut Vec<HMONITOR>) }.push(m);
        true.into()
    }
    let mut windows: Vec<HWND> = Vec::new();
    let result = unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(dark_window),
            lpszClassName: w!("TasksteadyDark"),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        // Fails the second time, because it is there already.
        RegisterClassW(&class);
        let main = MonitorFromWindow(near, MONITOR_DEFAULTTOPRIMARY);
        let mut screens: Vec<HMONITOR> = Vec::new();
        let _ = EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut screens as *mut _ as isize));
        let esc = RegisterHotKey(None, 1, MOD_NOREPEAT, VK_ESCAPE.0 as u32).is_ok();
        SCENE.set(Some(Scene { text, main: HWND::default(), lit: 1, esc }));
        for m in screens {
            let Some(r) = screen(m).map(|i| to_rect(i.rcMonitor)) else { continue };
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let title = w!("Tasksteady dark screen");
            let made = CreateWindowExW(ex, w!("TasksteadyDark"), title, WS_POPUP, r.x, r.y, r.w, r.h, None, None, None, None);
            let Ok(h) = made else { continue };
            if m == main {
                SCENE.with_borrow_mut(|s| s.iter_mut().for_each(|s| s.main = h));
            }
            windows.push(h);
        }
        let readable = SCENE.with_borrow(|s| s.as_ref().is_some_and(|s| !s.main.is_invalid()));
        if readable { stay_dark(&windows) } else { Some(false) }
    };
    for h in windows {
        let _ = unsafe { DestroyWindow(h) };
    }
    SCENE.set(None);
    result
}

unsafe fn stay_dark(windows: &[HWND]) -> Option<bool> {
    unsafe {
        let on_top = |flags| {
            for h in windows {
                let _ = SetWindowPos(*h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | flags);
            }
        };
        on_top(SWP_SHOWWINDOW);
        let start = Instant::now();
        let timer = SetTimer(None, 0, 1000, None);
        // Runs after a click.
        let mut leaving = 0;
        let mut msg = MSG::default();
        let result = loop {
            if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                break Some(false);
            }
            match msg.message {
                WM_TIMER if leaving != 0 && msg.wParam.0 == leaving => break Some(false),
                WM_TIMER if msg.hwnd.is_invalid() => {
                    // By the clock, because Windows may leave a timer message out. It may also come a little early.
                    let passed = (start.elapsed() + Duration::from_millis(50)).as_secs() as usize;
                    if passed >= eyes::BREAK as usize {
                        break Some(true);
                    }
                    light(passed + 1);
                    // A message from Windows may have come above.
                    on_top(SET_WINDOW_POS_FLAGS(0));
                }
                // The second half of a double-click must not reach the app below, so the black waits for it.
                SKIP_DARK if msg.wParam.0 == 1 && leaving == 0 => {
                    leaving = SetTimer(None, 0, GetDoubleClickTime(), None);
                    if leaving == 0 {
                        break Some(false);
                    }
                }
                WM_HOTKEY | SKIP_DARK => break Some(false),
                CLOSE_DARK => break None,
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        };
        let _ = KillTimer(None, timer);
        if leaving != 0 {
            let _ = KillTimer(None, leaving);
        }
        result
    }
}

/// Lights the dots up to `lit` and repaints only those that change.
unsafe fn light(lit: usize) {
    let Some((h, from)) = SCENE.with_borrow_mut(|s| s.as_mut().map(|s| (s.main, std::mem::replace(&mut s.lit, lit)))) else { return };
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut r);
        for dot in &eyes::dots(r.right, r.bottom)[from.min(lit)..lit] {
            let _ = InvalidateRect(Some(h), Some(&dot_area(dot)), true);
        }
    }
}

fn dot_area(d: &Dot) -> RECT {
    let half = d.r * 2;
    RECT { left: d.x - half, top: d.y - half, right: d.x + half, bottom: d.y + half }
}

unsafe extern "system" fn dark_window(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // Not when the button goes down: then its way up would arrive in the app below.
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_DISPLAYCHANGE => {
                let clicked = (msg != WM_DISPLAYCHANGE) as usize;
                let _ = PostThreadMessageW(GetCurrentThreadId(), SKIP_DARK, WPARAM(clicked), LPARAM(0));
                LRESULT(0)
            }
            WM_SETCURSOR => {
                SetCursor(None);
                LRESULT(1)
            }
            WM_PAINT => {
                let (mut ps, mut r) = (PAINTSTRUCT::default(), RECT::default());
                let _ = GetClientRect(h, &mut r);
                let dc = BeginPaint(h, &mut ps);
                SCENE.with_borrow(|s| {
                    if let Some(s) = s.as_ref().filter(|s| s.main == h) {
                        draw_dark(dc, r.right, r.bottom, s);
                    }
                });
                let _ = EndPaint(h, &ps);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

/// Colours are blue, green, red, as Windows wants them.
unsafe fn draw_dark(dc: HDC, w: i32, h: i32, scene: &Scene) {
    // All sizes follow the screen, so its scale does not matter.
    let size = |px: f32| (px * w.min(h) as f32 / 1080.0).round() as i32;
    let write = |text: &str, face: PCWSTR, height: i32, colour: u32, at: RECT, more: DRAW_TEXT_FORMAT| unsafe {
        let (set, out, clip) = (DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS);
        let font = CreateFontW(-height, 0, 0, 0, 400, 0, 0, 0, set, out, clip, ANTIALIASED_QUALITY, 0, face);
        let old = SelectObject(dc, font.into());
        SetTextColor(dc, COLORREF(colour));
        let mut words: Vec<u16> = text.encode_utf16().collect();
        let mut at = at;
        DrawTextW(dc, &mut words, &mut at, DT_CENTER | DT_NOPREFIX | DT_NOCLIP | more);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        at.bottom - at.top
    };
    unsafe { SetBkMode(dc, TRANSPARENT) };
    let row = |top: i32| RECT { left: w / 5, top, right: w * 4 / 5, bottom: h };
    // The last flag also breaks a single word that is too long for a line.
    let wrap = DT_WORDBREAK | DT_EDITCONTROL;
    let (face, big) = (w!("Segoe UI Semibold"), size(40.0));
    let high = write(&scene.text.sentence, face, big, 0, row(0), wrap | DT_CALCRECT);
    write(&scene.text.sentence, face, big, 0xf4f4ee, row(h * 35 / 100 - high), wrap);
    let far = "Look at something at least 20 feet (6 metres) away.";
    write(far, w!("Segoe UI"), size(22.0), 0xccccb9, row(h * 38 / 100), wrap);
    let end = if scene.text.sound { "A soft sound tells you when to look back." } else { "Your screen comes back by itself." };
    let way = if scene.esc { "Esc or click to skip." } else { "Click to skip." };
    write(&format!("{end} {way}"), w!("Segoe UI"), size(17.0), 0xa5a58f, row(h * 82 / 100), wrap);
    let dots = eyes::dots(w, h);
    for (i, dot) in dots.iter().enumerate() {
        let colour = if i >= scene.lit { 0x36351f } else if i + 1 == dots.len() { 0xa8e9ff } else { 0xc5c78c };
        // Circles of Windows have rough edges, this character has not. It fills 73% of its height.
        let height = (dot.r as f32 * 2.0 / 0.73).round() as i32;
        write("●", w!("Segoe UI Symbol"), height, colour, dot_area(dot), DT_VCENTER | DT_SINGLELINE);
    }
}

pub struct Presence {
    /// Also when a screen saver runs.
    pub locked: bool,
    /// An app fills the screen, or a presentation runs.
    pub full: bool,
    /// Since the last key or mouse.
    pub idle: Duration,
}

/// A maximized window can also cover its whole screen, but it keeps the style of its title bar.
fn fills_screen(window: Rect, screen: Rect, style: u32, class: &str) -> bool {
    let (w, s) = (window, screen);
    let covers = w.x <= s.x && w.y <= s.y && w.x + w.w >= s.x + s.w && w.y + w.h >= s.y + s.h;
    covers && style & WS_CAPTION.0 != WS_CAPTION.0 && !["Progman", "WorkerW"].contains(&class)
}

/// Windows itself reports a full screen only on the main screen.
fn front_fills_screen() -> bool {
    unsafe {
        let h = GetForegroundWindow();
        let (mut r, mut class) = (RECT::default(), [0u16; 64]);
        let Some(s) = screen(MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY)) else { return false };
        if GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        let long = GetClassNameW(h, &mut class) as usize;
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        fills_screen(to_rect(r), to_rect(s.rcMonitor), style, &String::from_utf16_lossy(&class[..long]))
    }
}

pub fn presence() -> Presence {
    let state = unsafe { SHQueryUserNotificationState() }.ok();
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let known = unsafe { GetLastInputInfo(&mut last) }.as_bool();
    // The count of Windows starts again after 49 days.
    let idle = if known { unsafe { GetTickCount() }.wrapping_sub(last.dwTime) } else { 0 };
    Presence {
        locked: state == Some(QUNS_NOT_PRESENT),
        full: [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].map(Some).contains(&state)
            || front_fills_screen(),
        idle: Duration::from_millis(idle as u64),
    }
}

/// True for the first program that uses `name`. A later one wakes the first, which then calls `on_second`.
pub fn claim_single_instance(name: &str, on_second: impl Fn() + Send + 'static) -> bool {
    unsafe {
        // Kept in a variable: freeing it could change what `GetLastError` says.
        let full = HSTRING::from(format!("Local\\{name}"));
        let Ok(event) = CreateEventW(None, false, false, &full) else { return true };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // The user started this program, so it may let the first one come to the front.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
            return false;
        }
        let event = event.0 as isize;
        std::thread::spawn(move || {
            while WaitForSingleObject(HANDLE(event as *mut _), INFINITE) == WAIT_OBJECT_0 {
                on_second();
            }
        });
        true
    }
}

/// Event name for `exe`, hashed with FNV-1a 64-bit so long paths stay under Windows object name limits.
pub fn quit_event_name(exe: &std::path::Path) -> String {
    let hash = tasksteady::db::fnv1a64(&exe.to_string_lossy().to_lowercase());
    format!("Local\\Tasksteady quit {hash:016x}")
}

/// Calls `on_quit` when the installer asks this copy to close before it replaces the file. It finds the copy
/// by the path of the program, see tools/installer.iss.
pub fn on_quit_request(on_quit: impl Fn() + Send + 'static) {
    let Ok(exe) = std::env::current_exe() else { return };
    let name = HSTRING::from(quit_event_name(&exe));
    unsafe {
        let Ok(event) = CreateEventW(None, false, false, &name) else { return };
        let event = event.0 as isize;
        std::thread::spawn(move || {
            if WaitForSingleObject(HANDLE(event as *mut _), INFINITE) == WAIT_OBJECT_0 {
                on_quit();
            }
        });
    }
}

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn autostart_enabled() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("Tasksteady"), RRF_RT_REG_SZ, None, None, None) }.is_ok()
}

pub fn autostart(on: bool) -> std::io::Result<()> {
    let result = if on {
        let command = HSTRING::from(format!("\"{}\" {}", std::env::current_exe()?.display(), crate::QUIET));
        let bytes = (command.len() + 1) * 2;
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, RUN, w!("Tasksteady"), REG_SZ.0, Some(command.as_ptr() as _), bytes as u32) }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, w!("Tasksteady")) }
    };
    result.ok().map_err(Into::into)
}

/// Asks a web server for a page, encrypted, and returns where it sends the visitor instead. Does not go there.
/// Carries no cookies and nothing about the user. Gives up after 10 seconds, so it belongs on its own thread.
pub fn redirect_of(host: &str, path: &str) -> Result<String, String> {
    struct Handle(*mut std::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let handle = |h: *mut std::ffi::c_void| {
        if h.is_null() { Err(windows::core::Error::from(unsafe { GetLastError() })) } else { Ok(Handle(h)) }
    };
    let ask = || unsafe {
        let session = handle(WinHttpOpen(w!("Tasksteady"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        // Finding the server, connecting, sending and waiting each have their own limit.
        WinHttpSetTimeouts(session.0, 2500, 2500, 2500, 2500)?;
        let server = handle(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = WinHttpOpenRequest(server.0, w!("HEAD"), &HSTRING::from(path), None, None, std::ptr::null(), WINHTTP_FLAG_SECURE);
        let request = handle(request)?;
        let off = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&off.to_ne_bytes()))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        // Fails when there is no such line, and when it is longer than any address of a release.
        let mut text = [0u16; 512];
        let mut bytes = size_of_val(&text) as u32;
        let to = Some(text.as_mut_ptr().cast());
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_LOCATION, None, to, &mut bytes, std::ptr::null_mut())?;
        Ok(String::from_utf16_lossy(&text[..bytes as usize / 2]))
    };
    ask().map_err(|e: windows::core::Error| e.to_string())
}

/// True once the process has ended, or if there is none. False if it still runs after `limit`.
pub fn wait_for_end(process: u32, limit: std::time::Duration) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) else { return true };
        let ended = WaitForSingleObject(process, limit.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(process);
        ended
    }
}

/// Opens a folder, file or web page with the program Windows uses for it.
pub fn open(target: &std::ffi::OsStr) -> bool {
    // By its documentation, a value above 32 means success.
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL) }.0 as isize > 32
}

pub fn play_done_sound() {
    let _ = unsafe { MessageBeep(MB_ICONASTERISK) };
}

/// Shows an error without blocking the app. One at a time.
pub fn alert(text: String) {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if !OPEN.swap(true, Ordering::Relaxed) {
        std::thread::spawn(move || {
            unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Tasksteady"), MB_ICONWARNING | MB_SETFOREGROUND) };
            OPEN.store(false, Ordering::Relaxed);
        });
    }
}

/// Used before the first window exists, so it waits for the answer.
pub fn ask(text: &str) -> bool {
    let style = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND;
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Tasksteady"), style) == IDYES }
}

pub fn tell(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Tasksteady"), MB_ICONWARNING | MB_SETFOREGROUND) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn quit_event_name_matches_installer_hash() {
        let exe = Path::new(r"C:\Users\Demo\AppData\Local\Programs\Tasksteady\tasksteady.exe");
        assert_eq!(quit_event_name(exe), "Local\\Tasksteady quit 396cf0f67bd5495c");
    }

    #[test]
    fn quit_event_name_ignores_case() {
        let lower = Path::new(r"c:\users\demo\appdata\local\programs\tasksteady\tasksteady.exe");
        let upper = Path::new(r"C:\USERS\DEMO\APPDATA\LOCAL\PROGRAMS\TASKSTEADY\TASKSTEADY.EXE");
        assert_eq!(quit_event_name(lower), quit_event_name(upper));
    }

    #[test]
    fn quit_event_name_is_short_for_deep_paths() {
        let deep = format!(r"C:\{}\tasksteady.exe", "a".repeat(300));
        assert!(quit_event_name(Path::new(&deep)).len() < 45);
    }

    #[test]
    fn a_window_without_a_title_bar_over_a_whole_screen_fills_it() {
        let second = Rect { x: -1360, y: 117, w: 1360, h: 768 };
        assert!(fills_screen(second, second, WS_POPUP.0, "Chrome_WidgetWin_1"));
        let maximized = Rect { x: -1368, y: 109, w: 1376, h: 784 };
        assert!(!fills_screen(maximized, second, WS_CAPTION.0, "Chrome_WidgetWin_1"), "maximized, on a screen without taskbar");
        let smaller = Rect { h: 720, ..second };
        assert!(!fills_screen(smaller, second, WS_POPUP.0, "Chrome_WidgetWin_1"));
        for desktop in ["Progman", "WorkerW"] {
            assert!(!fills_screen(second, second, WS_POPUP.0, desktop));
        }
    }

    #[test]
    fn a_refused_shortcut_leaves_the_old_one_working() {
        let (f10, f11) = (Keys { alt: true, key: 0x79 }, Keys { alt: true, key: 0x7a });
        let (first, second) = (Hotkey::start(|| {}), Hotkey::start(|| {}));
        assert!(first.set(Some(f10)));
        assert!(second.set(Some(f11)));
        assert!(!second.set(Some(f10)), "the first one has it");
        assert!(!first.set(Some(f11)), "the second one still has its old keys");
        assert!(second.set(None));
        assert!(first.set(Some(f11)), "released keys are free");
        assert!(second.set(Some(f10)), "the keys before are free as well");
    }

    #[test]
    fn waiting_ends_with_the_process() {
        let mut child = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        assert!(wait_for_end(child.id(), Duration::from_secs(10)));
        child.wait().unwrap();
        assert!(!wait_for_end(std::process::id(), Duration::from_millis(50)));
    }

    #[test]
    fn presence_answers_on_this_computer() {
        // A server without a screen may count as locked; only the time has to make sense.
        use windows::Win32::System::SystemInformation::GetTickCount64;
        let idle = presence().idle;
        assert!(idle <= Duration::from_millis(unsafe { GetTickCount64() }), "not longer than Windows runs");
    }

    /// How long the black stays after these messages. It has no windows here.
    fn leaves_after(messages: &[(u32, usize)]) -> Duration {
        let (tell, thread) = std::sync::mpsc::channel();
        let dark = std::thread::spawn(move || unsafe {
            let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
            tell.send(GetCurrentThreadId()).unwrap();
            stay_dark(&[])
        });
        let (thread, start) = (thread.recv().unwrap(), std::time::Instant::now());
        for (message, clicked) in messages {
            unsafe { PostThreadMessageW(thread, *message, WPARAM(*clicked), LPARAM(0)) }.unwrap();
        }
        assert_eq!(dark.join().unwrap(), Some(false));
        start.elapsed()
    }

    #[test]
    fn the_black_also_takes_the_second_click_of_a_double_click() {
        let double = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
        assert!(leaves_after(&[(SKIP_DARK, 1)]) > double * 3 / 4, "it waits for the second click");
        assert!(leaves_after(&[(SKIP_DARK, 1), (SKIP_DARK, 1)]) < double / 2, "which ends it at once");
        assert!(leaves_after(&[(SKIP_DARK, 0)]) < double / 2, "a changed screen does too");
        assert!(leaves_after(&[(WM_HOTKEY, 0)]) < double / 2, "and Esc");
    }

    /// Turns every screen black. Run by hand: cargo test --bins show_the_dark_screen -- --ignored --nocapture
    #[test]
    #[ignore = "turns every screen black for 20 seconds"]
    fn show_the_dark_screen() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn SetProcessDpiAwarenessContext(context: isize) -> i32;
        }
        // Real pixels, as the app has them.
        unsafe { SetProcessDpiAwarenessContext(-4) };
        let sentence = std::env::var("SENTENCE").unwrap_or_else(|_| "Find the farthest thing you can see.".into());
        let (tell, ended) = std::sync::mpsc::channel();
        let start = std::time::Instant::now();
        // This thread sleeps in `recv`, as a busy interface would.
        let dark = Dark::start(DarkText { sentence, sound: true }, foreground(), move |over| tell.send(over).unwrap());
        let over = ended.recv_timeout(Duration::from_secs(25)).expect("it always ends");
        println!("over: {over}, after {:.1} s", start.elapsed().as_secs_f32());
        while !dark._handle.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Prints what Windows says about the user for 10 seconds. Changes nothing.
    #[test]
    #[ignore = "only prints"]
    fn show_the_presence() {
        for _ in 0..10 {
            let p = presence();
            println!("locked {}, full {}, idle {:.1} s", p.locked, p.full, p.idle.as_secs_f32());
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}
