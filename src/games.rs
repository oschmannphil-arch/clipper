//! Entscheidet anhand von Pfad und Fenster, ob ein Programm ein Spiel ist und wie es heißt.

/// Ordner, unter denen Spiele-Launcher ihre Spiele ablegen. Der Ordner danach ist der Spielname.
const LIBRARIES: [&str; 13] = [
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\xboxgames\\",
    "\\gog games\\",
    "\\gog galaxy\\games\\",
    "\\ea games\\",
    "\\origin games\\",
    "\\ubisoft game launcher\\games\\",
    "\\rockstar games\\",
    "\\battle.net games\\",
    "\\roblox\\versions\\",
    "\\itch\\apps\\",
];

/// Teile von Dateinamen, die in Spielordnern liegen, aber keine Spiele sind.
const HELPERS: [&str; 12] = [
    "launcher", "crashhandler", "crashreport", "crashpad", "setup", "install", "anticheat", "riotclient", "easyanti", "updater",
    "webhelper", "redist",
];

/// Programme, die oft im Vollbild laufen, aber keine Spiele sind.
const NOT_GAMES: [&str; 43] = [
    "explorer.exe", "chrome.exe", "msedge.exe", "firefox.exe", "opera.exe", "brave.exe", "vivaldi.exe", "discord.exe",
    "vlc.exe", "mpc-hc64.exe", "mpv.exe", "potplayermini64.exe", "wmplayer.exe", "microsoft.media.player.exe",
    "powerpnt.exe", "winword.exe", "excel.exe", "obs64.exe", "spotify.exe", "steam.exe", "steamwebhelper.exe",
    "teams.exe", "ms-teams.exe", "zoom.exe", "code.exe", "devenv.exe", "photos.exe", "applicationframehost.exe",
    "searchhost.exe", "lockapp.exe", "windowsterminal.exe", "clipper.exe", "taskmgr.exe", "netflix.exe",
    "discordptb.exe", "discordcanary.exe", "vesktop.exe", "librewolf.exe", "zen.exe", "dwm.exe",
    // Liegen in der Steam-Bibliothek, sind aber Werkzeuge.
    "wallpaper32.exe", "wallpaper64.exe", "soundpad.exe",
];

pub fn file_name(exe: &str) -> &str {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe)
}

/// Name des Spiels oder `None`, wenn das Programm keins ist.
pub fn detect(exe: &str, title: &str, fullscreen: bool, own: &[String]) -> Option<String> {
    let file = file_name(exe);
    let lower = file.to_lowercase();
    let stem = file.strip_suffix(&file[lower.trim_end_matches(".exe").len()..]).unwrap_or(file);
    let path = exe.to_lowercase();

    // Kleinschreibung kann bei exotischen Zeichen die Länge ändern, dann passen die Positionen nicht.
    let folder = (path.len() == exe.len())
        .then(|| LIBRARIES.iter().find_map(|l| path.find(l).map(|at| at + l.len())))
        .flatten()
        .and_then(|at| exe.get(at..))
        .and_then(|rest| rest.split_once('\\'))
        .map(|(folder, _)| folder);

    if own.iter().any(|g| g.eq_ignore_ascii_case(file)) {
        return Some(folder.unwrap_or(stem).to_string());
    }
    if lower == "javaw.exe" && title.starts_with("Minecraft") {
        return Some("Minecraft".into());
    }
    if NOT_GAMES.contains(&lower.as_str()) || HELPERS.iter().any(|h| lower.contains(h)) {
        return None;
    }
    if path.contains("\\roblox\\versions\\") {
        return Some("Roblox".into());
    }
    // Egal wo es liegt und ob es im Fenster läuft: Für die Kills muss es sicher erkannt sein.
    if lower.starts_with("overwatch") {
        return Some("Overwatch".into());
    }
    match folder {
        Some(folder) => Some(folder.to_string()),
        // Battle.net legt Spiele direkt unter „Programme“ ab, mit diesem Ordner darin.
        None if fullscreen || path.contains("\\_retail_\\") => Some(stem.to_string()),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_games_by_folder_fullscreen_and_own_list() {
        let d = |exe, title, full| detect(exe, title, full, &["MeinSpiel.exe".into()]);
        let name = |s: &str| Some(s.to_string());
        assert_eq!(d(r"D:\SteamLibrary\steamapps\common\Rocket League\Binaries\RocketLeague.exe", "", false), name("Rocket League"));
        assert_eq!(d(r"C:\Riot Games\VALORANT\live\VALORANT-Win64-Shipping.exe", "", false), name("VALORANT"));
        assert_eq!(d(r"C:\Riot Games\Riot Client\RiotClientServices.exe", "", false), None);
        assert_eq!(d(r"C:\Users\x\AppData\Local\Roblox\Versions\version-1\RobloxPlayerBeta.exe", "", false), name("Roblox"));
        assert_eq!(d(r"C:\Program Files\Java\bin\javaw.exe", "Minecraft 1.21", false), name("Minecraft"));
        assert_eq!(d(r"C:\Program Files\Java\bin\javaw.exe", "Editor", false), None);
        assert_eq!(d(r"C:\Spiele\Doom.EXE", "", true), name("Doom"));
        assert_eq!(d(r"C:\Spiele\Doom.EXE", "", false), None);
        assert_eq!(d(r"C:\Program Files (x86)\Overwatch\_retail_\Overwatch.exe", "", false), name("Overwatch"));
        assert_eq!(d(r"C:\Program Files (x86)\Overwatch\Overwatch Launcher.exe", "", false), None);
        // Nur der Dateiname, weil Windows den Pfad nicht verrät.
        assert_eq!(d("Overwatch.exe", "", false), name("Overwatch"));
        assert_eq!(d(r"C:\Program Files (x86)\World of Warcraft\_retail_\Wow.exe", "", false), name("Wow"));
        assert_eq!(d(r"C:\Program Files\Google\Chrome\chrome.exe", "", true), None);
        assert_eq!(d(r"C:\Tools\meinspiel.exe", "", false), name("meinspiel"));
        assert_eq!(d(r"D:\steamapps\common\Crash Bandicoot\CrashBandicootNSaneTrilogy.exe", "", false), name("Crash Bandicoot"));
        assert_eq!(d(r"D:\steamapps\common\Spiel\UnityCrashHandler64.exe", "", false), None);
        assert_eq!(d(r"D:\steamapps\common\wallpaper_engine\wallpaper64.exe", "", true), None);
        assert_eq!(d("", "", true), name(""));
    }
}
