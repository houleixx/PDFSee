Unicode true
RequestExecutionLevel user
Name "PDFSee"
BrandingText "PDFSee ${AppVersion}"
OutFile "${OutputFile}"
InstallDir "$LOCALAPPDATA\Programs\PDFSee"
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\PDFSee"
!define PROG_ID "PDFSeeDesktop.PDF"
!define CAPABILITIES "Software\PDFSee Desktop\Capabilities"
!define MUI_ICON "${AppIcon}"
!define MUI_UNICON "${AppIcon}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\pdfsee.exe"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

LangString UnsupportedArchitecture ${LANG_ENGLISH} "This installer requires a supported 64-bit Windows architecture."
LangString UnsupportedArchitecture ${LANG_SIMPCHINESE} "此安装包需要受支持的 64 位 Windows 架构。"
LangString LegacyInstallation ${LANG_ENGLISH} "Uninstall the previous Inno Setup version of PDFSee from Windows Settings, then run this installer again."
LangString LegacyInstallation ${LANG_SIMPCHINESE} "请在 Windows 设置中卸载之前的 Inno Setup 版 PDFSee，再重新运行此安装包。"
LangString FileInUse ${LANG_ENGLISH} "Setup cannot replace the PDFSee program files. Save your work, close PDFSee, and retry."
LangString FileInUse ${LANG_SIMPCHINESE} "无法替换 PDFSee 程序文件。请保存文档并完全退出 PDFSee，然后重试。"

LangString DesktopShortcut ${LANG_ENGLISH} "Desktop shortcut"
LangString DesktopShortcut ${LANG_SIMPCHINESE} "桌面快捷方式"

Var NativeArch

Function .onInit
  SetShellVarContext current
  SetRegView 64
  ${If} ${IsNativeARM64}
    StrCpy $NativeArch "arm64"
  ${ElseIf} ${IsNativeAMD64}
    StrCpy $NativeArch "x64"
  ${Else}
    Goto unsupported
  ${EndIf}
!ifdef AppArch
  StrCmp $NativeArch "${AppArch}" 0 unsupported
!endif
  Return
unsupported:
  MessageBox MB_ICONSTOP "$(UnsupportedArchitecture)" /SD IDOK
  SetErrorLevel 2
  Quit
FunctionEnd

!macro CheckUnlocked file
  IfFileExists "$INSTDIR\${file}" 0 +5
  ; Opening with DELETE access checks whether Windows lets us replace the file.
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\${file}", i 0x10000, i 7, p 0, i 3, i 0, p 0) p.r0'
  IntCmp $0 -1 0 +2 +2
  Goto files_in_use
  System::Call 'kernel32::CloseHandle(p r0)'
!macroend

Section "PDFSee"
  SectionIn RO
  ; Uninstall records from the Inno version could otherwise still own files
  ; in this directory or remove the PDF association from the NSIS version.
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\PDFSeeDesktop.arm64_is1" "UninstallString"
  StrCmp $0 "" +2
  Goto legacy_install
  ReadRegStr $0 HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\PDFSeeDesktop.x64_is1" "UninstallString"
  StrCmp $0 "" +2
  Goto legacy_install

  !insertmacro CheckUnlocked "pdfsee.exe"
  !insertmacro CheckUnlocked "pdfium.dll"
  SetOutPath "$INSTDIR"
!ifdef Arm64PayloadDir
  ${If} $NativeArch == "arm64"
    File /r "${Arm64PayloadDir}\*"
  ${Else}
    File /r "${X64PayloadDir}\*"
  ${EndIf}
!else
  File /r "${PayloadDir}\*"
!endif
  File /oname=PDFSee.ico "${AppIcon}"
  WriteUninstaller "$INSTDIR\Uninstall PDFSee.exe"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "PDFSee"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${AppVersion}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\PDFSee.ico"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '$\"$INSTDIR\Uninstall PDFSee.exe$\"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1

  CreateDirectory "$SMPROGRAMS\PDFSee"
  CreateShortCut "$SMPROGRAMS\PDFSee\PDFSee.lnk" "$INSTDIR\pdfsee.exe" "" "$INSTDIR\PDFSee.ico"
  WriteRegStr HKCU "Software\Classes\${PROG_ID}" "" "PDF document"
  WriteRegStr HKCU "Software\Classes\${PROG_ID}\DefaultIcon" "" "$INSTDIR\pdfsee.exe,0"
  WriteRegStr HKCU "Software\Classes\${PROG_ID}\Application" "ApplicationIcon" "$INSTDIR\pdfsee.exe,0"
  WriteRegStr HKCU "Software\Classes\${PROG_ID}\shell\open\command" "" '$\"$INSTDIR\pdfsee.exe$\" $\"%1$\"'
  WriteRegStr HKCU "Software\Classes\.pdf\OpenWithProgids" "${PROG_ID}" ""
  WriteRegStr HKCU "${CAPABILITIES}" "ApplicationName" "PDFSee"
  WriteRegStr HKCU "${CAPABILITIES}" "ApplicationIcon" "$INSTDIR\pdfsee.exe,0"
  WriteRegStr HKCU "${CAPABILITIES}" "ApplicationDescription" "PDF reader and editor"
  WriteRegStr HKCU "${CAPABILITIES}\FileAssociations" ".pdf" "${PROG_ID}"
  WriteRegStr HKCU "Software\RegisteredApplications" "PDFSee" "${CAPABILITIES}"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  Goto done
legacy_install:
  MessageBox MB_ICONEXCLAMATION "$(LegacyInstallation)" /SD IDOK
  SetErrorLevel 3
  Quit
files_in_use:
  MessageBox MB_ICONEXCLAMATION "$(FileInUse)" /SD IDOK
  SetErrorLevel 4
  Quit
done:
SectionEnd

Section /o "$(DesktopShortcut)"
  CreateShortCut "$DESKTOP\PDFSee.lnk" "$INSTDIR\pdfsee.exe" "" "$INSTDIR\PDFSee.ico"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "DesktopShortcut" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 64
  !insertmacro CheckUnlocked "pdfsee.exe"
  !insertmacro CheckUnlocked "pdfium.dll"
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  ${If} $0 == $INSTDIR
    ReadRegDWORD $1 HKCU "${UNINSTALL_KEY}" "DesktopShortcut"
    ${If} $1 == 1
      Delete "$DESKTOP\PDFSee.lnk"
    ${EndIf}
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
    Delete "$SMPROGRAMS\PDFSee\PDFSee.lnk"
    RMDir "$SMPROGRAMS\PDFSee"
  ${EndIf}
  ReadRegStr $0 HKCU "Software\Classes\${PROG_ID}\shell\open\command" ""
  ${If} $0 == '$\"$INSTDIR\pdfsee.exe$\" $\"%1$\"'
    DeleteRegKey HKCU "Software\Classes\${PROG_ID}"
    DeleteRegValue HKCU "Software\Classes\.pdf\OpenWithProgids" "${PROG_ID}"
    DeleteRegKey HKCU "${CAPABILITIES}"
    DeleteRegValue HKCU "Software\RegisteredApplications" "PDFSee"
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  ${EndIf}
  !include "${UninstallFiles}"
  Delete "$INSTDIR\PDFSee.ico"
  Delete "$INSTDIR\Uninstall PDFSee.exe"
  RMDir "$INSTDIR"
  Goto done
files_in_use:
  MessageBox MB_ICONEXCLAMATION "$(FileInUse)" /SD IDOK
  SetErrorLevel 4
  Quit
done:
SectionEnd
