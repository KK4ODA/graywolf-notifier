; Hooks into Tauri's NSIS installer.
;
; An update downloads this installer, starts it with /UPDATE and closes the notifier at once.
; The installer then checks for a running notifier (CheckIfAppIsRunning) and gives up at the
; first refusal to close, which a program still on its way out can give (tauri-apps/tauri#16277;
; Aether HF's installers met it on two Windows 11 computers). So an update first waits, up to
; 10 s, for the old notifier to be gone. An installer started by hand does not wait: the
; template's own check asks to close a running notifier, as before.

!macro NSIS_HOOK_PREINSTALL
  ${If} $UpdateMode = 1
    StrCpy $R9 0
    gw_wait_for_exit:
      StrCpy $R8 "gone"
      !insertmacro RestartManager_StartSession $R0
      ${If} $R0 != ""
        !insertmacro RestartManager_RegisterFile $R0 "$INSTDIR\${MAINBINARYNAME}.exe"
        ${If} $0 = 0
          ; ERROR_MORE_DATA: a process still holds the program file.
          System::Call 'RSTRTMGR::RmGetList(p R0, *i .r1, *i .r2, p 0, *i .r3) i .r0'
          ${If} $0 = ${ERROR_MORE_DATA}
            StrCpy $R8 "running"
          ${EndIf}
        ${EndIf}
        !insertmacro RestartManager_EndSession $R0
      ${EndIf}
      ${If} $R8 == "running"
      ${AndIf} $R9 < 50
        Sleep 200
        IntOp $R9 $R9 + 1
        Goto gw_wait_for_exit
      ${EndIf}
  ${EndIf}
!macroend
