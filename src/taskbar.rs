//! Hält den Platz in der Taskleiste, solange clipper minimiert ist. Das richtige Fenster ist dann weg, weil sein
//! Browser sonst Speicher belegt, und ohne Platzhalter sähe es aus, als hätte sich clipper von selbst geschlossen.

#[cfg(not(windows))]
pub fn hold(_open: impl Fn() + 'static + Send) {}
#[cfg(not(windows))]
pub fn release() {}

#[cfg(windows)]
pub use platform::{hold, release};

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;
    use std::ptr::{null, null_mut};
    use std::sync::Once;
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::w;

    const CLASS: *const u16 = w!("clipper-taskbar");

    static CURRENT: AtomicIsize = AtomicIsize::new(0);

    thread_local! {
        static OPEN: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }

    /// Minimierter Platzhalter, `open` holt die Oberfläche zurück.
    pub fn hold(open: impl Fn() + 'static + Send) {
        std::thread::spawn(move || {
            OPEN.set(Some(Box::new(open)));
            unsafe { run() }
        });
    }

    pub fn release() {
        let window = CURRENT.swap(0, Ordering::Relaxed);
        if window != 0 {
            unsafe { PostMessageW(window as HWND, WM_CLOSE, 0, 0) };
        }
    }

    unsafe extern "system" fn handle(window: HWND, event: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match event {
            // Jemand will ihn öffnen. Er selbst bleibt zu, bis die Oberfläche da ist.
            WM_QUERYOPEN => {
                OPEN.with_borrow(|open| open.iter().for_each(|open| open()));
                0
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                0
            }
            _ => unsafe { DefWindowProcW(window, event, w, l) },
        }
    }

    unsafe fn run() {
        static REGISTER: Once = Once::new();
        unsafe {
            REGISTER.call_once(|| {
                // Unter dieser Nummer legt Tauri das Symbol im Programm ab.
                let icon = LoadIconW(GetModuleHandleW(null()), IDI_APPLICATION);
                RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(handle), lpszClassName: CLASS, hIcon: icon, ..std::mem::zeroed() });
            });
            let window = CreateWindowExW(
                0, CLASS, w!("clipper"), WS_OVERLAPPEDWINDOW | WS_MINIMIZE, CW_USEDEFAULT, 0, CW_USEDEFAULT, 0, null_mut(), null_mut(), null_mut(), null(),
            );
            if window.is_null() {
                return;
            }
            release();
            CURRENT.store(window as isize, Ordering::Relaxed);
            ShowWindow(window, SW_SHOWMINNOACTIVE);

            let mut event = std::mem::zeroed();
            while GetMessageW(&mut event, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&event);
            }
            let _ = CURRENT.compare_exchange(window as isize, 0, Ordering::Relaxed, Ordering::Relaxed);
        }
    }
}
