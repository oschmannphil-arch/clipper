; In tauri.release.json steht nur eine Sprache. Bei mehreren fragt das Deinstallieren nach, und Updates bleiben stehen.
; Nur die Desktop-Verknüpfung, die man beim Installieren selbst ankreuzt.

!macro NSIS_HOOK_PREFINISHPAGE
  !define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Mit /P aktualisiert sich clipper selbst. Hier statt im Aufruf, damit es auch für ältere Versionen gilt.
  ${If} $PassiveMode = 1
    StrCpy $NoShortcutMode 1
    ; clipper startet den Installer und beendet sich erst danach. Trifft er es dabei noch an, bleibt er mit
    ; einer Fehlermeldung stehen. Also höchstens 15 Sekunden warten, bis beide Dateien frei sind.
    StrCpy $R8 60
    ${Do}
      ClearErrors
      ${If} ${FileExists} "$INSTDIR\clipper.exe"
        FileOpen $R9 "$INSTDIR\clipper.exe" a
        FileClose $R9
      ${EndIf}
      ${If} ${FileExists} "$INSTDIR\ffmpeg.exe"
        FileOpen $R9 "$INSTDIR\ffmpeg.exe" a
        FileClose $R9
      ${EndIf}
      ${IfNot} ${Errors}
        ${Break}
      ${EndIf}
      Sleep 250
      IntOp $R8 $R8 - 1
    ${LoopUntil} $R8 = 0
  ${EndIf}
!macroend
