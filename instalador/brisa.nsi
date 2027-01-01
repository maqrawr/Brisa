; Instalador de Brisa. Se instala solo para el usuario, sin permisos de administrador.
; Primero: cargo build --release.  Después: makensis instalador\brisa.nsi
; Con otro .exe: makensis -DORIGEN=ruta\brisa.exe instalador\brisa.nsi

Unicode true
; Brisa solo existe para Windows de 64 bits, así que su instalador también.
Target amd64-unicode
ManifestDPIAware true
ManifestSupportedOS Win10
SetCompressor /SOLID lzma
RequestExecutionLevel user

!define AUTORES "Emi Montes y Leonardo Mack"
!ifndef ORIGEN
  !define ORIGEN "..\target\release\brisa.exe"
!endif
; La versión sale del propio .exe.
!getdllversion "${ORIGEN}" V
!define VERSION "${V1}.${V2}.${V3}"
!ifndef SALIDA
  !define SALIDA "Brisa-Instalador-${VERSION}.exe"
!endif
!define ARRANQUE "Software\Microsoft\Windows\CurrentVersion\Run"
!define FICHA "Software\Microsoft\Windows\CurrentVersion\Uninstall\Brisa"

!include "MUI2.nsh"
!include "WinVer.nsh"
!include "FileFunc.nsh"

Name "Brisa"
OutFile "${SALIDA}"
; Brisa busca sus versiones nuevas en esta carpeta, por eso no se puede elegir otra.
InstallDir "$LOCALAPPDATA\Programs\Brisa"
BrandingText "Brisa ${VERSION}  ·  ${AUTORES}"
ShowInstDetails nevershow
ShowUninstDetails nevershow

!define MUI_ICON "..\assets\brisa.ico"
!define MUI_UNICON "..\assets\brisa.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "lateral.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "lateral.bmp"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_RIGHT
!define MUI_HEADERIMAGE_BITMAP "cabecera.bmp"
!define MUI_HEADERIMAGE_UNBITMAP "cabecera.bmp"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TITLE "Instalar Brisa ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Brisa pone en tu pantalla un dock con tus apps, buscador, música, clima, volumen y ajustes rápidos.$\r$\n$\r$\nSe instala solo para tu usuario y no pide permisos de administrador. Si ya la tienes, se actualiza y conserva tus ajustes.$\r$\n$\r$\nCréditos: ${AUTORES}"
!insertmacro MUI_PAGE_WELCOME
!define MUI_COMPONENTSPAGE_NODESC
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "Brisa está lista"
!define MUI_FINISHPAGE_TEXT "Haz clic derecho en el dock para abrir los ajustes. Ahí puedes elegir los widgets, tu ciudad, el botón de inicio y ocultar la barra de Windows."
!define MUI_FINISHPAGE_RUN "$INSTDIR\brisa.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Abrir Brisa"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_COMPONENTS
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Spanish"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=${LANG_SPANISH} "ProductName" "Brisa"
VIAddVersionKey /LANG=${LANG_SPANISH} "CompanyName" "${AUTORES}"
VIAddVersionKey /LANG=${LANG_SPANISH} "LegalCopyright" "© 2026 ${AUTORES}"
VIAddVersionKey /LANG=${LANG_SPANISH} "FileDescription" "Instalador de Brisa"
VIAddVersionKey /LANG=${LANG_SPANISH} "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=${LANG_SPANISH} "ProductVersion" "${VERSION}"

Var Abierta

; Pide a Brisa que se cierre, como si se pulsara Salir, y espera. Al cerrarse devuelve la barra de Windows.
!macro CerrarBrisa
  StrCpy $Abierta 0
  StrCpy $1 0
  ${Do}
    FindWindow $0 "BrisaDock"
    ${If} $0 = 0
      ${ExitDo}
    ${EndIf}
    StrCpy $Abierta 1
    SendMessage $0 ${WM_CLOSE} 0 0 /TIMEOUT=1000
    Sleep 200
    IntOp $1 $1 + 1
  ${LoopUntil} $1 > 40
!macroend

