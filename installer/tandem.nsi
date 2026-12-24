; Makes the installer from the finished program:
;   cargo build --release
;   makensis installer\tandem.nsi
;
; The names of the folder, the file and the registry keys are those that versions
; before 0.7 used, so that a new version takes the place of an old one.

Unicode true
ManifestDPIAware true
ManifestDPIAwareness PerMonitorV2
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh

; Can be given with /D, to try the installer next to a real installation.
!ifndef NAME
  !define NAME "Tandem Launcher"
!endif
!define PROGRAM "tandem-launcher.exe"
; makensis works from the folder of this file.
!define ROOT ".."
!ifndef BUILT
  !define BUILT "${ROOT}\target\release\${PROGRAM}"
!endif
!ifndef DATA
  !define DATA "com.tandemlauncher.app"
!endif
!define KEY "Software\${NAME}\${NAME}"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define APPROVED "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

!getdllversion "${BUILT}" V
!define VERSION "${V1}.${V2}.${V3}"

Name "${NAME}"
BrandingText " "
OutFile "${ROOT}\target\release\${NAME}_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\${NAME}"
InstallDirRegKey HKCU "${KEY}" ""

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME}"
VIAddVersionKey "LegalCopyright" "HTKyuu"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!define MUI_ICON "${ROOT}\assets\logo\tandem.ico"
!define MUI_UNICON "${ROOT}\assets\logo\tandem.ico"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${PROGRAM}"
; There is no readme to show. Its box is for the shortcut.
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!insertmacro MUI_PAGE_FINISH

!define MUI_COMPONENTSPAGE_NODESC
!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Windows doesn't let anyone write to a program that runs. It isn't just ended,
; because the launcher first has to bring back the Roblox windows it has hidden.
!macro WaitUntilClosed
  ${DoWhile} ${FileExists} "$INSTDIR\${PROGRAM}"
    ClearErrors
    FileOpen $0 "$INSTDIR\${PROGRAM}" a
    ${IfNot} ${Errors}
      FileClose $0
      ${ExitDo}
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION \
      "${NAME} is running. Right-click its icon in the tray, choose Quit, then press Retry." \
      /SD IDCANCEL IDRETRY +2
      Abort "${NAME} is running."
  ${Loop}
!macroend

Function DesktopShortcut
  CreateShortcut "$DESKTOP\${NAME}.lnk" "$INSTDIR\${PROGRAM}"
FunctionEnd

Section "Install"
  SetOutPath $INSTDIR
  !insertmacro WaitUntilClosed

  File "/oname=${PROGRAM}" "${BUILT}"
  File "${ROOT}\LICENSE.md"
  File "${ROOT}\THIRD-PARTY.md"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "${KEY}" "" $INSTDIR
  WriteRegStr HKCU "${UNINSTALL}" "MainBinaryName" "${PROGRAM}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" '"$INSTDIR\${PROGRAM}"'
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K /G=0" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0

  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${PROGRAM}"
  ${If} ${Silent}
    Call DesktopShortcut
  ${EndIf}

  ; The browser files of the window that versions before 0.7 had.
  RMDir /r "$LOCALAPPDATA\${DATA}\EBWebView"
  RMDir "$LOCALAPPDATA\${DATA}"
SectionEnd

Section "un.${NAME}"
  SectionIn RO
  !insertmacro WaitUntilClosed

  Delete "$INSTDIR\${PROGRAM}"
  Delete "$INSTDIR\LICENSE.md"
  Delete "$INSTDIR\THIRD-PARTY.md"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"
  DeleteRegValue HKCU "${RUN}" "${NAME}"
  DeleteRegValue HKCU "${APPROVED}" "${NAME}"
  DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd

Section /o "un.Delete the application data"
  DeleteRegKey HKCU "${KEY}"
  DeleteRegKey /ifempty HKCU "Software\${NAME}"
  RMDir /r "$APPDATA\${DATA}"
  RMDir /r "$LOCALAPPDATA\${DATA}"
SectionEnd
