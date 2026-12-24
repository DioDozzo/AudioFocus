// The real Liquid Glass inside the window's page: WebKit can draw it ("-apple-visual-effect" in CSS,
// see style.css) but only for who asks, and there is no public way to ask.
#import <AppKit/AppKit.h>
#import <objc/message.h>

void af_allow_glass(void *webview) {
    id view = (__bridge id)webview;
    SEL allow = NSSelectorFromString(@"_setUseSystemAppearance:");
    if ([view respondsToSelector:allow]) ((void (*)(id, SEL, BOOL))objc_msgSend)(view, allow, YES);
}

// From its middle, as a window of the system does, and without leaving the screen.
void af_set_window_width(void *pointer, double width) {
    NSWindow *window = (__bridge NSWindow *)pointer;
    NSRect frame = window.frame, screen = (window.screen ?: NSScreen.mainScreen).visibleFrame;
    width = fmin(width, screen.size.width);
    frame.origin.x -= (width - frame.size.width) / 2;
    frame.origin.x = fmax(NSMinX(screen), fmin(NSMaxX(screen) - width, frame.origin.x));
    frame.size.width = width;
    [window setFrame:frame display:YES animate:window.visible];
}

// 0: as macOS is, 1: light, 2: dark. It decides the glass, the menus and what the page's media queries say.
void af_set_window_appearance(void *pointer, int mode) {
    NSWindow *window = (__bridge NSWindow *)pointer;
    window.appearance = mode ? [NSAppearance appearanceNamed:mode == 1 ? NSAppearanceNameAqua : NSAppearanceNameDarkAqua] : nil;
}

int af_system_is_dark(void) {
    NSAppearanceName name = [NSApp.effectiveAppearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]];
    return [name isEqualToString:NSAppearanceNameDarkAqua];
}

// Recolors the glass that is already there: making a new one moves the page into it, and a slider
// you are dragging would let go.
void af_set_glass_tint(void *pointer, double red, double green, double blue, double alpha) {
    NSWindow *window = (__bridge NSWindow *)pointer;
    id glass = [(window.contentView.superview ?: window.contentView) viewWithTag:96945937]; // window-vibrancy's
    if ([glass respondsToSelector:@selector(setTintColor:)]) [glass setTintColor:[NSColor colorWithRed:red green:green blue:blue alpha:alpha]];
}

// The text size of System Settings > Accessibility > Display, as macOS saves it ("DEFAULT", "L"...).
void af_text_size_category(char *out, int size) {
    CFStringRef domain = CFSTR("com.apple.universalaccess");
    CFPreferencesAppSynchronize(domain);
    id all = CFBridgingRelease(CFPreferencesCopyAppValue(CFSTR("FontSizeCategory"), domain));
    id global = [all isKindOfClass:NSDictionary.class] ? all[@"global"] : nil;
    out[0] = 0;
    if ([global isKindOfClass:NSString.class]) [global getCString:out maxLength:size encoding:NSUTF8StringEncoding];
}
