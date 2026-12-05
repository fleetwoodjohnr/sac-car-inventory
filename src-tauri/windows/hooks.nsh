; Uninstalling (Settings > Apps) pre-ticks "Delete the application data", so the next install
; starts fresh; untick it to keep the inventory. In-app updates never run the uninstaller, and the
; template never deletes data in update mode.
!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\" /DELETEAPPDATA"
!macroend
