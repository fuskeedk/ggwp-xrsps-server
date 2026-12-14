; OpusMail Windows installer (NSIS)
; Build: makensis packaging/windows/opusmail.nsi
; Expects opusmail.exe next to this script (copied from cargo release target).

!define APP_NAME "OpusMail"
!define APP_VERSION "0.1.0"
!define APP_PUBLISHER "OpusMail"
!define APP_EXE "opusmail.exe"
!define INSTALL_DIR "$PROGRAMFILES64\OpusMail"

Name "${APP_NAME}"
OutFile "OpusMail-Setup-${APP_VERSION}.exe"
InstallDir "${INSTALL_DIR}"
RequestExecutionLevel admin
Unicode true
SetCompressor /SOLID lzma

Page directory
Page instfiles

Section "Install"
  SetOutPath "$INSTDIR"
  File "${APP_EXE}"

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateDirectory "$SMPROGRAMS\OpusMail"
  CreateShortCut "$SMPROGRAMS\OpusMail\OpusMail.lnk" "$INSTDIR\${APP_EXE}"
  CreateShortCut "$DESKTOP\OpusMail.lnk" "$INSTDIR\${APP_EXE}"

  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpusMail" "DisplayName" "${APP_NAME}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpusMail" "UninstallString" "$INSTDIR\Uninstall.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpusMail" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpusMail" "Publisher" "${APP_PUBLISHER}"
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpusMail" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpusMail" "NoRepair" 1
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\OpusMail\OpusMail.lnk"
  RMDir "$SMPROGRAMS\OpusMail"
  Delete "$DESKTOP\OpusMail.lnk"

  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\OpusMail"
SectionEnd
