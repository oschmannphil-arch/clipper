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
    /// Der Teil eines Bildschirms, an dem ein Fenster gerade liegt. `crop` ist, was links, oben, rechts und unten wegfällt.
    Area { handle: isize, primary: bool, crop: [i32; 4] },
    /// Ein Spiel hat den Bildschirm im exklusiven Vollbild für sich allein und malt an Windows vorbei. Das Bild davon ist
    /// Glückssache: mal das Spiel, mal Schwarz, mal der Desktop dahinter mit allem, was dort offen ist.
    Exclusive,
}

/// Der Windows-Dienst „CaptureService“, ohne den es ab Windows 11 keine flüssige Aufnahme gibt. Optimierungs-Tools schalten ihn gern ab.
#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureService {
    On,
    Off,
    /// Eingeschaltet, aber das gilt erst nach einem Neustart.
    Restart,
}

/// `start` ist der Starttyp der Vorlage, `own` der des Dienstes, den Windows beim Anmelden daraus macht. 4 heißt abgeschaltet.
#[cfg_attr(not(windows), allow(dead_code))]
fn service_state(start: Option<u32>, own: Option<u32>) -> CaptureService {
    match (start, own) {
        (Some(4), _) => CaptureService::Off,
        (_, Some(4)) => CaptureService::Restart,
        _ => CaptureService::On,
    }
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

/// Antwortet ein Spiel nicht, etwa beim Laden, legt Windows ein eigenes Fenster „Keine Rückmeldung“ darüber. So ein Fenster
/// trägt hier diese Prozessnummer, die es sonst nicht gibt.
const GHOST: u32 = 0;

/// Ist das Spiel, das gerade aufgenommen wird, auch im Vordergrund?
pub fn in_front(target: &Target) -> bool {
    let is_game = |w: Window| target.pid.is_none_or(|pid| pid == w.pid || w.pid == GHOST && overlap(w.rect, target.rect));
    target.game.is_some() && platform::foreground().is_some_and(is_game)
}

/// Vom Bildschirm käme auch mit, was gerade vor dem Spiel liegt. Das geht keinen etwas an.
pub fn covered(target: &Target) -> bool {
    let Some(pid) = target.pid.filter(|_| matches!(target.grab, Grab::Screen { .. } | Grab::Area { .. })) else { return false };
    // Hat das Spiel den Fokus, liegt höchstens ein kleines Fenster oder ein Overlay davor, das auch der Spieler sieht.
    !in_front(target) && platform::above(pid).iter().any(|w| hides(*w, target.rect))
}

/// Nahm `old` das Spiel vom Bildschirm auf, und es ist gerade zu, minimiert oder ein anderes? Dann zeigt er schon etwas Fremdes.
pub fn left(old: &Target, now: Option<&Target>) -> bool {
    matches!(old.grab, Grab::Screen { .. } | Grab::Area { .. }) && old.pid.is_some() && now.is_none_or(|now| now.pid != old.pid)
}

/// Liegt `window` über mehr als einem Viertel von `rect`?
fn hides(window: Rect, rect: Rect) -> bool {
    let shared = |a: i32, a_size: u32, b: i32, b_size: u32| i64::from((a + a_size as i32).min(b + b_size as i32) - a.max(b)).max(0);
    let area = shared(window.x, window.w, rect.x, rect.w) * shared(window.y, window.h, rect.y, rect.h);
    area * 4 > i64::from(rect.w) * i64::from(rect.h)
}

/// Füllt ein Fenster den Bildschirm? Manche Spiele machen es absichtlich ein paar Punkte größer. Kleiner zählt nicht: Maximierte
/// Programme lassen zwei Punkte frei, wenn sich die Taskleiste versteckt.
fn fills(window: Rect, monitor: Rect) -> bool {
    let edge = |outside: i32| (-1..=4).contains(&outside);
    edge(monitor.x - window.x) && edge(monitor.y - window.y)
        && edge(window.x + window.w as i32 - monitor.x - monitor.w as i32)
        && edge(window.y + window.h as i32 - monitor.y - monitor.h as i32)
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
        if let Some(front) = platform::foreground().filter(|w| w.pid != GHOST) {
            let monitors = platform::monitors();
            let full = |window: &Window| monitors.iter().any(|m| fills(window.rect, m.rect));
            let other = self.game.as_ref().filter(|(game, _)| game.pid != front.pid);
            let name = crate::games::detect(&front.exe, &front.title, false, own);
            // Beim Ausschneiden von Screenshots liegt kurz ein Fenster über allem. Das ist kein neues Spiel.
            self.covered = if full(&front) && name.is_none() && other.is_some() { self.covered + 1 } else { 0 };
            let trusted = full(&front) && (other.is_none() || self.covered > 8);
            let name = name.or_else(|| crate::games::detect(&front.exe, &front.title, trusted, own));
            // Der Client von League of Legends liegt im selben Ordner wie das Spiel. Im Match ist er nicht gemeint.
            let client = !full(&front) && other.is_some_and(|(game, old)| full(game) && name.as_ref() == Some(old));
            if let Some(name) = name.filter(|_| !client) {
                self.game = Some((front, name));
            }
        }
    }

    /// Ziel für die Einstellung, `None` heißt warten (kein Spiel, Fenster zu oder minimiert).
    /// `hidden` sind Prozesse, bei denen die Aufnahme des Fensters nicht zeigt, was auf dem Bildschirm ist. Sie kommen von dort.
    pub fn resolve(&mut self, source: &Source, own: &[String], hidden: &[u32]) -> Option<Target> {
        self.update_game(own);
        let target = self.choose(source)?;
        // Den Bildschirm für sich hat immer das Programm im Vordergrund, auch wenn es nicht als Spiel erkannt ist.
        if platform::exclusive()
            && let Some(front) = platform::foreground().filter(|w| w.pid != GHOST)
            && overlap(front.rect, target.rect)
        {
            let name = || crate::games::file_name(&front.exe).trim_end_matches(".exe").to_string();
            let game = self.game.as_ref().filter(|(game, _)| game.pid == front.pid).map_or_else(name, |(_, name)| name.clone());
            return Some(Target { grab: Grab::Exclusive, pid: Some(front.pid), game: Some(game), ..target });
        }
        let screen = target.pid.filter(|pid| hidden.contains(pid)).and_then(|_| screen_behind(&target));
        Some(screen.unwrap_or(target))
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

/// Dasselbe Spiel, aber vom Bildschirm statt aus seinem Fenster. `None`, wenn das Fenster über den Rand ragt oder das Bild schon
/// von dort kommt.
pub fn screen_behind(target: &Target) -> Option<Target> {
    if !matches!(target.grab, Grab::Window { .. }) {
        return None;
    }
    platform::monitors().iter().find_map(|monitor| on_screen(target, monitor))
}

fn on_screen(target: &Target, &Monitor { rect: m, handle, primary, .. }: &Monitor) -> Option<Target> {
    let Rect { x, y, w, h } = target.rect;
    if fills(target.rect, m) {
        return Some(Target { grab: Grab::Screen { handle, primary }, rect: m, ..target.clone() });
    }
    let crop = [x - m.x, y - m.y, m.x + m.w as i32 - x - w as i32, m.y + m.h as i32 - y - h as i32];
    crop.iter().all(|edge| *edge >= 0).then(|| Target { grab: Grab::Area { handle, primary, crop }, ..target.clone() })
}

fn overlap(a: Rect, b: Rect) -> bool {
    let apart = |a: i32, a_size: u32, b: i32, b_size: u32| a + a_size as i32 <= b || b + b_size as i32 <= a;
    !apart(a.x, a.w, b.x, b.w) && !apart(a.y, a.h, b.y, b.h)
}

fn window_target(window: &Window, game: Option<String>) -> Option<Target> {
    if window.minimized || window.rect.w < 64 || window.rect.h < 64 {
        return None;
    }
    // Windows 10 malt um einzeln aufgenommene Fenster einen gelben Rahmen. Füllt das Spiel den
    // Bildschirm, nehmen wir dort deshalb den Bildschirm.
    let target = Target { grab: Grab::Window { handle: window.handle }, rect: window.rect, pid: Some(window.pid), game };
    let full = || screen_behind(&target).filter(|screen| matches!(screen.grab, Grab::Screen { .. }));
    let screen = (!platform::BORDERLESS_WINDOW_CAPTURE()).then(full).flatten();
    Some(screen.unwrap_or(target))
}

/// So merkt sich Windows den Haken „Vollbildoptimierungen deaktivieren“ in den Eigenschaften eines Programms. Ohne ihn
/// malt auch ein Spiel im Vollbild so, dass man es aufnehmen kann.
#[cfg(any(windows, test))]
const UNOPTIMIZED: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";

/// Gilt ein Haken bei `ticked` auch für `exe`? Programme vererben ihn an alles, was sie starten, und der Starter eines
/// Spiels liegt im selben Ordner oder darüber.
#[cfg(any(windows, test))]
fn inherits(exe: &str, ticked: &str) -> bool {
    let folder = ticked.rfind('\\').map_or(ticked, |end| &ticked[..=end]).to_lowercase();
    folder.contains('\\') && exe.to_lowercase().starts_with(&folder)
}

/// Was vom Eintrag bleibt, wenn der Haken weg ist.
#[cfg(any(windows, test))]
fn untick(layers: &str) -> Option<String> {
    let rest: Vec<&str> = layers.split_whitespace().filter(|flag| *flag != UNOPTIMIZED).collect();
    (rest.iter().any(|flag| *flag != "~")).then(|| rest.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ein Fenster auf dem zweiten Bildschirm: Ausgeschnitten wird vom Rand dieses Bildschirms aus.
    #[test]
    fn service_needs_a_restart_until_the_next_sign_in() {
        assert_eq!(service_state(Some(4), Some(4)), CaptureService::Off);
        assert_eq!(service_state(Some(4), Some(3)), CaptureService::Off);
        assert_eq!(service_state(Some(3), Some(4)), CaptureService::Restart);
        assert_eq!(service_state(Some(3), Some(3)), CaptureService::On);
        // Den Dienst gibt es nicht, oder er ist nicht lesbar: kein falscher Alarm
        assert_eq!(service_state(None, None), CaptureService::On);
    }

    #[test]
    fn a_window_is_cut_out_of_its_own_display() {
        let window = |x, y, w, h| Target { grab: Grab::Window { handle: 5 }, rect: Rect { x, y, w, h }, pid: Some(7), game: Some("Spiel".into()) };
        let second = Monitor { name: String::new(), rect: Rect { x: 2560, y: -100, w: 1920, h: 1080 }, primary: false, handle: 2 };
        let grab = |target| on_screen(&target, &second).map(|target| target.grab);
        assert_eq!(grab(window(2660, 0, 1280, 720)), Some(Grab::Area { handle: 2, primary: false, crop: [100, 100, 540, 260] }));
        assert_eq!(grab(window(2560, -100, 1920, 1080)), Some(Grab::Screen { handle: 2, primary: false }));
        assert_eq!(grab(window(2500, 0, 1280, 720)), None); // ragt auf den ersten
    }

    #[test]
    fn a_window_on_the_next_display_covers_nothing() {
        let screen = Rect { x: 0, y: 0, w: 2560, h: 1440 };
        assert!(!overlap(screen, Rect { x: 2560, y: 0, w: 1920, h: 1080 }));
        assert!(!overlap(Rect { x: -1920, y: 100, w: 1920, h: 1080 }, screen));
        assert!(overlap(screen, Rect { x: 2500, y: 1400, w: 800, h: 600 }));
        // Discord groß davor verdeckt das Spiel, ein kleines Video in der Ecke nicht.
        assert!(hides(Rect { x: 200, y: 100, w: 1400, h: 900 }, screen));
        assert!(!hides(Rect { x: 1900, y: 1000, w: 640, h: 360 }, screen));
        assert!(!hides(Rect { x: 2560, y: 0, w: 1920, h: 1440 }, screen));
    }

    #[test]
    fn a_game_one_pixel_larger_still_fills_the_display() {
        let screen = Rect { x: 0, y: 0, w: 1920, h: 1080 };
        assert!(fills(Rect { x: 0, y: 0, w: 1920, h: 1081 }, screen));
        assert!(fills(Rect { x: -1, y: -1, w: 1922, h: 1082 }, screen));
        assert!(!fills(Rect { x: 0, y: 0, w: 1920, h: 1078 }, screen));
        assert!(!fills(Rect { x: 1920, y: 0, w: 1920, h: 1080 }, screen));
    }

    #[test]
    fn finds_the_tick_that_makes_a_game_black() {
        let game = r"D:\Steam\steamapps\common\FPSAimTrainer\FPSAimTrainer\Binaries\Win64\FPSAimTrainer-Win64-Shipping.exe";
        assert!(inherits(game, game));
        assert!(inherits(game, r"d:\steam\steamapps\common\fpsaimtrainer\FPSAimTrainer.exe"));
        assert!(!inherits(game, r"D:\Steam\steamapps\common\Anderes Spiel\spiel.exe"));
        assert!(!inherits("FPSAimTrainer-Win64-Shipping.exe", "spiel.exe"));
        assert_eq!(untick("~ DISABLEDXMAXIMIZEDWINDOWEDMODE"), None);
        assert_eq!(untick("~ RUNASADMIN DISABLEDXMAXIMIZEDWINDOWEDMODE HIGHDPIAWARE").as_deref(), Some("~ RUNASADMIN HIGHDPIAWARE"));
    }
}

#[cfg(windows)]
pub use platform::is_key_down;
pub use platform::{BORDERLESS_WINDOW_CAPTURE, capture_service, documents, enable_capture_service, glance, monitors, optimize, refresh_rate, steam_folder, unoptimized, windows};

#[cfg(windows)]
#[allow(non_snake_case)]
mod platform {
    use std::mem::{size_of, zeroed};
    use std::ptr::null_mut;

    use windows_sys::Wdk::Graphics::Direct3D::D3DKMTCheckExclusiveOwnership;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA, HWND, LPARAM, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows_sys::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, ClientToScreen, CreateCompatibleDC, CreateDIBSection, DEVMODEW, DIB_RGB_COLORS, DeleteDC, DeleteObject,
        ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GdiFlush, GetDC, GetMonitorInfoW, HALFTONE, HDC, HMONITOR, MONITORINFO,
        MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegDeleteKeyValueW, RegEnumKeyExW,
        RegEnumValueW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetClassNameW, GetClientRect, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, MONITORINFOF_PRIMARY, SW_HIDE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TRANSPARENT,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::core::{PCWSTR, w};

    use super::{CaptureService, GHOST, Monitor, Rect, UNOPTIMIZED, Window, inherits, say, service_state, untick};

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

    const LAYERS: PCWSTR = w!("Software\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers");

    /// Programme, bei denen „Vollbildoptimierungen deaktivieren“ angehakt ist und das auch für das Spiel gilt.
    // shortcut: nur der Haken für den eigenen Benutzer, der für alle Benutzer bräuchte Administratorrechte
    pub fn unoptimized(pid: u32) -> Vec<String> {
        let exe = exe_of(pid);
        let mut list = Vec::new();
        unsafe {
            let mut key: HKEY = null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, LAYERS, 0, KEY_READ, &mut key) != 0 {
                return list;
            }
            for index in 0.. {
                let mut name = [0u16; 1024];
                let mut size = name.len() as u32;
                match RegEnumValueW(key, index, name.as_mut_ptr(), &mut size, null_mut(), null_mut(), null_mut(), null_mut()) {
                    0 if inherits(&exe, &text(&name)) => {
                        let flags = registry(HKEY_CURRENT_USER, LAYERS, name.as_ptr()).unwrap_or_default();
                        if flags.split_whitespace().any(|flag| flag == UNOPTIMIZED) {
                            list.push(text(&name));
                        }
                    }
                    0 | ERROR_MORE_DATA => {}
                    _ => break,
                }
            }
            RegCloseKey(key);
        }
        list
    }

    /// Nimmt den Haken weg. Es gilt ab dem nächsten Start des Spiels.
    pub fn optimize(ticked: &[String]) -> std::io::Result<()> {
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
        for exe in ticked {
            let name = wide(exe);
            let Some(flags) = registry(HKEY_CURRENT_USER, LAYERS, name.as_ptr()) else { continue };
            let result = match untick(&flags).map(|rest| wide(&rest)) {
                Some(rest) => unsafe {
                    RegSetKeyValueW(HKEY_CURRENT_USER, LAYERS, name.as_ptr(), REG_SZ, rest.as_ptr().cast(), size_of_val(&rest[..]) as u32)
                },
                None => unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, LAYERS, name.as_ptr()) },
            };
            if result != 0 {
                return Err(std::io::Error::from_raw_os_error(result as i32));
            }
        }
        Ok(())
    }

    const SERVICES: &str = "SYSTEM\\CurrentControlSet\\Services";

    fn start_type(service: &str) -> Option<u32> {
        let key: Vec<u16> = format!("{SERVICES}\\{service}\0").encode_utf16().collect();
        let (mut start, mut size) = (0u32, 4u32);
        let result = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), w!("Start"), RRF_RT_REG_DWORD, null_mut(), (&raw mut start).cast(), &mut size) };
        (result == 0).then_some(start)
    }

    pub fn capture_service() -> CaptureService {
        if !BORDERLESS_WINDOW_CAPTURE() {
            return CaptureService::On;
        }
        let mut own = None;
        unsafe {
            let path: Vec<u16> = format!("{SERVICES}\0").encode_utf16().collect();
            let mut key: HKEY = null_mut();
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) == 0 {
                for index in 0.. {
                    let mut name = [0u16; 256];
                    let mut size = name.len() as u32;
                    if RegEnumKeyExW(key, index, name.as_mut_ptr(), &mut size, null_mut(), null_mut(), null_mut(), null_mut()) != 0 {
                        break;
                    }
                    let name = text(&name);
                    // Dahinter steht eine Nummer, die bei jeder Anmeldung anders ist.
                    if name.starts_with("CaptureService_") {
                        // Von früheren Anmeldungen kann noch ein alter Eintrag übrig sein, einer, der an ist, reicht.
                        own = own.filter(|start| *start != 4).or_else(|| start_type(&name));
                    }
                }
                RegCloseKey(key);
            }
        }
        service_state(start_type("CaptureService"), own)
    }

    /// Windows fragt dabei nach Administratorrechten. Den Dienst des angemeldeten Benutzers kann niemand ändern, daher der Neustart.
    pub fn enable_capture_service() -> bool {
        let done = unsafe { ShellExecuteW(null_mut(), w!("runas"), w!("sc.exe"), w!("config CaptureService start= demand"), null_mut(), SW_HIDE) };
        done as isize > 32
            && (0..50).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(100));
                start_type("CaptureService") != Some(4)
            })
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
                minimized: IsIconic(hwnd) != 0 || !shown(hwnd),
            }
        }
    }

    /// Sichtbar und nicht auf einem anderen virtuellen Desktop?
    fn shown(hwnd: HWND) -> bool {
        unsafe {
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
            IsWindowVisible(hwnd) != 0 && cloaked == 0
        }
    }

    fn is_ghost(hwnd: HWND) -> bool {
        let mut class = [0u16; 16];
        unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
        text(&class) == "Ghost"
    }

    /// Was in `rect` auf dem Bildschirm gerade zu sehen ist, verkleinert auf `w` mal `h` Graustufen und ohne Mauszeiger.
    pub fn glance(rect: Rect, w: i32, h: i32) -> Option<Vec<u8>> {
        unsafe {
            let screen = GetDC(null_mut());
            let memory = CreateCompatibleDC(screen);
            let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..zeroed() };
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(memory, &BITMAPINFO { bmiHeader: head, ..zeroed() }, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            let before = SelectObject(memory, bitmap);
            SetStretchBltMode(memory, HALFTONE); // bildet Mittelwerte
            let done = StretchBlt(memory, 0, 0, w, h, screen, rect.x, rect.y, rect.w as i32, rect.h as i32, SRCCOPY) != 0;
            GdiFlush(); // erst danach stehen die Bildpunkte sicher im Speicher
            let gray = |[b, g, r, _]: &[u8; 4]| ((299 * u32::from(*r) + 587 * u32::from(*g) + 114 * u32::from(*b)) / 1000) as u8;
            let picture = (done && !pixels.is_null())
                .then(|| std::slice::from_raw_parts(pixels.cast::<[u8; 4]>(), (w * h) as usize).iter().map(gray).collect());
            SelectObject(memory, before);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(null_mut(), screen);
            picture
        }
    }

    /// Fenster über dem obersten von `pid`. Overlays, durch die man hindurchklickt oder die nie den Fokus nehmen, zählen nicht.
    pub fn above(pid: u32) -> Vec<Rect> {
        unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> i32 {
            unsafe {
                let (pid, list) = &mut *(list as *mut (u32, Vec<Rect>));
                let mut owner = 0;
                GetWindowThreadProcessId(hwnd, &mut owner);
                let overlay = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) != 0;
                if overlay || IsIconic(hwnd) != 0 || !shown(hwnd) || is_ghost(hwnd) {
                    return 1;
                }
                let mut bounds: RECT = zeroed();
                GetWindowRect(hwnd, &mut bounds);
                if owner != *pid {
                    list.push(rect(bounds));
                }
                i32::from(owner != *pid)
            }
        }
        let mut found = (pid, Vec::new());
        unsafe { EnumWindows(Some(add), &raw mut found as LPARAM) };
        found.1
    }

    pub fn windows() -> Vec<Window> {
        unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> i32 {
            unsafe {
                let list = &mut *(list as *mut Vec<Window>);
                let tool = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
                if shown(hwnd) && !tool {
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
        let window = (!hwnd.is_null()).then(|| describe(hwnd)).filter(|w| w.pid != std::process::id() && !w.exe.is_empty())?;
        Some(if is_ghost(hwnd) { Window { pid: GHOST, ..window } } else { window })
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

    pub fn capture_service() -> super::CaptureService {
        super::CaptureService::On
    }

    pub fn enable_capture_service() -> bool {
        false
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

    pub fn above(_: u32) -> Vec<Rect> {
        Vec::new()
    }

    pub fn glance(_: Rect, _: i32, _: i32) -> Option<Vec<u8>> {
        None
    }

    pub fn unoptimized(_: u32) -> Vec<String> {
        Vec::new()
    }

    pub fn optimize(_: &[String]) -> std::io::Result<()> {
        Ok(())
    }
}
