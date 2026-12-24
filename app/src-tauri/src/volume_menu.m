// A volume slider in the menu bar menu for each app playing now. Tauri's menus have no sliders, so we
// add the rows to its native menu, just above "Settings…", each time you open it. The right click on the
// icon, which doesn't open the menu, is here too.
#import <AppKit/AppKit.h>

typedef void (*AFOpening)(void);
typedef void (*AFRightClicked)(void);
typedef void (*AFChanged)(const char *app, const char *name, float volume, int save);

static const CGFloat ROW_WIDTH = 292, ROW_HEIGHT = 26, LEFT = 24, ICON = 16, ICON_GAP = 6, RIGHT = 14, NAME = 96, PERCENT = 38, GAP = 8;

// The same symbols as in the settings window (app_glyph.m)
char *af_app_glyph(const char *bundle_id);
char *af_system_symbol(const char *name);

/// The symbol of a row, in the colour of the menu's text. nil if there is none.
static NSImage *symbol_of(NSString *app) {
    static NSMutableDictionary<NSString *, id> *known; // making one takes a moment
    if (!known) known = [NSMutableDictionary new];
    if (!known[app]) {
        char *png = [app isEqualToString:@"system-sounds"] ? af_system_symbol("bell.fill") : af_app_glyph(app.UTF8String);
        NSData *data = png ? [[NSData alloc] initWithBase64EncodedString:@(png) options:0] : nil;
        free(png);
        NSImage *image = data ? [[NSImage alloc] initWithData:data] : nil;
        image.size = NSMakeSize(ICON, ICON);
        image.template = YES;
        known[app] = image ?: (id)NSNull.null;
    }
    return [known[app] isKindOfClass:NSImage.class] ? known[app] : nil;
}

@interface AFVolumeRow : NSView
@property(copy) NSString *app;
@property(copy) NSString *name;
@property(strong) NSSlider *slider;
@property(strong) NSTextField *percent;
@property AFChanged changed;
@property float target; // where a scroll is taking it: the slider and the sound glide there
@property(strong) NSTimer *glide;
@end

@implementation AFVolumeRow
- (instancetype)initWithApp:(NSString *)app name:(NSString *)name changed:(AFChanged)changed {
    self = [super initWithFrame:NSMakeRect(0, 0, ROW_WIDTH, ROW_HEIGHT)];
    if (!self) return nil;
    self.app = app;
    self.name = name;
    self.changed = changed;
    self.autoresizingMask = NSViewWidthSizable;

    NSImage *symbol = symbol_of(app);
    if (symbol) {
        NSImageView *icon = [NSImageView imageViewWithImage:symbol];
        icon.contentTintColor = NSColor.labelColor;
        icon.frame = [self rowRectAt:LEFT width:ICON height:ICON];
        [self addSubview:icon];
    }

    NSTextField *label = [NSTextField labelWithString:name];
    label.font = [NSFont menuFontOfSize:0];
    label.lineBreakMode = NSLineBreakByTruncatingTail;
    label.toolTip = name;
    label.frame = [self rowRectAt:LEFT + ICON + ICON_GAP width:NAME height:label.intrinsicContentSize.height];
    [self addSubview:label];

    self.percent = [NSTextField labelWithString:@"100%"];
    self.percent.font = [NSFont monospacedDigitSystemFontOfSize:NSFont.smallSystemFontSize weight:NSFontWeightRegular];
    self.percent.textColor = NSColor.secondaryLabelColor;
    self.percent.alignment = NSTextAlignmentRight;
    self.percent.frame = [self rowRectAt:ROW_WIDTH - RIGHT - PERCENT width:PERCENT height:self.percent.intrinsicContentSize.height];
    self.percent.autoresizingMask = NSViewMinXMargin;
    [self addSubview:self.percent];

    self.slider = [NSSlider sliderWithValue:1 minValue:0 maxValue:1 target:self action:@selector(moved:)];
    self.slider.controlSize = NSControlSizeSmall;
    self.slider.accessibilityLabel = name;
    CGFloat x = LEFT + ICON + ICON_GAP + NAME + GAP;
    self.slider.frame = [self rowRectAt:x width:ROW_WIDTH - RIGHT - PERCENT - GAP - x height:self.slider.intrinsicContentSize.height];
    self.slider.autoresizingMask = NSViewWidthSizable;
    [self addSubview:self.slider];
    return self;
}

- (NSRect)rowRectAt:(CGFloat)x width:(CGFloat)width height:(CGFloat)height {
    return NSMakeRect(x, round((ROW_HEIGHT - height) / 2), width, height);
}

- (void)setVolume:(float)volume {
    self.slider.floatValue = volume;
    self.percent.stringValue = [NSString stringWithFormat:@"%d%%", (int)lroundf(volume * 100)];
}

// While you drag, the sound changes at once; it is saved when you let go. A key or VoiceOver is one step.
- (void)moved:(NSSlider *)slider {
    [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(save) object:nil];
    [self stopGliding];
    float volume = slider.floatValue;
    [self setVolume:volume];
    NSEventType type = NSApp.currentEvent.type;
    BOOL dragging = type == NSEventTypeLeftMouseDown || type == NSEventTypeLeftMouseDragged;
    self.changed(self.app.UTF8String, self.name.UTF8String, volume, !dragging);
}

