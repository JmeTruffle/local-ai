; Local AI keeps all of its data in "$INSTDIR\data" (see src-tauri/src/storage/paths.rs).
; The stock uninstaller removes only the files it installed and then the folder
; if it is empty, so the data survives updates and a normal uninstall.
; Only when the user ticks "Delete app data" (or passes /DELETEAPPDATA) in a
; real uninstall, not during an update, is the data folder removed as well.
!macro NSIS_HOOK_PREINSTALL
!macroend

!macro NSIS_HOOK_POSTINSTALL
!macroend

!macro NSIS_HOOK_PREUNINSTALL
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
  ${AndIf} "$INSTDIR" != ""
  ${AndIf} ${FileExists} "$INSTDIR\data\*.*"
    RMDir /r "$INSTDIR\data"
    RMDir "$INSTDIR"
  ${EndIf}
!macroend
