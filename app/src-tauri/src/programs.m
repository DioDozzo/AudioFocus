// What macOS knows about the running programs.
#import <Security/Security.h>
#import <AppKit/AppKit.h>
#import <IOKit/pwr_mgt/IOPMLib.h>

// Which programs keep the screen on now, as `pmset -g assertions` shows, and for how many seconds: the last time
// each one asked for it.
int af_screen_awake_pids(int *pids, double *ages, int max) {
    @autoreleasepool {
        CFDictionaryRef all = NULL;
        if (IOPMCopyAssertionsByProcess(&all) != kIOReturnSuccess || !all) return 0;
        NSDictionary<NSNumber *, NSArray<NSDictionary *> *> *by_process = CFBridgingRelease(all);
        int count = 0;
        for (NSNumber *pid in by_process) {
            double age = -1;
            for (NSDictionary *assertion in by_process[pid]) {
                // "PreventUserIdleDisplaySleep", and the older "NoDisplaySleepAssertion" (Chromium)
                BOOL display = [assertion[(__bridge NSString *)kIOPMAssertionTypeKey] containsString:@"Display"];
                if (display && [assertion[(__bridge NSString *)kIOPMAssertionLevelKey] intValue] != 0) {
                    // Not in the headers of macOS: without it, on since always
                    NSDate *start = assertion[@"AssertStartWhen"];
                    double its_age = [start isKindOfClass:NSDate.class] ? MAX(0, -start.timeIntervalSinceNow) : DBL_MAX;
                    age = age < 0 ? its_age : MIN(age, its_age);
                }
            }
            if (age >= 0 && count < max) {
                pids[count] = pid.intValue;
                ages[count++] = age;
            }
        }
        return count;
    }
}

// The windows of a program that stay in front of the others, like the one of a call that rings. Not its menus,
// which are further in front. Their titles would need a permission: we don't ask for them.
int af_windows_in_front(int pid, unsigned int *windows, int max) {
    @autoreleasepool {
        NSArray<NSDictionary *> *all = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID));
        int count = 0;
        for (NSDictionary *window in all) {
            if ([window[(__bridge NSString *)kCGWindowOwnerPID] intValue] != pid) continue;
            if ([window[(__bridge NSString *)kCGWindowLayer] intValue] != kCGFloatingWindowLevel) continue;
            if (count < max) windows[count++] = [window[(__bridge NSString *)kCGWindowNumber] unsignedIntValue];
        }
        return count;
    }
}

// The pid of an open app, 0 if it isn't open.
int af_app_pid(const char *bundle_id) {
    @autoreleasepool {
        return [NSRunningApplication runningApplicationsWithBundleIdentifier:@(bundle_id)].firstObject.processIdentifier;
    }
}

// May AudioFocus control this app? 0 yes, -1743 no, -1744 macOS hasn't asked you yet, -600 the app is closed.
// `ask`: shows you the request if it's the first time, and waits for your answer. Never on the main thread.
int af_may_control(const char *bundle_id, int ask) {
    @autoreleasepool {
        NSAppleEventDescriptor *app = [NSAppleEventDescriptor descriptorWithBundleIdentifier:@(bundle_id)];
        return AEDeterminePermissionToAutomateTarget(app.aeDesc, typeWildCard, typeWildCard, ask != 0);
    }
}

// How macOS recognizes this build of AudioFocus when it remembers a permission: with a certificate it's the same
// for every version, without one it's a hash that changes each time. 0 if it can't be read.
int af_signature(char *buffer, int size) {
    SecCodeRef code = NULL;
    SecStaticCodeRef on_disk = NULL;
    SecRequirementRef requirement = NULL;
    CFStringRef text = NULL;
    int ok = SecCodeCopySelf(kSecCSDefaultFlags, &code) == errSecSuccess
        && SecCodeCopyStaticCode(code, kSecCSDefaultFlags, &on_disk) == errSecSuccess
        && SecCodeCopyDesignatedRequirement(on_disk, kSecCSDefaultFlags, &requirement) == errSecSuccess
        && SecRequirementCopyString(requirement, kSecCSDefaultFlags, &text) == errSecSuccess
        && CFStringGetCString(text, buffer, size, kCFStringEncodingUTF8);
    if (text) CFRelease(text);
    if (requirement) CFRelease(requirement);
    if (on_disk) CFRelease(on_disk);
    if (code) CFRelease(code);
    return ok;
}

int af_is_installed(const char *bundle_id) {
    @autoreleasepool {
        return [NSWorkspace.sharedWorkspace URLForApplicationWithBundleIdentifier:@(bundle_id)] != nil;
    }
}

// Our icon in the Dock. Later, not now: the Dock first has to notice that we want to be there.
void af_set_dock_icon(const void *data, size_t size) {
    // nil: the icon of the app itself
    NSImage *icon = size ? [[NSImage alloc] initWithData:[NSData dataWithBytes:data length:size]] : nil;
    dispatch_async(dispatch_get_main_queue(), ^{ NSApp.applicationIconImage = icon; });
}
