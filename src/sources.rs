//! Was aufgenommen werden kann: Bildschirme, Fenster und das laufende Spiel.
use serde::Serialize;

use crate::settings::Source;
use crate::text::say;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Grab {
    Screen { handle: isize, primary: bool },
    Window { handle: isize },
    /// Hauptbildschirm, solange ein Spiel ihn im exklusiven Vollbild für sich allein hat.
    Exclusive,
}

#[derive(Clone, Debug, Serialize)]
pub struct Monitor {
    pub name: String,
    pub rect: Rect,
    pub primary: bool,
    #[serde(skip)]
    pub handle: isize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Window {
    pub title: String,
    /// Voller Pfad, in der Oberfläche zählt nur der Dateiname.
    pub exe: String,
    #[serde(skip)]
    pub handle: isize,
    #[serde(skip)]
    pub pid: u32,
    #[serde(skip)]
    pub rect: Rect,
    #[serde(skip)]
    pub minimized: bool,
}

#[derive(Clone, Debug)]
pub struct Target {
    pub grab: Grab,
    pub rect: Rect,
    /// Prozess, dessen Ton die Spielspur bekommt.
    pub pid: Option<u32>,
    /// Ordner in der Bibliothek.
    pub game: Option<String>,
}

impl PartialEq for Target {
    /// Verschieben ist egal, eine neue Größe braucht dagegen eine neue Aufnahme.
    fn eq(&self, other: &Self) -> bool {
        (&self.grab, self.rect.w, self.rect.h, self.pid) == (&other.grab, other.rect.w, other.rect.h, other.pid)
    }
}

/// Ist das Spiel, das gerade aufgenommen wird, auch im Vordergrund?
pub fn in_front(target: &Target) -> bool {
    target.game.is_some() && platform::foreground().is_some_and(|w| target.pid.is_none_or(|pid| pid == w.pid))
}

/// Merkt sich das laufende Spiel, auch wenn gerade ein anderes Fenster vorne ist.
#[derive(Default)]
pub struct Watcher {
    game: Option<(Window, String)>,
    /// Wie oft in Folge ein anderes Fenster den ganzen Bildschirm füllte.
    covered: u32,
}

impl Watcher {
    fn update_game(&mut self, own: &[String]) {
        if let Some((window, _)) = &mut self.game {
            match platform::refresh(window) {
                Some(now) => *window = now,
                None => self.game = None,
            }
        }
        if let Some(front) = platform::foreground() {
            let fullscreen = platform::monitors().iter().any(|m| m.rect == front.rect);
            // Beim Ausschneiden von Screenshots liegt kurz ein Fenster über allem. Das ist kein neues Spiel.
            let other = fullscreen && self.game.as_ref().is_some_and(|(game, _)| game.pid != front.pid);
            self.covered = if other { self.covered + 1 } else { 0 };
            let fullscreen = fullscreen && (!other || self.covered > 8);
            if let Some(name) = crate::games::detect(&front.exe, &front.title, fullscreen, own) {
                self.game = Some((front, name));
            }
        }
    }

    /// Ziel für die Einstellung, `None` heißt warten (kein Spiel, Fenster zu oder minimiert).
    pub fn resolve(&mut self, source: &Source, own: &[String]) -> Option<Target> {
        self.update_game(own);
        let mut target = self.choose(source)?;
        // shortcut: nur auf dem Hauptbildschirm, denn ddagrab zählt die anderen nicht wie Windows
        if platform::exclusive() && platform::monitors().iter().any(|m| m.primary && m.rect == target.rect) {
            target.grab = Grab::Exclusive;
        }
        Some(target)
    }