Section "Brisa" Principal
  SectionIn RO
  !insertmacro CerrarBrisa
  SetOutPath "$INSTDIR"
  ; Windows deja renombrar un programa que aún se está cerrando, pero no sobrescribirlo.
  Delete "$INSTDIR\brisa-nueva.exe"
  ${If} ${FileExists} "$INSTDIR\brisa.exe"
    Delete "$INSTDIR\brisa-anterior.exe"
    Rename "$INSTDIR\brisa.exe" "$INSTDIR\brisa-anterior.exe"
  ${EndIf}
  File "/oname=brisa.exe" "${ORIGEN}"
  File "..\LICENCIAS-DE-TERCEROS.txt"
  WriteUninstaller "$INSTDIR\Desinstalar.exe"
  CreateShortcut "$SMPROGRAMS\Brisa.lnk" "$INSTDIR\brisa.exe"

  WriteRegStr HKCU "${FICHA}" "DisplayName" "Brisa"
  WriteRegStr HKCU "${FICHA}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${FICHA}" "DisplayIcon" "$INSTDIR\brisa.exe"
  WriteRegStr HKCU "${FICHA}" "Publisher" "${AUTORES}"
  WriteRegStr HKCU "${FICHA}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${FICHA}" "UninstallString" '"$INSTDIR\Desinstalar.exe"'
  WriteRegStr HKCU "${FICHA}" "QuietUninstallString" '"$INSTDIR\Desinstalar.exe" /S'
  WriteRegDWORD HKCU "${FICHA}" "NoModify" 1
  WriteRegDWORD HKCU "${FICHA}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${FICHA}" "EstimatedSize" $0
SectionEnd

Section "Iniciar con Windows" Inicio
  WriteRegStr HKCU "${ARRANQUE}" "Brisa" '"$INSTDIR\brisa.exe"'
SectionEnd

Section "Acceso directo en el escritorio" Escritorio
  CreateShortcut "$DESKTOP\Brisa.lnk" "$INSTDIR\brisa.exe"
SectionEnd

Section "-Final"
  ${IfNot} ${SectionIsSelected} ${Inicio}
    DeleteRegValue HKCU "${ARRANQUE}" "Brisa"
  ${EndIf}
  ; Sin ventanas (/S) no hay página final: se vuelve a abrir si estaba abierta.
  ${If} ${Silent}
  ${AndIf} $Abierta = 1
    Exec '"$INSTDIR\brisa.exe"'
  ${EndIf}
SectionEnd

Function .onInit
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "Brisa necesita Windows 10 u 11." /SD IDOK
    Abort
  ${EndIf}
  ; Al actualizar se respeta lo que ya estaba elegido.
  ${If} ${FileExists} "$INSTDIR\brisa.exe"
    ReadRegStr $0 HKCU "${ARRANQUE}" "Brisa"
    ${If} $0 == ""
      !insertmacro UnselectSection ${Inicio}
    ${EndIf}
    ${IfNot} ${FileExists} "$DESKTOP\Brisa.lnk"
      !insertmacro UnselectSection ${Escritorio}
    ${EndIf}
  ${EndIf}
FunctionEnd

Section "un.Brisa" QuitarPrograma
  SectionIn RO
  !insertmacro CerrarBrisa
  ; El proceso que devuelve la barra de Windows termina un instante después.
  StrCpy $1 0
  ${Do}
    Delete "$INSTDIR\brisa.exe"
    ${IfNot} ${FileExists} "$INSTDIR\brisa.exe"
      ${ExitDo}
    ${EndIf}
    Sleep 200
    IntOp $1 $1 + 1
  ${LoopUntil} $1 > 40
  Delete "$INSTDIR\brisa-anterior.exe"
  Delete "$INSTDIR\brisa-nueva.exe"
  Delete "$INSTDIR\origen.txt"
  Delete "$INSTDIR\LICENCIAS-DE-TERCEROS.txt"
  Delete "$INSTDIR\Desinstalar.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Brisa.lnk"
  Delete "$DESKTOP\Brisa.lnk"
  DeleteRegValue HKCU "${ARRANQUE}" "Brisa"
  DeleteRegKey HKCU "${FICHA}"
SectionEnd

Section /o "un.Borrar también mis ajustes" QuitarAjustes
  RMDir /r "$APPDATA\Brisa"
SectionEnd
