; Per-user installer for Clept (no admin rights), built by the release workflow:
;   makensis -DVERSION=<x.y.z> -DEXE=<clept.exe> -DWINDOW=<clept-window.exe> \
;     -DLICENSE=<LICENSE> -DNOTICES=<THIRD-PARTY-NOTICES.md> -DICON=<icon.ico> \
;     -DOUTPUT=<Setup.exe> packaging/windows/installer.nsi
; The portable zip holds the same files; settings and encrypted history live in
; %LOCALAPPDATA%\Clept either way and are kept on uninstall.
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"

Name "Clept"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\Clept"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 64

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\clept.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Clept"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1033 "ProductName" "Clept"
VIAddVersionKey /LANG=1033 "FileDescription" "Clept installer"
VIAddVersionKey /LANG=1033 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Copyright (c) 2026 Microck"

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Clept"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "Clept requires 64-bit Windows."
    Abort
  ${EndIf}
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "Clept requires Windows 10 or newer."
    Abort
  ${EndIf}
FunctionEnd

; Both the tray and the hidden list window stay loaded, so both have to stop before files can be replaced.
!macro StopClept
  nsExec::Exec 'taskkill /f /im clept.exe'
  Pop $0
  nsExec::Exec 'taskkill /f /im clept-window.exe'
  Pop $0
  Sleep 300
!macroend

Section "Clept"
  SetShellVarContext current
  SetRegView 64
  !insertmacro StopClept
  SetOutPath "$INSTDIR"
  File "/oname=clept.exe" "${EXE}"
  File "/oname=clept-window.exe" "${WINDOW}"
  File "/oname=LICENSE" "${LICENSE}"
  File "/oname=THIRD-PARTY-NOTICES.md" "${NOTICES}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Clept.lnk" "$INSTDIR\clept.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Clept"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Microck"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://clept.micr.dev"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\clept.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  !insertmacro StopClept
  Delete "$INSTDIR\clept.exe"
  Delete "$INSTDIR\clept-window.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.md"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Clept.lnk"
  ; Start with Windows points at the removed exe (src/win.rs).
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Clept"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
