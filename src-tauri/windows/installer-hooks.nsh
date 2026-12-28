; Parts of the Windows setup (-setup.exe) that Tauri's own template lacks. The
; .msi has the same in end-service.wxs.
;
; The background service runs without a window, so nothing closes it when the
; app is closed. Windows does not replace or delete a program that runs: without
; this an update keeps the old monkey-cli.exe, and an uninstall leaves it there,
; still running and started again at every login.

; Ends every program that runs from this folder, and with ALSO what is given
; there. The uninstaller itself can run from it too. PowerShell reads the folder
; from the environment, so that no character in it can end the text.
!macro LITTLE_MONKEY_END_SERVICE ALSO
  ; Asks before it closes the app, and stops here if the answer is no. The
  ; template asks again after this, and then finds nothing.
  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  System::Call 'kernel32::SetEnvironmentVariable(t "LITTLE_MONKEY_SETUP_FOLDER", t "$INSTDIR")'
  nsExec::Exec `powershell.exe -NoProfile -NonInteractive -Command "$$f=$$env:LITTLE_MONKEY_SETUP_FOLDER+'\';Get-ScheduledTask LittleMonkeyDaemon* -EA 0|Stop-ScheduledTask;$$p=@(Get-CimInstance Win32_Process|?{$$_.ExecutablePath -and $$_.ExecutablePath.StartsWith($$f,'OrdinalIgnoreCase') -and $$_.Name -ne 'uninstall.exe'}).ProcessId;if($$p){Stop-Process -Id $$p -Force -EA 0;Wait-Process -Id $$p -Timeout 20 -EA 0};${ALSO}"`
  Pop $R0
!macroend

; The template only deletes the files of its own version. The names of these
; folders change with the version of what is in them, and up to 1.13.0 the setup
; also installed one of these programs, which only tests and development need.
!macro LITTLE_MONKEY_REMOVE_OLD_FILES
  Delete "$INSTDIR\computer-use-e2e.exe"
  Delete "$INSTDIR\little-monkey-standards.exe"
  Delete "$INSTDIR\mcp_test_server.exe"
  Delete "$INSTDIR\wake-word-e2e.exe"
  RMDir /r "$INSTDIR\resources\managed-runtime"
  RMDir /r "$INSTDIR\resources\local-whisper"
  RMDir /r "$INSTDIR\resources\local-wake-word"
!macroend

!macro NSIS_HOOK_PREINSTALL
  ${If} ${FileExists} "$INSTDIR\monkey-cli.exe"
    !insertmacro LITTLE_MONKEY_END_SERVICE ""
    !insertmacro LITTLE_MONKEY_REMOVE_OLD_FILES
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode = 1
    !insertmacro LITTLE_MONKEY_END_SERVICE ""
  ${Else}
    !insertmacro LITTLE_MONKEY_END_SERVICE "Get-ScheduledTask LittleMonkeyDaemon* -EA 0|Unregister-ScheduledTask -Confirm:$$false"
  ${EndIf}
  !insertmacro LITTLE_MONKEY_REMOVE_OLD_FILES
!macroend
