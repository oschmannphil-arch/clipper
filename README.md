# clipper

Nimmt Bildschirm und Systemton laufend in den Arbeitsspeicher auf. Ein Tastendruck
(**Alt+F10**) speichert die letzten Sekunden als MP4 in deinen Clip-Ordner.

## Start (Windows)

1. ffmpeg installieren: `winget install Gyan.FFmpeg` (oder `ffmpeg.exe` neben `clipper.exe` legen)
2. `clipper.exe` starten. `WebView2Loader.dll` muss im selben Ordner liegen.

Schließt du das Fenster, läuft die Aufnahme weiter. Beenden geht über das Symbol im Infobereich.
Clips liegen in `Videos\Clips`, der Ordner lässt sich in den Einstellungen ändern.

## Selbst bauen

    cargo build --release

Linux braucht zusätzlich `libwebkit2gtk-4.1-dev` und `libayatana-appindicator3-dev`, zum Aufnehmen
X11 und PulseAudio oder PipeWire. Wayland und macOS werden nicht unterstützt.

## Aufbau

- `ui/`: Oberfläche in HTML, CSS und JavaScript, ohne Build-Schritt
- `src/main.rs`: Fenster, Tray, Hotkey und die Befehle, die die Oberfläche aufruft
- `src/recorder.rs`: hält die Aufnahme am Laufen
- `src/capture.rs`: startet ffmpeg und sucht den besten Encoder, der wirklich läuft (NVIDIA, AMD, Intel, sonst CPU)
- `src/loopback.rs`: Systemton unter Windows
- `src/ring.rs`: Puffer im Arbeitsspeicher
- `src/clips.rs`, `src/settings.rs`: Clip-Ordner und Einstellungen

Schrift: Bricolage Grotesque (SIL Open Font License, siehe `ui/font-LICENSE.txt`)
