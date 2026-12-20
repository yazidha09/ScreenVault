; Gives the Print Screen key back to Windows when ScreenVault is uninstalled, see src/print_screen.rs.
; Not when it is only replaced by a newer version.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    ClearErrors
    ReadRegDWORD $0 HKCU "Software\ScreenVault" "PrintScreenBefore"
    ${IfNot} ${Errors}
      ${If} $0 = 2
        DeleteRegValue HKCU "Control Panel\Keyboard" "PrintScreenKeyForSnippingEnabled"
      ${Else}
        WriteRegDWORD HKCU "Control Panel\Keyboard" "PrintScreenKeyForSnippingEnabled" $0
      ${EndIf}
      DeleteRegValue HKCU "Software\ScreenVault" "PrintScreenBefore"
      DeleteRegKey /ifempty HKCU "Software\ScreenVault"
    ${EndIf}
  ${EndIf}
!macroend
