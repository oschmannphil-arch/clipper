; Nur die Desktop-Verknüpfung, die man beim Installieren selbst ankreuzt.

!macro NSIS_HOOK_PREFINISHPAGE
  !define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Mit /P aktualisiert sich clipper selbst. Hier statt im Aufruf, damit es auch für ältere Versionen gilt.
  ${If} $PassiveMode = 1
    StrCpy $NoShortcutMode 1
  ${EndIf}
!macroend
