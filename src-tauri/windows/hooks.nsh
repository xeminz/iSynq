; iSynq - NSIS-Hooks fuer den Tauri-2-Installer
; Eingebunden ueber bundle.windows.nsis.installerHooks in tauri.conf.json.
; Der Installer laeuft perMachine (mit Adminrechten), daher darf netsh die Regel anlegen.
; Nur ASCII in dieser Datei: NSIS liest !include-Dateien ohne BOM nicht als UTF-8.
;
; Regel: nur eingehend, nur isynq.exe, nur TCP 47474, nur Profil "Privat", nur lokales Subnetz.

!macro ISYNQ_FIREWALL_DELETE
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="iSynq"'
  Pop $0 ; Rueckgabewert verwerfen (1 = keine Regel vorhanden, ist ok)
!macroend

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "iSynq: Firewall-Regel wird angelegt"
  ; Alte Regel mit gleichem Namen zuerst entfernen, damit keine Duplikate entstehen.
  !insertmacro ISYNQ_FIREWALL_DELETE
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="iSynq" dir=in action=allow program="$INSTDIR\isynq.exe" protocol=TCP localport=47474 profile=private remoteip=localsubnet'
  Pop $0
  ${If} $0 != 0
    DetailPrint "iSynq: Firewall-Regel konnte nicht angelegt werden (Code $0)"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DetailPrint "iSynq: Firewall-Regel wird entfernt"
  !insertmacro ISYNQ_FIREWALL_DELETE
!macroend
