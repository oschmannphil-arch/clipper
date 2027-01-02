//! Kleine Einblendung über dem Spiel. Ein schlichtes Windows-Fenster statt WebView, damit im
//! Hintergrund kein Browser läuft und die Meldung sofort da ist.

/// Was ein Klick auf die Einblendung tut. Ohne geht jeder Klick hindurch, das Spiel behält die Maus.
pub type OnClick = Option<Box<dyn FnOnce() + Send>>;

#[cfg(not(windows))]
pub fn show(message: &str, _on_click: OnClick) {
    crate::capture::log(&format!("Einblendung: {message}"));
}

#[cfg(windows)]
pub use platform::show;

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;
    use std::ptr::{null, null_mut};
    use std::sync::Once;
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::w;

    use super::OnClick;

    const CLASS: *const u16 = w!("clipper-overlay");
    const MILLISECONDS: u32 = 2600;
    const MILLISECONDS_CLICKABLE: u32 = 6000;
    // Farben als 0xBBGGRR
    const BACKGROUND: u32 = 0x382427;
    const GOLD: u32 = 0x45c1ff;
    const TEXT: u32 = 0xfbf0f3;

    static CURRENT: AtomicIsize = AtomicIsize::new(0);

    thread_local! {
        static MESSAGE: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
        static ON_CLICK: RefCell<OnClick> = const { RefCell::new(None) };
    }

    /// Zeigt die Meldung kurz an. Eine neue ersetzt die alte.
    pub fn show(message: &str, on_click: OnClick) {
        let message: Vec<u16> = message.encode_utf16().chain([0]).collect();
        std::thread::spawn(move || unsafe { run(message, on_click) });
    }

    fn scaled(value: i32, dpi: u32) -> i32 {
        value * dpi as i32 / 96
    }

    unsafe fn font(dpi: u32) -> HFONT {
        unsafe { CreateFontW(-scaled(17, dpi), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY as u32, 0, w!("Segoe UI")) }
    }

    pub(super) unsafe fn paint(dc: HDC, area: RECT, dpi: u32, message: &[u16]) {
        unsafe {
            for (color, right) in [(BACKGROUND, area.right), (GOLD, scaled(5, dpi))] {
                let brush = CreateSolidBrush(color);
                FillRect(dc, &RECT { right, ..area }, brush);
                DeleteObject(brush);
            }
            let font = font(dpi);
            let before = SelectObject(dc, font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, TEXT);
            let mut text = RECT { left: scaled(21, dpi), ..area };
            DrawTextW(dc, message.as_ptr(), -1, &mut text, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
            SelectObject(dc, before);
            DeleteObject(font);
        }
    }

    unsafe extern "system" fn handle(window: HWND, event: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            match event {
                WM_PAINT => {
                    let mut info = std::mem::zeroed();
                    let dc = BeginPaint(window, &mut info);
                    let mut area = std::mem::zeroed();
                    GetClientRect(window, &mut area);
                    MESSAGE.with_borrow(|message| paint(dc, area, GetDpiForWindow(window), message));
                    EndPaint(window, &info);
                    0
                }
                WM_LBUTTONUP => {
                    if let Some(action) = ON_CLICK.take() {
                        action();
                    }
                    DestroyWindow(window) as LRESULT
                }
                WM_TIMER => DestroyWindow(window) as LRESULT,
                WM_DESTROY => {
                    PostQuitMessage(0);
                    0
                }
                _ => DefWindowProcW(window, event, w, l),
            }
        }
    }

    unsafe fn run(message: Vec<u16>, on_click: OnClick) {
        static REGISTER: Once = Once::new();
        unsafe {
            REGISTER.call_once(|| {
                let hand = LoadCursorW(null_mut(), IDC_HAND);
                let class = WNDCLASSW { lpfnWndProc: Some(handle), lpszClassName: CLASS, hCursor: hand, ..std::mem::zeroed() };
                RegisterClassW(&class);
            });
            // Auf dem Bildschirm, auf dem gerade gespielt wird.
            let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(monitor, &mut info);
            let screen = info.rcMonitor;

            let through = if on_click.is_some() { 0 } else { WS_EX_TRANSPARENT };
            let style = WS_EX_LAYERED | through | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let window = CreateWindowExW(
                style, CLASS, message.as_ptr(), WS_POPUP, screen.left, screen.top, 1, 1, null_mut(), null_mut(), null_mut(), null(),
            );
            if window.is_null() {
                return;
            }
            let dpi = GetDpiForWindow(window);
            let mut text: RECT = std::mem::zeroed();
            let dc = GetDC(window);
            let font = font(dpi);
            let before = SelectObject(dc, font);
            DrawTextW(dc, message.as_ptr(), -1, &mut text, DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
            SelectObject(dc, before);
            DeleteObject(font);
            ReleaseDC(window, dc);
            let (width, height, margin) = (text.right + scaled(39, dpi), scaled(50, dpi), scaled(24, dpi));
            MESSAGE.set(message);
            let milliseconds = if on_click.is_some() { MILLISECONDS_CLICKABLE } else { MILLISECONDS };
            ON_CLICK.set(on_click);

            // Die Meldung soll nicht selbst im Clip landen.
            SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
            SetLayeredWindowAttributes(window, 0, 245, LWA_ALPHA);
            let round = DWMWCP_ROUND;
            DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&raw const round).cast(), size_of_val(&round) as u32);
            let x = screen.right - width - margin;
            SetWindowPos(window, HWND_TOPMOST, x, screen.top + margin, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetTimer(window, 1, milliseconds, None);
            let previous = CURRENT.swap(window as isize, Ordering::Relaxed);
            if previous != 0 {
                PostMessageW(previous as HWND, WM_CLOSE, 0, 0);
            }

            let mut event = std::mem::zeroed();
            while GetMessageW(&mut event, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&event);
            }
            let _ = CURRENT.compare_exchange(window as isize, 0, Ordering::Relaxed, Ordering::Relaxed);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn paints_bar_and_text() {
            let (w, h) = (300, 50);
            let message: Vec<u16> = "Clip gespeichert".encode_utf16().chain([0]).collect();
            unsafe {
                let screen = GetDC(null_mut());
                let dc = CreateCompatibleDC(screen);
                let bitmap = CreateCompatibleBitmap(screen, w, h);
                SelectObject(dc, bitmap);
                paint(dc, RECT { left: 0, top: 0, right: w, bottom: h }, 96, &message);
                assert_eq!(GetPixel(dc, 2, 25), GOLD);
                assert_eq!(GetPixel(dc, 295, 2), BACKGROUND);
                let bright = (0..w).flat_map(|x| (0..h).map(move |y| (x, y)));
                let bright = bright.filter(|(x, y)| GetPixel(dc, *x, *y) & 0xff > 0xd0 && *x > 10).count();
                assert!(bright > 100, "{bright} helle Punkte");
            }
        }
    }
}
