; The overclock task (crates/engine/src/reboot/windows.rs, CLOCK_TASK) must
; not outlive the app. An update uninstalls too, and keeps it.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    nsExec::Exec 'schtasks /Delete /TN "OSSI Optimizer - overclock" /F'
    Pop $0
  ${EndIf}
!macroend
