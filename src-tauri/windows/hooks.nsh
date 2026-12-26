; The app was called Hostdeck until 0.4.0. For Windows, another name is another app: without this, the update would leave the
; two installed. The data stays where it is, because the identifier did not change.
!define OLD_NAME "Hostdeck"
!define OLD_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLD_NAME}"

!macro NSIS_HOOK_POSTINSTALL
  Push $R0
  Push $R1
  ReadRegStr $R0 HKCU "${OLD_KEY}" "InstallLocation"
  ; The value is written between quotes.
  StrCpy $R1 $R0 1
  ${If} $R1 == '"'
    StrCpy $R0 $R0 -1 1
  ${EndIf}
  ${If} $R0 != ""
  ${AndIf} $R0 != $INSTDIR
  ${AndIf} ${FileExists} "$R0\uninstall.exe"
    ; An update does not create shortcuts, and the uninstaller below removes the old ones.
    CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${If} ${FileExists} "$DESKTOP\${OLD_NAME}.lnk"
      CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
    ; With `_?=` it runs in place, so that ExecWait waits for it, but it cannot delete itself.
    ExecWait '"$R0\uninstall.exe" /S _?=$R0' $R1
    ${If} $R1 = 0
      Delete "$R0\uninstall.exe"
      RMDir "$R0"
    ${EndIf}
  ${EndIf}
  Pop $R1
  Pop $R0
!macroend
