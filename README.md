# clipper

Nimmt den Hauptbildschirm und den Systemton dauerhaft in den Arbeitsspeicher auf.
**Alt+F10** speichert die letzten 30 Sekunden als MP4 in `Videos/Clips`.

## Start (Windows)

1. ffmpeg installieren: `winget install Gyan.FFmpeg` (oder `ffmpeg.exe` neben `clipper.exe` legen)
2. `clipper.exe` starten. Ein Signalton bestätigt jeden gespeicherten Clip.

## Optionen

    clipper --seconds 60 --fps 60 --hotkey F8 --out D:\Clips

## Selbst bauen

    cargo build --release

## Technik

- `capture.rs`: startet ffmpeg und wählt beim Start den besten Encoder, der wirklich läuft (NVENC, AMF, QuickSync, sonst CPU)
- `loopback.rs`: Systemton unter Windows über WASAPI
- `ring.rs`: Ringpuffer im RAM, etwa 2,5 MB pro Sekunde (20 Mbit/s)
- Linux: braucht X11 und PulseAudio/PipeWire. Wayland und macOS werden nicht unterstützt.
