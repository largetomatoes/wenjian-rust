Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
Name "问间 Rust"
OutFile "${WENJIAN_OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\WenjianRust"
InstallDirRegKey HKCU "Software\WenjianRust" "InstallPath"
VIProductVersion "0.1.0.44"
VIAddVersionKey /LANG=2052 "ProductName" "问间 Rust"
VIAddVersionKey /LANG=2052 "ProductVersion" "0.1"
VIAddVersionKey /LANG=2052 "FileVersion" "0.1.0.44"
VIAddVersionKey /LANG=2052 "FileDescription" "问间 Rust Windows x64 安装程序"
VIAddVersionKey /LANG=2052 "LegalCopyright" "西林sirens"

!include MUI2.nsh
!include LogicLib.nsh
!define MUI_ICON "${WENJIAN_ICON}"
!define MUI_UNICON "${WENJIAN_ICON}"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Function InstallPathOK
  ${If} "$INSTDIR" == "$LOCALAPPDATA\WenjianRust"
    MessageBox MB_OK|MB_ICONSTOP "请选择程序安装目录。此路径用于保存笔记与书籍。"
    Abort
  ${EndIf}
FunctionEnd

Function .onVerifyInstDir
  Call InstallPathOK
FunctionEnd

Section "问间 Rust"
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File /oname=问间.exe "${WENJIAN_EXE}"
  File /oname=WebView2Loader.dll "${WENJIAN_LOADER}"
  File /oname=AppIcon.ico "${WENJIAN_ICON}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  SetOutPath "$INSTDIR\resources\pdf"
  File /r "${WENJIAN_PDF}\*.*"

  SetOutPath "$INSTDIR"
  CreateDirectory "$SMPROGRAMS\问间 Rust"
  CreateShortCut "$SMPROGRAMS\问间 Rust\问间.lnk" "$INSTDIR\问间.exe" "" "$INSTDIR\AppIcon.ico"
  CreateShortCut "$SMPROGRAMS\问间 Rust\卸载问间.lnk" "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "Software\WenjianRust" "InstallPath" "$INSTDIR"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WenjianRust" "DisplayName" "问间 Rust"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WenjianRust" "DisplayVersion" "0.1"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WenjianRust" "DisplayIcon" "$INSTDIR\AppIcon.ico"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WenjianRust" "Publisher" "西林sirens"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WenjianRust" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WenjianRust" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WenjianRust" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$SMPROGRAMS\问间 Rust\问间.lnk"
  Delete "$SMPROGRAMS\问间 Rust\卸载问间.lnk"
  RMDir "$SMPROGRAMS\问间 Rust"
  Delete "$INSTDIR\问间.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\AppIcon.ico"
  Delete "$INSTDIR\Uninstall.exe"
  !include "${WENJIAN_UNINSTALL_FILES}"
  DeleteRegKey HKCU "Software\WenjianRust"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WenjianRust"
  RMDir "$INSTDIR"
SectionEnd
