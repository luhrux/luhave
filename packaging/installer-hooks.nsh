; The uninstaller's "Delete the application data" checkbox only knows the web view's cache
; folder. Make it also remove Luhave's settings, library database, thumbnails and logs.
; Recordings and screenshots (Videos\Luhave, Pictures\Luhave) are never deleted.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    SetShellVarContext current
    RMDir /r "$APPDATA\Luhave\config"
    RMDir "$APPDATA\Luhave"
    RMDir /r "$LOCALAPPDATA\Luhave\data"
    RMDir "$LOCALAPPDATA\Luhave"
  ${EndIf}
!macroend