    fn choose(&self, source: &Source) -> Option<Target> {
        let game = self.game.as_ref().map(|(_, name)| name.clone());
        let screen = |monitor: Monitor| Target {
            grab: Grab::Screen { handle: monitor.handle, primary: monitor.primary },
            rect: monitor.rect,
            pid: None,
            game: game.clone(),
        };
        match source {
            Source::Auto | Source::Game => {
                if let Some((window, name)) = &self.game {
                    return window_target(window, Some(name.clone()));
                }
                if *source == Source::Game {
                    return None;
                }
                platform::monitors().into_iter().find(|m| m.primary).map(screen)
            }
            Source::Monitor { index } => {
                let mut monitors = platform::monitors();
                // Ein abgezogener Bildschirm soll nicht die ganze Aufnahme verhindern.
                let index = if *index < monitors.len() { *index } else { 0 };
                (!monitors.is_empty()).then(|| screen(monitors.swap_remove(index)))
            }
            Source::Window { exe, title } => {
                let windows: Vec<Window> = platform::windows()
                    .into_iter()
                    .filter(|w| crate::games::file_name(&w.exe).eq_ignore_ascii_case(exe))
                    .collect();
                let window = windows.iter().find(|w| w.title == *title).or(windows.first())?;
                let name = exe.strip_suffix(".exe").unwrap_or(exe).to_string();
                window_target(window, Some(game.unwrap_or(name)))
            }
        }
    }
}

fn window_target(window: &Window, game: Option<String>) -> Option<Target> {
    if window.minimized || window.rect.w < 64 || window.rect.h < 64 {
        return None;
    }
    // Windows 10 malt um einzeln aufgenommene Fenster einen gelben Rahmen. Füllt das Spiel den
    // Bildschirm, nehmen wir dort deshalb den Bildschirm.
    let full = platform::monitors().into_iter().find(|m| m.rect == window.rect);
    let grab = match full {
        Some(m) if !platform::BORDERLESS_WINDOW_CAPTURE() => Grab::Screen { handle: m.handle, primary: m.primary },
        _ => Grab::Window { handle: window.handle },
    };
    Some(Target { grab, rect: window.rect, pid: Some(window.pid), game })
}

#[cfg(windows)]
pub use platform::is_key_down;
pub use platform::{BORDERLESS_WINDOW_CAPTURE, monitors, refresh_rate, documents, steam_folder, windows};

#[cfg(windows)]
#[allow(non_snake_case)]
mod platform {
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;

    use windows_sys::Wdk::Graphics::Direct3D::D3DKMTCheckExclusiveOwnership;
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW};
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetClientRect, GetForegroundWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindow, IsWindowVisible, MONITORINFOF_PRIMARY, WS_EX_TOOLWINDOW,
    };
    use windows_sys::core::{PCWSTR, w};

    use super::{Monitor, Rect, Window, say};

    fn rect(r: RECT) -> Rect {
        Rect { x: r.left, y: r.top, w: (r.right - r.left).max(0) as u32, h: (r.bottom - r.top).max(0) as u32 }
    }

    fn text(buffer: &[u16]) -> String {
        let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }

    fn registry(root: HKEY, key: PCWSTR, value: PCWSTR) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut size = size_of_val(&buffer) as u32;
        let result = unsafe { RegGetValueW(root, key, value, RRF_RT_REG_SZ, null_mut(), buffer.as_mut_ptr().cast(), &mut size) };
        (result == 0).then(|| text(&buffer))
    }

    pub fn steam_folder() -> Option<std::path::PathBuf> {
        registry(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath")).map(Into::into)
    }

    /// Auch dann richtig, wenn OneDrive den Ordner verschoben hat.
    pub fn documents() -> Option<std::path::PathBuf> {
        let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Shell Folders");
        registry(HKEY_CURRENT_USER, key, w!("Personal")).map(Into::into)
    }

    /// Ab Windows 11 lässt sich der gelbe Aufnahmerahmen abschalten.
    pub fn BORDERLESS_WINDOW_CAPTURE() -> bool {
        static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *BUILD.get_or_init(|| {
            let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
            registry(HKEY_LOCAL_MACHINE, key, w!("CurrentBuildNumber")).and_then(|build| build.parse().ok()).unwrap_or(0)
        }) >= 20348
    }

    pub fn monitors() -> Vec<Monitor> {
        unsafe extern "system" fn add(handle: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> i32 {
            unsafe {
                let list = &mut *(list as *mut Vec<Monitor>);
                let mut info: MONITORINFOEXW = zeroed();
                info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
                if GetMonitorInfoW(handle, (&raw mut info).cast::<MONITORINFO>()) != 0 {
                    let r = rect(info.monitorInfo.rcMonitor);
                    list.push(Monitor {
                        name: say!("Bildschirm {} ({} × {})", "Display {} ({} × {})", list.len() + 1, r.w, r.h),
                        rect: r,
                        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                        handle: handle as isize,
                    });
                }
            }
            1
        }
        let mut list: Vec<Monitor> = Vec::new();
        unsafe { EnumDisplayMonitors(null_mut(), std::ptr::null(), Some(add), &raw mut list as LPARAM) };
        list
    }

    /// Hertz, 0 wenn unbekannt. Fragt den Treiber, also nicht laufend aufrufen.
    pub fn refresh_rate(monitor: &Monitor) -> u32 {
        unsafe {
            let mut info: MONITORINFOEXW = zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            let mut mode: DEVMODEW = zeroed();
            mode.dmSize = size_of::<DEVMODEW>() as u16;
            let ok = GetMonitorInfoW(monitor.handle as HMONITOR, (&raw mut info).cast::<MONITORINFO>()) != 0
                && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0;
            if ok { mode.dmDisplayFrequency } else { 0 }
        }
    }

    fn exe_of(pid: u32) -> String {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            let mut buffer = [0u16; 1024];
            let mut size = buffer.len() as u32;
            if !process.is_null() {
                let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut size);
                CloseHandle(process);
                if ok != 0 {
                    return text(&buffer);
                }
            }
            // Ein Spiel kann sich gegen Nachfragen schützen. Der Dateiname allein reicht im Vollbild auch.
            crate::audio::processes().into_iter().find(|(id, _, _)| *id == pid).map(|(_, _, name)| name).unwrap_or_default()
        }
    }

    fn describe(hwnd: HWND) -> Window {
        unsafe {
            let mut title = [0u16; 512];
            GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            // Nur der Inhalt ohne Titelleiste, genau den nimmt ffmpeg auf.
            let (mut bounds, mut corner): (RECT, POINT) = (zeroed(), zeroed());
            GetClientRect(hwnd, &mut bounds);
            ClientToScreen(hwnd, &mut corner);
            let inner = Rect { x: corner.x, y: corner.y, ..rect(bounds) };
            Window {
                title: text(&title),
                exe: exe_of(pid),
                handle: hwnd as isize,
                pid,
                rect: inner,
                minimized: IsIconic(hwnd) != 0,
            }
        }
    }

    pub fn windows() -> Vec<Window> {
        unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> i32 {
            unsafe {
                let list = &mut *(list as *mut Vec<Window>);
                let mut cloaked = 0u32;
                DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
                let tool = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
                if IsWindowVisible(hwnd) != 0 && cloaked == 0 && !tool {
                    let window = describe(hwnd);
                    if !window.title.is_empty() && window.pid != std::process::id() && !window.exe.is_empty() {
                        list.push(window);
                    }
                }
            }
            1
        }
        let mut list: Vec<Window> = Vec::new();
        unsafe { EnumWindows(Some(add), &raw mut list as LPARAM) };
        list
    }

    pub fn foreground() -> Option<Window> {
        let hwnd = unsafe { GetForegroundWindow() };
        (!hwnd.is_null()).then(|| describe(hwnd)).filter(|w| w.pid != std::process::id() && !w.exe.is_empty())
    }

    /// Aktueller Zustand eines bekannten Fensters, `None` wenn es zu ist.
    pub fn refresh(window: &Window) -> Option<Window> {
        let hwnd = window.handle as HWND;
        let now = (unsafe { IsWindow(hwnd) } != 0).then(|| describe(hwnd))?;
        (now.pid == window.pid).then_some(now)
    }

    /// Hat ein Spiel einen Bildschirm ganz für sich? Im gewöhnlichen „optimierten“ Vollbild ist das nicht so.
    pub fn exclusive() -> bool {
        unsafe { D3DKMTCheckExclusiveOwnership() != 0 }
    }

    pub fn is_key_down(vk: i32) -> bool {
        unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
    }
}

