; The uninstaller also removes what told the browsers where AudioFocus is (native_host.rs writes it
; at every start, so installing again brings it back).
!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey HKCU "Software\Mozilla\NativeMessagingHosts\audiofocus"
  DeleteRegKey HKCU "Software\Google\Chrome\NativeMessagingHosts\audiofocus"
  DeleteRegKey HKCU "Software\Microsoft\Edge\NativeMessagingHosts\audiofocus"
  DeleteRegKey HKCU "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\audiofocus"
  DeleteRegKey HKCU "Software\Vivaldi\NativeMessagingHosts\audiofocus"
  DeleteRegKey HKCU "Software\Chromium\NativeMessagingHosts\audiofocus"
  RMDir /r "$APPDATA\AudioFocus\NativeMessagingHosts"
!macroend
