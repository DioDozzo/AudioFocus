// macOS's own play and pause (MediaRemote, private), for a film app without AppleScript, e.g. Prime Video.
// macOS answers only its own programs: this library is loaded by /usr/bin/perl (see system.rs), which calls
// af_system_command. It reads what to do from the environment and writes the answer on one line.
//   AF_COMMAND=last                    → "last <bundle ID>" of the last player, "" if none
//   AF_COMMAND=pause|play AF_ONLY=<id>  → "sent", or "not <bundle ID>" when the last player is another app:
//                                        the command goes to the last player, whatever app we name
// Measured in guide 23 on macOS 27.2.1: a voice message or a call doesn't become the last player, so the
// command reaches the film; a hidden Prime Video pauses itself.
#import <AppKit/AppKit.h>
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>

typedef void (*GetPID)(dispatch_queue_t, void (^)(int));
typedef Boolean (*SendCommand)(int, CFDictionaryRef);

static NSString *lastPlayer(GetPID getPID) {
    __block int pid = -1;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    getPID(dispatch_get_global_queue(0, 0), ^(int p) {
        pid = p;
        dispatch_semaphore_signal(done);
    });
    if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 1500 * NSEC_PER_MSEC)) != 0) return nil;
    if (pid <= 0) return @"";
    return [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier ?: @"";
}

// An XSUB for perl: its arguments are ignored.
void af_system_command(void *perl, void *cv) {
    (void)perl;
    (void)cv;
    @autoreleasepool {
        void *mr = dlopen("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote", RTLD_NOW);
        GetPID getPID = mr ? (GetPID)dlsym(mr, "MRMediaRemoteGetNowPlayingApplicationPID") : NULL;
        SendCommand send = mr ? (SendCommand)dlsym(mr, "MRMediaRemoteSendCommand") : NULL;
        if (!getPID || !send) {
            puts("error MediaRemote not found");
            return;
        }
        const char *command = getenv("AF_COMMAND");
        NSString *last = lastPlayer(getPID);
        if (!last) {
            puts("error no answer");
        } else if (!command || !strcmp(command, "last")) {
            printf("last %s\n", last.UTF8String);
        } else {
            const char *only = getenv("AF_ONLY");
            if (!only || ![last isEqualToString:@(only)]) {
                printf("not %s\n", last.UTF8String);
            } else {
                // 0 play, 1 pause
                puts(send(strcmp(command, "play") ? 1 : 0, NULL) ? "sent" : "error refused");
            }
        }
        fflush(stdout);
    }
}
