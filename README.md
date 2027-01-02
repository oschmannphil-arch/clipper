# clipper

Speichert per Tastendruck die letzten Sekunden deines Spiels. Alles bleibt auf deinem PC.

## Installieren (Windows 10 und 11)

Lade unter [Releases](https://github.com/oschmannphil-arch/clipper/releases/latest) die Datei
`clipper_…_x64-setup.exe` herunter und starte sie. ffmpeg ist schon dabei.

Der Installer ist nicht signiert. Zeigt Windows „Der Computer wurde durch Windows geschützt“, klick auf
„Weitere Informationen“ und dann auf „Trotzdem ausführen“.

## Tasten

| Taste | Wirkung |
| --- | --- |
| F8 | letzte 30 Sekunden speichern |
| F9 | letzte 60 Sekunden speichern |
| Alt + F8 | Screenshot |
| Alt + F9 | Aufnahme starten und beenden |
| Alt + F6 | Stelle in der laufenden Aufnahme markieren |
| Alt + F7 | letzten Clip auf unter 10 MB verkleinern und für Discord kopieren |

In der Bibliothek wechseln die Pfeiltasten den Clip, F gibt einen Stern, und Entf löscht beim zweiten Druck. Strg + Klick
und Umschalt + Klick wählen mehrere Clips aus. Clips lassen sich mit der Maus direkt in Discord oder einen Ordner ziehen.

Alle Tasten und Längen lassen sich in den Einstellungen ändern, ebenso wie weit der Puffer zurückreicht. Dort legst du auch
eine Taste fest, die den Puffer aus- und einschaltet, wie neue Clips heißen und welche Farben clipper hat. Schließt oder
minimierst du das Fenster, läuft clipper ohne Oberfläche weiter und braucht weniger Arbeitsspeicher. Minimiert bleibt
es in der Taskleiste, geschlossen öffnest du es über das Symbol im Infobereich. Dort lässt es sich auch beenden. Startet ein Spiel, schließt sich das Fenster von selbst.
Das lässt sich unter „Programm“ ausschalten.

## Gut zu wissen

- Clips liegen in `Videos\Clips`, ein Ordner pro Spiel.
- Spiele erkennt clipper am Installationsordner (Steam, Epic, Riot und andere) oder daran, dass sie den
  ganzen Bildschirm füllen. Fehlt eins, trag die Programmdatei unter „Eigene Spiele“ ein.
- Hängt das Fenster eines Spiels in der Aufnahme oder bleibt es schwarz, nimmt clipper den Bildschirm auf. Liegt dann etwas anderes vor dem
  Spiel, macht die Aufnahme mit „Nur wenn ein Spiel läuft“ Pause, außer es verdeckt weniger als ein Viertel. Mit „Spiel, sonst
  Hauptbildschirm“ läuft sie weiter und zeigt das Fenster mit.
- Kommen in einem Spiel zu wenige Bilder an, vergleicht clipper die schnellen Aufnahmewege auf deinem PC und nimmt den flüssigsten.
  Das dauert eine halbe bis zwei Minuten. Hilft es nichts, versucht clipper es immer seltener. Die Werte stehen im Protokoll.
- Für flüssige Aufnahmen braucht Windows 11 den Dienst „CaptureService“. Hat ihn ein Optimierungs-Tool abgeschaltet, sagt clipper das und
  schaltet ihn auf Klick wieder ein. Danach muss der PC neu starten.
- Geht gerade nur der langsame Aufnahmeweg, steht oben „langsame Aufnahme“, und Clips können ruckeln. clipper probiert die schnellen
  Wege weiter und wechselt von selbst zurück.
- Vor dem Speichern vergleicht clipper das Bild. Ist es schwarz oder hängt es, speichert clipper nichts oder lässt das hängende Ende weg und sagt das.
- Im exklusiven Vollbild malt ein Spiel an Windows vorbei. clipper nimmt es dann nicht auf und nennt den Grund im Fenster. Meistens ist es der
  Windows-Haken „Vollbildoptimierungen deaktivieren“, den clipper auf Klick wegnimmt. Sonst hilft „Randlos“ (Borderless) im Spiel.
- Unter „Spiele“ kann jedes Spiel eigene Werte für Auflösung, Bildrate, Qualität und Länge bekommen.
- Auto-Clips speichern von allein, wenn etwas passiert. Welche Ereignisse zählen, schaltest du einzeln ein.
  Counter-Strike 2, League of Legends und Rocket League melden Kills, Tore und Ähnliches über ihre offiziellen
  Schnittstellen. clipper liest nie den Speicher eines Spiels. Für Counter-Strike 2 legt es eine Datei
  `gamestate_integration_clipper.cfg` im Spielordner an, für Rocket League setzt es `PacketSendRate` in
  `TAStatsAPI.ini` (Dokumente) und `DefaultStatsAPI.ini` (Spielordner). Schaltest du alles für das Spiel aus, nimmt es beides zurück.
- Dota 2 meldet sich genauso wie Counter-Strike 2, aber nur mit der Startoption `-gamestateintegration` in Steam.
- KovaaK's legt nach jedem Szenario eine Datei mit Start und Ende an. Daraus wird ein Clip vom ganzen Szenario, soweit es in den
  Puffer passt. Dafür hält er in KovaaK's mindestens 75 Sekunden.
- Overwatch, Marvel Rivals und VALORANT melden nichts. Dort sieht sich clipper aus dem Puffer ein Bild pro Sekunde an und
  erkennt deine Kills daran, was das Spiel einblendet. In Marvel Rivals klappt das nur, wenn dort DOUBLE!, TRIPLE! und so weiter
  steht. Zeigt das Spiel nach deinem Tod die Sicht des Gegners, kann auch mal ein fremder Kill einen Clip auslösen.
- Beim ersten Öffnen misst clipper ein paar Sekunden, was der PC schafft, und schlägt passende Werte vor. Neben
  einem Spiel misst es nie.
- Getrennte Tonspuren für Spiel und Discord brauchen Windows 10 ab Version 2004.
- Mit Speicherlimit löscht clipper eigene Clips endgültig, erst Auto-Clips, dann die ältesten. Favoriten und fremde Dateien bleiben und
  zählen nicht mit.
- Im Editor machst du aus einem Clip ein Video im Hochformat (1080 × 1920) und zoomst an eine Stelle heran. Welcher Teil zu sehen
  ist, legst du fest, indem du das Bild in der Vorschau verschiebst.
- „Highlight-Video“ hängt deine Auto-Clips, alle Clips von heute oder die Favoriten aneinander, höchstens die neuesten 30.
- „Link erstellen“ lädt den Clip zu litterbox.catbox.moe hoch. Dort kann ihn jeder mit dem Link ansehen,
  nach höchstens 3 Tagen ist er weg.
- Gibt es eine neue Version, meldet clipper sie als Windows-Benachrichtigung und im Fenster. Das klappt nur,
  solange dieses Repo öffentlich ist.

## Selbst bauen

    cargo build --release

Dazu gehört eine `ffmpeg.exe` im selben Ordner oder im `PATH`. Den Installer baut GitHub Actions und legt ein
Release an, sobald in `Cargo.toml` eine neue Version steht und alle Tests bestanden sind.

Linux dient nur zum Entwickeln (X11, PulseAudio, `x11-utils`, `libwebkit2gtk-4.1-dev`,
`libayatana-appindicator3-dev`). Es kennt dort nur ganze Bildschirme.

## Aufbau

- `ui/`: Oberfläche in HTML, CSS und JavaScript, ohne Build-Schritt. Läuft nur, solange das Fenster offen ist
- `src/main.rs`: Fenster, Tray, Tasten und die Befehle für die Oberfläche
- `src/recorder.rs`: hält Puffer und Aufnahme am Laufen
- `src/capture.rs`: startet ffmpeg und sucht den besten Weg, der auf diesem PC wirklich läuft
- `src/sources.rs`, `src/games.rs`: Bildschirme, Fenster und Spielerkennung
- `src/audio.rs`: mischt Spiel, Mikrofon und Discord
- `src/ring.rs`: Puffer im Arbeitsspeicher
- `src/reports.rs`, `src/moments.rs`: was Spiele melden und wie daraus Auto-Clips werden
- `src/clips.rs`: Bibliothek und Speicherlimit
- `src/edit.rs`, `src/share.rs`: Bearbeiten, Exportieren und Teilen
- `src/text.rs`, `ui/en.js`: deutsche und englische Texte. `node tests/i18n.mjs` prüft, dass keiner fehlt
- `src/overlay.rs`: Einblendung über dem Spiel, ein natives Windows-Fenster
- `src/update.rs`: Updates über GitHub Releases
- `tests/e2e.mjs`: bedient die installierte App auf einem Windows-Rechner

## Lizenzen

Starker Rauschfilter: [DeepFilterNet](https://github.com/Rikorose/DeepFilterNet) von Hendrik Schröter (MIT oder Apache 2.0), samt Modell.

Vergleichsbilder für Marvel Rivals: aus RivalsVidMaker (MIT, siehe `assets/rivals.txt`).

Schrift: Bricolage Grotesque (SIL Open Font License, siehe `ui/font-LICENSE.txt`). Der Installer enthält
[ffmpeg](https://ffmpeg.org) in der Fassung von [gyan.dev](https://www.gyan.dev/ffmpeg/builds/) unter der
GPL 3, Quelltext siehe dort.
