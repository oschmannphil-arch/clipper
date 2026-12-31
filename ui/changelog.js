// Neueste Version zuerst. Daraus entsteht auch die Beschreibung des Releases auf GitHub.
export default [
  { version: "1.0.9", changes: [
    "Keine Standbilder mehr in Clips: Solange das Fenster offen war, hat clipper seine eigene Aufnahme immer wieder bis zu 0,7 Sekunden angehalten.",
  ] },
  { version: "1.0.8", changes: [
    "Flüssigere Clips vom ganzen Bildschirm: Windows meldet jetzt jedes neue Bild, statt dass clipper im ungenauen Takt nachsieht.",
    "Jede Clip-Taste kann ihren eigenen Ton haben: ganzer Ton, nur das Spiel oder Spiel und Mikrofon ohne Discord.",
    "Beim Öffnen des Fensters sucht clipper von selbst nach Updates.",
  ] },
  { version: "1.0.7", changes: [
    "Flüssigere Clips bei hohen Bildraten: clipper umgeht eine Bremse in Windows, die Bilder ausgelassen hat.",
    "ffmpeg bekommt Vorrang, wenn ein Spiel die CPU auslastet.",
    "Ein Hinweis erscheint, wenn die Aufnahme über die CPU läuft und die Einstellungen dafür zu hoch sind.",
  ] },
  { version: "1.0.6", changes: [
    "„Was ist neu“ zeigt die Änderungen aller Versionen, bei einem Update schon vor dem Installieren.",
    "Updates legen keine Desktop-Verknüpfung mehr an. Beim ersten Installieren kannst du sie ankreuzen.",
    "Minimiert braucht clipper keinen Arbeitsspeicher mehr für die Oberfläche. Tasten und Aufnahme laufen weiter.",
  ] },
  { version: "1.0.4", changes: [
    "Die Pufferlänge lässt sich einstellen, von 15 Sekunden bis 10 Minuten.",
    "Das Mikrofon geht mit Rauschunterdrückung nur noch auf, wenn du sprichst. Tippen und Tischgeräusche bleiben draußen.",
    "Neue Clips erscheinen sofort, auch wenn beim Speichern die Einstellungen offen waren.",
    "Neue Versionen meldet eine Windows-Benachrichtigung.",
    "In den Einstellungen gehen keine Eingaben mehr verloren, wenn du schnell hintereinander etwas änderst.",
  ] },
  { version: "1.0.2", changes: [
    "Klicks in den Einstellungen gehen nicht mehr verloren.",
    "Klappt das Hochladen für einen Link nicht, steht der Grund im Protokoll.",
  ] },
  { version: "1.0.0", changes: [
    "Erste Version: Puffer, Aufnahme und Screenshots mit eigenen Tasten, Spielerkennung, getrennte Tonspuren, Bibliothek, Editor und Export unter 10 MB.",
  ] },
];