/// Unter Linux gibt es nur Bildschirme, das reicht zum Entwickeln und Testen.
#[cfg(not(windows))]
#[allow(non_snake_case)]
mod platform {
    use super::{Monitor, Rect, Window, say};

    pub fn BORDERLESS_WINDOW_CAPTURE() -> bool {
        true
    }

    pub fn exclusive() -> bool {
        false
    }

    pub fn monitors() -> Vec<Monitor> {
        let output = std::process::Command::new("xdpyinfo").output().map(|o| o.stdout).unwrap_or_default();
        let output = String::from_utf8_lossy(&output);
        let size = output.lines().find_map(|l| l.trim().strip_prefix("dimensions:")?.split_whitespace().next());
        let size = size.and_then(|s| s.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
        size.map(|(w, h)| Monitor {
            name: say!("Bildschirm ({w} × {h})", "Display ({w} × {h})"),
            rect: Rect { x: 0, y: 0, w, h },
            primary: true,
            handle: 0,
        })
        .into_iter()
        .collect()
    }

    pub fn refresh_rate(_: &Monitor) -> u32 {
        60
    }

    pub fn windows() -> Vec<Window> {
        Vec::new()
    }

    pub fn foreground() -> Option<Window> {
        None
    }

    pub fn steam_folder() -> Option<std::path::PathBuf> {
        std::env::home_dir().map(|home| home.join(".steam/steam"))
    }

    pub fn documents() -> Option<std::path::PathBuf> {
        std::env::home_dir().map(|home| home.join("Documents"))
    }

    pub fn refresh(_: &Window) -> Option<Window> {
        None
    }
}
