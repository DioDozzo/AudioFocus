// A notification from AudioFocus. macOS asks you once whether AudioFocus may show them.
#import <Foundation/Foundation.h>
#import <UserNotifications/UserNotifications.h>

// 0 if this program isn't an installed app (e.g. `tauri dev`): macOS gives notifications only to apps.
int af_notify(const char *title, const char *body) {
    if (!NSBundle.mainBundle.bundleIdentifier) return 0;
    NSString *t = @(title), *b = @(body);
    UNUserNotificationCenter *center = UNUserNotificationCenter.currentNotificationCenter;
    [center requestAuthorizationWithOptions:UNAuthorizationOptionAlert completionHandler:^(BOOL granted, NSError *error) {
        if (!granted) {
            NSLog(@"[AudioFocus] notifications not allowed: %@", error);
            return;
        }
        UNMutableNotificationContent *content = [UNMutableNotificationContent new];
        content.title = t;
        content.body = b;
        UNNotificationRequest *request = [UNNotificationRequest requestWithIdentifier:NSUUID.UUID.UUIDString content:content trigger:nil];
        [center addNotificationRequest:request withCompletionHandler:nil];
    }];
    return 1;
}