// The wheel or two fingers anywhere on the row: away from you or to the right is louder, whatever
// "natural scrolling" says.
- (void)scrollWheel:(NSEvent *)event {
    if (event.momentumPhase != NSEventPhaseNone) return; // a trackpad goes on by itself after you let go
    CGFloat x = event.scrollingDeltaX, y = event.scrollingDeltaY; // of the page, not of your fingers
    CGFloat up = event.isDirectionInvertedFromDevice ? (fabs(x) > fabs(y) ? x : -y) : (fabs(x) > fabs(y) ? -x : y);
    if (up == 0) return;
    // A trackpad sends many small steps, a wheel one for each click
    CGFloat step = event.hasPreciseScrollingDeltas ? up / 200 : (up > 0 ? 0.05 : -0.05);
    float from = self.glide ? self.target : self.slider.floatValue;
    self.target = fmax(0, fmin(1, from + step));
    if (self.target == from) return;
    if (!self.glide) {
        __weak AFVolumeRow *row = self;
        self.glide = [NSTimer timerWithTimeInterval:1.0 / 60 repeats:YES block:^(NSTimer *timer) {
            if (row) [row glideOn]; else [timer invalidate];
        }];
        [NSRunLoop.mainRunLoop addTimer:self.glide forMode:NSRunLoopCommonModes]; // also while the menu is open
    }
    [NSObject cancelPreviousPerformRequestsWithTarget:self selector:@selector(save) object:nil];
    [self performSelector:@selector(save) withObject:nil afterDelay:0.4 inModes:@[ NSRunLoopCommonModes ]];
}

- (void)glideOn {
    float left = self.target - self.slider.floatValue;
    BOOL there = fabsf(left) < 0.002;
    if (there) [self stopGliding];
    [self setVolume:there ? self.target : self.slider.floatValue + left * 0.25f];
    self.changed(self.app.UTF8String, self.name.UTF8String, self.slider.floatValue, 0);
}

- (void)stopGliding {
    [self.glide invalidate];
    self.glide = nil;
}

- (void)save {
    [self stopGliding];
    [self setVolume:self.target];
    self.changed(self.app.UTF8String, self.name.UTF8String, self.target, 1);
}
@end

static NSStatusItem *status_item;
static NSMenu *menu;                     // known from the first time you open it
static NSMutableArray<NSMenuItem *> *shown; // the items we added: the title, the rows, the line under them
static AFChanged on_changed;
static BOOL shown_blocked;

// Opens the list where macOS lets you allow it.
@interface AFAllow : NSObject
@end
@implementation AFAllow
- (void)open:(id)sender {
    [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:
        @"x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AudioCapture"]];
}
@end

void af_volume_menu_init(void *item, AFOpening opening, AFChanged changed, AFRightClicked right_clicked) {
    status_item = (__bridge NSStatusItem *)item;
    shown = [NSMutableArray new];
    on_changed = changed;
    [NSNotificationCenter.defaultCenter addObserverForName:NSMenuDidBeginTrackingNotification object:nil queue:nil
                                                usingBlock:^(NSNotification *note) {
        // tray-icon gives the menu to the status item only while it is open
        if (note.object != status_item.menu) return;
        menu = note.object;
        opening();
    }];
    // tray-icon can keep the menu closed on a right click, but it leaves the icon highlighted, and
    // Control+click is a left click for it. So these clicks stop here
    [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskRightMouseDown | NSEventMaskLeftMouseDown
                                          handler:^NSEvent *(NSEvent *event) {
        BOOL right = event.type == NSEventTypeRightMouseDown || (event.modifierFlags & NSEventModifierFlagControl);
        if (!right || event.window != status_item.button.window) return event;
        right_clicked();
        return nil;
    }];
}

static void show(NSArray<NSString *> *apps, NSArray<NSString *> *names, NSArray<NSNumber *> *volumes, BOOL blocked) {
    if (!menu) return;
    NSMutableArray<AFVolumeRow *> *rows = [NSMutableArray new];
    for (NSMenuItem *item in shown)
        if ([item.view isKindOfClass:AFVolumeRow.class]) [rows addObject:(AFVolumeRow *)item.view];
    if (![[rows valueForKey:@"app"] isEqualToArray:apps] || blocked != shown_blocked) {
        shown_blocked = blocked;
        for (NSMenuItem *item in shown) [menu removeItem:item];
        [shown removeAllObjects];
        [rows removeAllObjects];
        if (apps.count) {
            [shown addObject:[NSMenuItem sectionHeaderWithTitle:@"Volume"]];
            for (NSUInteger i = 0; i < apps.count; i++) {
                AFVolumeRow *row = [[AFVolumeRow alloc] initWithApp:apps[i] name:names[i] changed:on_changed];
                NSMenuItem *item = [NSMenuItem new];
                item.view = row;
                [rows addObject:row];
                [shown addObject:item];
            }
            if (blocked) {
                static AFAllow *allow; // a menu item doesn't keep its target alive
                if (!allow) allow = [AFAllow new];
                NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:@"Allow volume changes…" action:@selector(open:) keyEquivalent:@""];
                item.target = allow;
                [shown addObject:item];
            }
            [shown addObject:NSMenuItem.separatorItem];
        }
        NSInteger at = menu.numberOfItems - 2; // above "Settings…" and "Quit"
        for (NSMenuItem *item in shown) [menu insertItem:item atIndex:at++];
    }
    for (NSUInteger i = 0; i < rows.count; i++) [rows[i] setVolume:volumes[i].floatValue];
}

/// From any thread. The main queue runs also while a menu is open.
void af_volume_menu_show(const char *const *apps, const char *const *names, const float *volumes, int count, int blocked) {
    NSMutableArray *a = [NSMutableArray new], *n = [NSMutableArray new], *v = [NSMutableArray new];
    for (int i = 0; i < count; i++) {
        [a addObject:@(apps[i])];
        [n addObject:@(names[i])];
        [v addObject:@(volumes[i])];
    }
    dispatch_async(dispatch_get_main_queue(), ^{ show(a, n, v, blocked != 0); });
}
