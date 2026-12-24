// Opening AudioFocus when you log in. macOS keeps the list (System Settings → General → Login Items),
// so we ask it every time instead of remembering: you can change it there too.
#import <ServiceManagement/ServiceManagement.h>

int af_opens_at_login(void) {
    return SMAppService.mainAppService.status == SMAppServiceStatusEnabled;
}

// 0: done. 1: this isn't an installed .app (`tauri dev`). 2: you must allow it in System Settings, now
// open. 3: macOS said no.
int af_set_open_at_login(int on) {
    @autoreleasepool {
        if (![NSBundle.mainBundle.bundlePath hasSuffix:@".app"]) return 1;
        SMAppService *app = SMAppService.mainAppService;
        NSError *error = nil;
        if (on) [app registerAndReturnError:&error];
        else [app unregisterAndReturnError:&error];
        if (on && app.status == SMAppServiceStatusRequiresApproval) {
            [SMAppService openSystemSettingsLoginItems];
            return 2;
        }
        if (error) NSLog(@"[AudioFocus] login item: %@", error);
        return (app.status == SMAppServiceStatusEnabled) == (on != 0) ? 0 : 3;
    }
}
