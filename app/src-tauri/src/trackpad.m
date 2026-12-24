// After you lift your fingers a trackpad goes on scrolling by itself for about a second, and a web page
// can't tell: the volume would slip away from where you left it. So when the settings window says that a
// gesture moves a slider, its tail never reaches the page.
#import <AppKit/AppKit.h>
#include <stdatomic.h>

static atomic_bool on_slider;

void af_trackpad_on_slider(void) {
    atomic_store(&on_slider, true);
}

/// Once, on the main thread.
void af_trackpad_watch(void) {
    [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskScrollWheel handler:^NSEvent *(NSEvent *event) {
        if (event.phase == NSEventPhaseBegan) atomic_store(&on_slider, false); // a new gesture
        return event.momentumPhase != NSEventPhaseNone && atomic_load(&on_slider) ? nil : event;
    }];
}
