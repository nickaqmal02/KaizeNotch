; Extra steps for the setup program (KaizeNotch_x.y.z_x64-setup.exe). Tauri puts these macros into
; its own installer script (bundle > windows > nsis > installerHooks in tauri.conf.json).
;
; Start with Windows: the setup asks once, "Open KaizeNotch every time Windows starts?".
;   Yes  writes the same value the app's own switch writes: "KaizeNotch" under
;        HKCU\Software\Microsoft\Windows\CurrentVersion\Run, the program's path in quotes
;        (src-tauri/src/autostart.rs; keep the two in step).
;   No   writes nothing there.
; Either way it leaves HKCU\Software\KaizeNotch\StartupAsked, so the app does not ask again.
; It does not ask when the answer is already known (it is on, or it was asked before), in an update,
; or in a silent or passive install (those keep whatever is set: off stays off).

!define KN_RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define KN_APPROVED "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
!define KN_KEY "Software\KaizeNotch"

!macro NSIS_HOOK_POSTINSTALL
  ${If} $PassiveMode <> 1
  ${AndIf} $UpdateMode <> 1
  ${AndIfNot} ${Silent}
    ReadRegStr $R0 HKCU "${KN_RUN}" "KaizeNotch"
    ReadRegStr $R1 HKCU "${KN_KEY}" "StartupAsked"
    ${If} $R0 == ""
    ${AndIf} $R1 == ""
      ${If} ${Cmd} `MessageBox MB_YESNO|MB_ICONQUESTION "Open KaizeNotch every time Windows starts?$\n$\nYou can change this any time: the menu behind the three dots at the bottom right of KaizeNotch, or the tray icon." /SD IDNO IDYES`
        WriteRegStr HKCU "${KN_RUN}" "KaizeNotch" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
      ${EndIf}
      WriteRegStr HKCU "${KN_KEY}" "StartupAsked" "1"
    ${EndIf}
  ${EndIf}
!macroend

; Uninstalling (not an update): stop starting it with Windows, if the entry is this installation's
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    ReadRegStr $R0 HKCU "${KN_RUN}" "KaizeNotch"
    ${If} $R0 == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
      DeleteRegValue HKCU "${KN_RUN}" "KaizeNotch"
      DeleteRegValue HKCU "${KN_APPROVED}" "KaizeNotch"
    ${EndIf}
    DeleteRegValue HKCU "${KN_KEY}" "StartupAsked"
    DeleteRegKey /ifempty HKCU "${KN_KEY}"
  ${EndIf}
!macroend
