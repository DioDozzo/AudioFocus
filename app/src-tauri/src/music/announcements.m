// Spotify and Apple Music tell every app when they start and stop playing (measured 24 Nov for
// Spotify: before osascript and Core Audio notice, and also with the play key).
#import <Foundation/Foundation.h>

static void (*announced)(const char *bundle_id, int playing);

@interface AFMusicListener : NSObject
@end
@implementation AFMusicListener
- (void)changed:(NSNotification *)note {
    BOOL spotify = [note.name hasPrefix:@"com.spotify"];
    announced(spotify ? "com.spotify.client" : "com.apple.Music",
              [note.userInfo[@"Player State"] isEqual:@"Playing"]);
}
@end

// Call it on the main thread: they arrive there.
void af_listen_to_music(void (*callback)(const char *, int)) {
    static AFMusicListener *listener; // the center doesn't keep it alive
    announced = callback;
    listener = [AFMusicListener new];
    for (NSString *name in @[ @"com.spotify.client.PlaybackStateChanged", @"com.apple.Music.playerInfo" ]) {
        // Immediately: by default macOS holds them back until you switch to our app
        [NSDistributedNotificationCenter.defaultCenter addObserver:listener selector:@selector(changed:) name:name
            object:nil suspensionBehavior:NSNotificationSuspensionBehaviorDeliverImmediately];
    }
}
