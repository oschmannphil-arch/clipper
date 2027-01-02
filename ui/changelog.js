// Neueste Version zuerst. Daraus entsteht auch die Beschreibung des Releases auf GitHub.
export default [
  { version: "1.6.1", changes: [
    "Ruckelt eine Aufnahme, vergleicht clipper die Aufnahmewege jetzt verlässlich: mehrmals abwechselnd und gegen die laufende Aufnahme. Vorher konnte eine leichtere Stelle im Spiel das Ergebnis verfälschen.",
    "Bleibt das Bild eines Spiels ganz stehen, merkt clipper das im ungünstigsten Fall etwa 20 Sekunden früher.",
  ], en: [
    "If a recording stutters, clipper now compares the ways of recording reliably: several times in turn and against the running recording. Before, an easier moment in the game could distort the result.",
    "If the picture of a game stops completely, clipper notices about 20 seconds sooner in the worst case.",
  ] },
  { version: "1.6.0", changes: [
    "Neue Stufe „Stark“ gegen Geräusche am Mikrofon: Tastatur und Maus sind jetzt auch dann viel leiser, wenn du gerade sprichst. Sie braucht etwa 45 MB RAM mehr und ist nur an, wenn du sie auswählst.",
    "Klickst du den Hinweis zum abgeschalteten Windows-Dienst weg, kommt er nicht wieder.",
  ], en: [
    "New level “Strong” against microphone noise: keyboard and mouse are now much quieter even while you speak. It needs about 45 MB more RAM and only runs if you choose it.",
    "If you dismiss the hint about the disabled Windows service, it no longer comes back.",
  ] },
  { version: "1.5.9", changes: [
    "Hat ein Optimierungs-Tool den Windows-Dienst für flüssige Aufnahmen abgeschaltet, sagt clipper das jetzt und schaltet ihn auf Klick wieder ein. Ohne ihn ruckelten Clips, zum Beispiel aus Marvel Rivals.",
    "Auch ohne diesen Dienst belastet die Aufnahme die Grafikkarte auf schnellen Monitoren jetzt viel weniger.",
  ], en: [
    "If an optimizer turned off the Windows service for smooth recording, clipper now says so and turns it on again with one click. Without it, clips stuttered, for example from Marvel Rivals.",
    "Even without that service, recording now puts much less load on the graphics card with fast monitors.",
  ] },
  { version: "1.5.8", changes: [
    "Kommen in einem Spiel wie Marvel Rivals zu wenige Bilder an, vergleicht clipper die Aufnahmewege auf deinem PC und wechselt selbst zum flüssigsten. Die gemessenen Werte stehen im Protokoll.",
    "„Protokoll öffnen“ zeigt den Text jetzt immer im Windows-Editor, auch wenn für solche Dateien kein Programm eingestellt ist.",
  ], en: [
    "If too few frames arrive in a game like Marvel Rivals, clipper compares the ways of recording on your PC and switches to the smoothest one by itself. The measured values are in the log.",
    "“Open log” now always shows the text in Notepad, even if no program is set for such files.",
  ] },
  { version: "1.5.7", changes: [
    "Die Aufnahme hat jetzt Vorrang auf der Grafikkarte. Lastet ein Spiel wie Marvel Rivals sie voll aus, soll der Clip so weniger ruckeln.",
    "Im Protokoll steht jede Minute, wie viele Bilder ankamen und wie lang die größte Lücke war.",
  ], en: [
    "Recording now has priority on the graphics card. When a game like Marvel Rivals uses all of it, clips should stutter less.",
    "The log now shows every minute how many frames arrived and how long the largest gap was.",
  ] },
  { version: "1.5.6", changes: [
    "clipper bleibt nicht mehr unbemerkt auf dem langsamen Aufnahmeweg, auf dem Clips ruckeln. Es probiert die schnellen Wege weiter, wechselt von selbst zurück und zeigt solange „langsame Aufnahme“.",
    "Hängt das Bild eines Spiels, fällt das viel schneller auf. Auch F8 schaltet dann gleich um, statt nur um einen neuen Versuch zu bitten.",
    "Spiele im Fenster auf dem zweiten Bildschirm nimmt clipper jetzt auch dann flüssig auf, wenn ihr Fenster selbst nicht geht.",
  ], en: [
    "clipper no longer stays unnoticed on the slow way of recording, where clips stutter. It keeps trying the fast ways, switches back by itself and shows “slow recording” until then.",
    "If the picture of a game freezes, clipper notices much sooner. F8 now switches right away, too, instead of just asking you to try again.",
    "Windowed games on the second display are now recorded smoothly even if their window itself can't be recorded.",
  ] },
  { version: "1.5.5", changes: [
    "Kommt das Bild eines Spiels weder aus seinem Fenster noch vom Bildschirm an, nutzt clipper vor dem langsamsten Aufnahmeweg jetzt erst einen schnellen über die Grafikkarte. Sonst konnten Spiel und Clip stark ruckeln.",
  ], en: [
    "If the picture of a game arrives neither from its window nor from the display, clipper now tries a fast way through the graphics card before the slowest one. Otherwise game and clip could stutter badly.",
  ] },
  { version: "1.5.4", changes: [
    "Hängt das Bild eines Spiels oder bleibt es schwarz, merkt clipper das und nimmt von selbst den Bildschirm auf. Auto-Clips sehen dann auch wieder das richtige Bild.",
    "Schiebt sich dabei Discord oder ein anderes Fenster vor das Spiel, macht die Aufnahme mit „Nur wenn ein Spiel läuft“ Pause. Mit „Spiel, sonst Hauptbildschirm“ läuft sie weiter, und du siehst das Fenster im Clip.",
    "Vor dem Speichern sieht clipper nach, ob das Bild stimmt. Schwarze und hängende Clips, Aufnahmen und Screenshots gibt es nicht mehr, dafür sagt clipper, was hilft.",
    "Im exklusiven Vollbild landet nicht mehr der Desktop oder ein schwarzes Bild im Clip. clipper sagt, woran es liegt, und behebt es oft mit einem Klick.",
  ], en: [
    "If the picture of a game freezes or stays black, clipper notices and records the display instead. Auto clips then see the right picture again, too.",
    "If Discord or another window then covers the game, the recording pauses with “Only while a game is running”. With “Game, otherwise main display” it keeps going and the window is in the clip.",
    "Before saving, clipper checks that the picture is right. No more black or frozen clips, recordings and screenshots, instead clipper tells you what helps.",
    "In exclusive fullscreen, clips no longer contain the desktop or a black picture. clipper tells you the cause and can often fix it with one click.",
  ] },
  { version: "1.5.3", changes: [
    "Bleibt ein Spiel in der Aufnahme schwarz, sagt clipper das jetzt im Fenster und was hilft. Bisher gab es nur einen schwarzen Clip.",
  ], en: [
    "If a game stays black in the recording, clipper now says so in its window and tells you what helps. Until now you only got a black clip.",
  ] },
  { version: "1.5.2", changes: [
    "Spiele im exklusiven Vollbild werden richtig aufgenommen. Bisher zeigten Clips dort nur ein altes Bild, bei KovaaK's zum Beispiel das Menü statt des Szenarios.",
    "Gibt Windows das Bild im exklusiven Vollbild nicht her, sagt clipper das jetzt und was du im Spiel umstellen musst.",
  ], en: [
    "Games in exclusive fullscreen are recorded properly. Until now clips only showed an old picture there, in KovaaK's for example the menu instead of the scenario.",
    "If Windows doesn't hand over the picture in exclusive fullscreen, clipper now says so and tells you what to change in the game.",
  ] },
  { version: "1.5.1", changes: [
    "clipper bleibt in der Taskleiste, wenn es minimiert wird. Bisher verschwand es ganz, auch wenn Windows das Fenster selbst minimiert hat, und sah wie geschlossen aus. Arbeitsspeicher spart es dabei weiter.",
    "Overwatch erkennt clipper jetzt immer, auch im Fenstermodus und egal wo es installiert ist. Andere Spiele aus Battle.net, die bisher nur im Vollbild gingen, klappen meist auch im Fenster.",
    "Im Protokoll steht, welches Spiel erkannt wurde und ob Kills gefunden wurden.",
  ], en: [
    "clipper stays in the taskbar when it is minimized. Until now it disappeared completely, even when Windows itself minimized the window, and looked as if it had closed. It still saves memory while minimized.",
    "clipper now always recognises Overwatch, also in windowed mode and wherever it is installed. Other Battle.net games that only worked in fullscreen mostly work in a window too.",
    "The log says which game was recognised and whether kills were found.",
  ] },
  { version: "1.5.0", changes: [
    "Mehrere Clips auf einmal: Wähl sie mit Strg oder Umschalt + Klick aus und gib allen zusammen einen Tag oder einen Stern.",
    "Zieh einen Clip mit der Maus direkt aus clipper in Discord oder einen Ordner. Das Original bleibt, wo es ist.",
    "Tasten in der Bibliothek: Pfeile wechseln den Clip, F gibt einen Stern, Entf löscht beim zweiten Druck.",
    "Eine eigene Taste schaltet den Puffer aus und wieder ein. Du legst sie in den Einstellungen unter „Tasten“ fest.",
    "Unter „Speicher“ bestimmst du, wie neue Clips heißen.",
    "Unter „Programm“ gibt es ein helles und ein schwarzes Design, dazu eine eigene Farbe statt Gold.",
  ], en: [
    "Several clips at once: select them with Ctrl or Shift + click and give all of them a tag or a star.",
    "Drag a clip with the mouse straight from clipper into Discord or a folder. The original stays where it is.",
    "Keys in the library: arrows switch clips, F adds a star, Del deletes on the second press.",
    "A key of your choice turns the buffer off and on again. Set it under “Keys” in the settings.",
    "Under “Storage” you decide what new clips are called.",
    "Under “App” there is a light and a black theme, plus your own colour instead of gold.",
  ] },
  { version: "1.4.2", changes: [
    "Ältere NVIDIA-Karten wie die GTX 10 nehmen jetzt mit der Grafikkarte auf. Bisher sprang dort die CPU ein, und das kostete FPS im Spiel.",
    "Muss doch die CPU aufnehmen, bekommt das Spiel mehr Rechenzeit ab, und clipper sagt dir Bescheid.",
  ], en: [
    "Older NVIDIA cards such as the GTX 10 series now record with the graphics card. Until now the CPU stepped in, which cost FPS in games.",
    "If the CPU does have to record, the game gets more computing time, and clipper tells you about it.",
  ] },
  { version: "1.4.1", changes: [
    "Schneidest du die Stelle mit einem Text oder Zoom weg, verschwindet er mit. Vorher konnte er am Schnitt kurz aufblitzen oder auf dem nächsten Clip landen.",
  ], en: [
    "If you cut away the part with a text or zoom, it goes away too. Before, it could flash at the cut or end up on the next clip.",
  ] },
  { version: "1.4.0", changes: [
    "Hochformat für TikTok, Shorts und Reels: Wähl es im Editor und zieh das Bild, bis das Wichtige zu sehen ist.",
    "Zoom im Editor: Für einen Moment an eine Stelle heranzoomen, zum Beispiel bei einem Kopfschuss.",
    "Highlight-Video mit einem Klick: Hängt deine Auto-Clips, alle Clips von heute oder deine Favoriten aneinander, auf Wunsch mit Musik.",
    "Marker in Aufnahmen: Alt + F6 merkt sich die Stelle, im Editor springst du mit einem Klick hin.",
    "Zusammengefügte Videos: Kein kurzes Tonloch mehr an den Schnitten, und Texte verrutschen bei vielen Clips nicht mehr.",
    "Kleine Kopien für Discord haben unten keine dünne schwarze Linie mehr, und lange Texte werden nicht mehr abgeschnitten.",
  ], en: [
    "Vertical video for TikTok, Shorts and Reels: pick it in the editor and drag the picture until the important part is visible.",
    "Zoom in the editor: get closer to a spot for a moment, for example on a headshot.",
    "Highlight video in one click: joins your auto clips, all of today's clips or your favorites, with music if you like.",
    "Markers in recordings: Alt + F6 remembers the moment, and one click in the editor takes you there.",
    "Joined videos: no more short gap in the sound at cuts, and texts no longer drift when there are many clips.",
    "Small copies for Discord no longer have a thin black line at the bottom, and long texts are no longer cut off.",
  ] },
  { version: "1.3.4", changes: [
    "Startet ein Spiel, schließt sich das Fenster von selbst und gibt seinen Arbeitsspeicher frei. Tasten und Auto-Clips laufen weiter. Abschalten kannst du das unter „Programm“.",
  ], en: [
    "When a game starts, the window closes by itself and frees its memory. Hotkeys and auto clips keep working. You can turn this off under “App”.",
  ] },
  { version: "1.3.3", changes: [
    "Die Übersicht braucht viel weniger RAM: Sie zeigt kleine Bilder und lädt ein Video erst, wenn du mit der Maus darauf gehst oder es öffnest.",
    "Schlagwörter gehen nicht mehr verloren, wenn du direkt danach auf den Stern klickst.",
    "„Bearbeiten“ und „Kopieren“ klappen auch sofort nach dem Umbenennen.",
  ], en: [
    "The library uses far less memory: it shows small images and only loads a video when you hover over it or open it.",
    "Tags no longer get lost when you click the star right after typing them.",
    "Edit and copy work right after renaming, too.",
  ] },
  { version: "1.3.2", changes: [
    "Der Ton beim Speichern hat einen eigenen Lautstärkeregler. Beim Loslassen hörst du ihn zur Probe.",
  ], en: [
    "The sound when saving has its own volume slider. Let go of it to hear a preview.",
  ] },
  { version: "1.3.1", changes: [
    "Die Option HEVC ist weg. Sie sparte nur Speicher, machte nichts flüssiger, und viele Programme spielen solche Clips nicht ab.",
  ], en: [
    "The HEVC option is gone. It only saved memory, didn't make anything smoother, and many programs can't play such clips.",
  ] },
  { version: "1.3.0", changes: [
    "Auto-Clips für fünf weitere Spiele: Overwatch, Marvel Rivals, VALORANT, Dota 2 und KovaaK's.",
    "In Overwatch, Marvel Rivals und VALORANT erkennt clipper deine Kills im aufgenommenen Bild. Das Spiel selbst fasst es nicht an.",
    "Dota 2 meldet Kills bis zur Rampage und gewonnene Partien, dafür braucht es eine Startoption in Steam.",
    "In KovaaK's wird jedes Szenario von Anfang bis Ende ein Clip.",
    "clipper startet auf Englisch, wenn du es neu installierst. Umstellen lässt es sich unter „Programm“ oder „App“.",
    "In den Einstellungen klappst du jedes Spiel einzeln auf und siehst schon vorher, wie viele Schalter an sind.",
  ], en: [
    "Auto clips for five more games: Overwatch, Marvel Rivals, VALORANT, Dota 2 and KovaaK's.",
    "In Overwatch, Marvel Rivals and VALORANT clipper spots your kills in the recorded picture. It doesn't touch the game itself.",
    "Dota 2 reports kills up to a rampage and won matches, which needs a launch option in Steam.",
    "In KovaaK's every scenario becomes a clip from start to end.",
    "New installs start in English. You can switch to German in the settings under “App”.",
    "In the settings you unfold each game on its own and can already see how many switches are on.",
  ] },
  { version: "1.2.0", changes: [
    "Auto-Clips: clipper speichert von allein, wenn etwas passiert. Was zählt, schaltest du einzeln ein, ab Werk ist alles aus.",
    "Counter-Strike 2 meldet Mehrfach-Kills, Kopfschüsse, MVP und Bombe, League of Legends Kills, Ace, Drache und Baron, Rocket League Tore, Paraden und mehr.",
    "In jedem Spiel kann clipper auf laute Momente reagieren: wenn du, deine Freunde in Discord oder das Spiel plötzlich laut werden.",
    "Mehrere Kills in einer Runde ergeben einen Clip, nicht vier. Auto-Clips haben einen eigenen Bereich und verschwinden auf Wunsch nach einigen Tagen.",
    "Updates bleiben nicht mehr stehen, wenn clipper noch nicht ganz beendet ist.",
  ], en: [
    "Auto clips: clipper saves on its own when something happens. You turn on what counts, everything is off by default.",
    "Counter-Strike 2 reports multi-kills, headshots, MVP and the bomb, League of Legends kills, aces, dragon and Baron, Rocket League goals, saves and more.",
    "In any game clipper can react to loud moments: when you, your friends on Discord or the game suddenly get loud.",
    "Several kills in one round make one clip, not four. Auto clips have their own area and can disappear after a few days if you like.",
    "Updates no longer get stuck when clipper hasn't fully closed yet.",
  ] },
  { version: "1.1.0", changes: [
    "Kein Dauerruckeln mehr: Stellte Windows während der Aufnahme die Uhr nach, hingen danach alle Clips.",
    "clipper kann messen, was dein PC flüssig schafft, und schlägt Auflösung und Bildrate passend zum Monitor vor.",
    "Oben steht, wie viele Bilder pro Sekunde wirklich ankommen. Ruckeln siehst du so sofort.",
    "Alt+F7 verkleinert den letzten Clip auf unter 10 MB und legt ihn für Discord in die Zwischenablage.",
    "Außerhalb von Spielen öffnet ein Klick auf die Einblendung den Clip gleich zum Bearbeiten.",
    "Jedes Spiel kann eigene Werte für Auflösung, Bildrate, Qualität und Länge haben.",
    "HEVC als Option: Puffer und Clips werden rund ein Drittel kleiner.",
    "clipper gibt es jetzt auch auf Englisch, umstellen lässt es sich unter „Programm“.",
    "Die Aufnahme läuft getrennt vom Rest des Programms. Eine langsame Festplatte kann sie nicht mehr anhalten.",
  ], en: [
    "No more constant stutter: when Windows adjusted the clock during a recording, every clip after that lagged.",
    "clipper can measure what your PC records smoothly and suggests a resolution and frame rate to suit your monitor.",
    "The top shows how many frames per second really arrive, so you notice stutter right away.",
    "Alt+F7 shrinks the last clip to under 10 MB and puts it on the clipboard for Discord.",
    "Outside of games, clicking the popup opens the clip for editing right away.",
    "Every game can have its own resolution, frame rate, quality and length.",
    "HEVC as an option: buffer and clips get about a third smaller.",
    "clipper is now available in English. You can switch under “App”.",
    "Recording runs separately from the rest of the app. A slow disk can no longer hold it up.",
  ] },
  { version: "1.0.9", changes: [
    "Keine Standbilder mehr in Clips: Solange das Fenster offen war, hat clipper seine eigene Aufnahme immer wieder bis zu 0,7 Sekunden angehalten.",
  ], en: [
    "No more freezes in clips: while the window was open, clipper kept pausing its own recording for up to 0.7 seconds.",
  ] },
  { version: "1.0.8", changes: [
    "Flüssigere Clips vom ganzen Bildschirm: Windows meldet jetzt jedes neue Bild, statt dass clipper im ungenauen Takt nachsieht.",
    "Jede Clip-Taste kann ihren eigenen Ton haben: ganzer Ton, nur das Spiel oder Spiel und Mikrofon ohne Discord.",
    "Beim Öffnen des Fensters sucht clipper von selbst nach Updates.",
  ], en: [
    "Smoother clips of the whole screen: Windows now reports every new frame instead of clipper checking at an uneven pace.",
    "Every clip key can have its own sound: all sound, only the game, or game and microphone without Discord.",
    "clipper checks for updates on its own when you open the window.",
  ] },
  { version: "1.0.7", changes: [
    "Flüssigere Clips bei hohen Bildraten: clipper umgeht eine Bremse in Windows, die Bilder ausgelassen hat.",
    "ffmpeg bekommt Vorrang, wenn ein Spiel die CPU auslastet.",
    "Ein Hinweis erscheint, wenn die Aufnahme über die CPU läuft und die Einstellungen dafür zu hoch sind.",
  ], en: [
    "Smoother clips at high frame rates: clipper works around a limit in Windows that skipped frames.",
    "ffmpeg gets priority when a game uses the whole CPU.",
    "A notice appears when the CPU does the recording and the settings are too high for it.",
  ] },
  { version: "1.0.6", changes: [
    "„Was ist neu“ zeigt die Änderungen aller Versionen, bei einem Update schon vor dem Installieren.",
    "Updates legen keine Desktop-Verknüpfung mehr an. Beim ersten Installieren kannst du sie ankreuzen.",
    "Minimiert braucht clipper keinen Arbeitsspeicher mehr für die Oberfläche. Tasten und Aufnahme laufen weiter.",
  ], en: [
    "“What's new” shows the changes of all versions, and for an update before you install it.",
    "Updates no longer create a desktop shortcut. You can tick it when installing for the first time.",
    "When minimized, clipper no longer needs memory for its window. Keys and recording keep working.",
  ] },
  { version: "1.0.4", changes: [
    "Die Pufferlänge lässt sich einstellen, von 15 Sekunden bis 10 Minuten.",
    "Das Mikrofon geht mit Rauschunterdrückung nur noch auf, wenn du sprichst. Tippen und Tischgeräusche bleiben draußen.",
    "Neue Clips erscheinen sofort, auch wenn beim Speichern die Einstellungen offen waren.",
    "Neue Versionen meldet eine Windows-Benachrichtigung.",
    "In den Einstellungen gehen keine Eingaben mehr verloren, wenn du schnell hintereinander etwas änderst.",
  ], en: [
    "The buffer length is adjustable, from 15 seconds to 10 minutes.",
    "With noise suppression the microphone only opens when you speak. Typing and desk noise stay out.",
    "New clips show up right away, even if the settings were open while saving.",
    "A Windows notification announces new versions.",
    "Settings no longer lose input when you change several things quickly.",
  ] },
  { version: "1.0.2", changes: [
    "Klicks in den Einstellungen gehen nicht mehr verloren.",
    "Klappt das Hochladen für einen Link nicht, steht der Grund im Protokoll.",
  ], en: [
    "Clicks in the settings no longer get lost.",
    "If uploading for a link fails, the log says why.",
  ] },
  { version: "1.0.0", changes: [
    "Erste Version: Puffer, Aufnahme und Screenshots mit eigenen Tasten, Spielerkennung, getrennte Tonspuren, Bibliothek, Editor und Export unter 10 MB.",
  ], en: [
    "First version: buffer, recording and screenshots with your own keys, game detection, separate audio tracks, library, editor and export under 10 MB.",
  ] },
];
