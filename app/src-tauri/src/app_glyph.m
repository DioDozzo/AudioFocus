// The symbol of an app in one colour, made from its own icon: what stands out from the icon's background
// is opaque, the rest is clear. It works the same for every app.
#import <AppKit/AppKit.h>

enum { SIDE = 256, OUT = 64, FARTHEST = 442 }; // FARTHEST: the distance from black to white

static NSBitmapImageRep *canvas(int side) {
    return [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:side pixelsHigh:side bitsPerSample:8
                                              samplesPerPixel:4 hasAlpha:YES isPlanar:NO
                                               colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:side * 4 bitsPerPixel:32];
}

static void draw(NSBitmapImageRep *on, void (^what)(void)) {
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:on];
    NSGraphicsContext.currentContext.imageInterpolation = NSImageInterpolationHigh;
    what();
    [NSGraphicsContext restoreGraphicsState];
}

static void set_alpha(unsigned char *pixel, double alpha) {
    memset(pixel, (int)lround(255 * fmax(0, fmin(1, alpha))), 4); // white, already multiplied by its alpha
}

/// The first and last opaque pixel of a row: the sides of the icon's shape. False if it has none.
static bool sides(const unsigned char *row, int *left, int *right) {
    for (*left = 0; *left < SIDE && row[*left * 4 + 3] < 250; (*left)++) {}
    for (*right = SIDE - 1; *right > *left && row[*right * 4 + 3] < 250; (*right)--) {}
    return *right - *left > SIDE / 4;
}

/// A square PNG, or nil if the app can't be read.
static NSData *glyph(NSString *path) {
    NSImage *icon = [NSWorkspace.sharedWorkspace iconForFile:path];
    if (!icon) return nil;
    NSBitmapImageRep *from = canvas(SIDE), *symbol = canvas(SIDE);
    draw(from, ^{ [icon drawInRect:NSMakeRect(0, 0, SIDE, SIDE)]; });
    const unsigned char *in = from.bitmapData;
    unsigned char *out = symbol.bitmapData;

    // How far each pixel is from the background: the colour near both sides of its row, because many
    // backgrounds fade from top to bottom. Not the very edge: icons have a thin light line there.
    const int EDGE = SIDE / 24, SAMPLE = SIDE / 12;
    double *distance = calloc(SIDE * SIDE, sizeof *distance);
    int count[FARTHEST + 1], total = 0;
    memset(count, 0, sizeof count);
    int top = SIDE, bottom = -1, left, right;
    for (int y = 0; y < SIDE; y++)
        if (sides(in + y * SIDE * 4, &left, &right)) {
            if (y < top) top = y;
            bottom = y;
        }
    for (int y = top + EDGE; y <= bottom - EDGE; y++) {
        const unsigned char *row = in + y * SIDE * 4;
        if (!sides(row, &left, &right)) continue;
        double background[3] = {0};
        for (int d = EDGE; d < SAMPLE; d++)
            for (int c = 0; c < 3; c++)
                background[c] += (row[(left + d) * 4 + c] + row[(right - d) * 4 + c]) / (2.0 * (SAMPLE - EDGE));
        for (int x = left + EDGE; x <= right - EDGE; x++) {
            double sum = 0;
            for (int c = 0; c < 3; c++) sum += pow(row[x * 4 + c] - background[c], 2);
            distance[y * SIDE + x] = sqrt(sum);
            count[(int)sqrt(sum)]++;
            total++;
        }
    }
    // Opaque from the distance that only the most different 4% reach: the symbol, whatever its colour
    int strong = FARTHEST;
    for (int seen = 0; strong > 40 && (seen += count[strong]) <= total * 0.04;) strong--;
    double covered = 0;
    for (int i = 0; i < SIDE * SIDE; i++) {
        double alpha = fmax(0, fmin(1, (distance[i] / strong - 0.3) / 0.5));
        covered += alpha;
        set_alpha(out + i * 4, alpha);
    }
    free(distance);

    // No symbol on a plain background (a photo, an odd shape): the whole icon in shades of one colour
    double part = total ? covered / total : 0;
    if (part < 0.03 || part > 0.6)
        for (int i = 0; i < SIDE * SIDE; i++)
            set_alpha(out + i * 4, (0.3 * in[i * 4] + 0.59 * in[i * 4 + 1] + 0.11 * in[i * 4 + 2]) / 255);

    // Every symbol as large as the others
    int x0 = SIDE, x1 = -1, y0 = SIDE, y1 = -1;
    for (int y = 0; y < SIDE; y++)
        for (int x = 0; x < SIDE; x++)
            if (out[(y * SIDE + x) * 4 + 3] > 60) {
                x0 = MIN(x0, x); x1 = MAX(x1, x); y0 = MIN(y0, y); y1 = MAX(y1, y);
            }
    if (x1 < 0) return nil;
    double w = x1 - x0 + 1, h = y1 - y0 + 1, scale = OUT / fmax(w, h);
    NSBitmapImageRep *small = canvas(OUT);
    draw(small, ^{
        [symbol drawInRect:NSMakeRect((OUT - w * scale) / 2, (OUT - h * scale) / 2, w * scale, h * scale)
                  fromRect:NSMakeRect(x0, SIDE - 1 - y1, w, h)
                 operation:NSCompositingOperationSourceOver fraction:1 respectFlipped:NO hints:nil];
    });
    return [small representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
}

/// A symbol of the system ("gearshape.fill") in the same white on clear. NULL if it has no such name.
char *af_system_symbol(const char *name) {
    @autoreleasepool {
        NSImage *image = [NSImage imageWithSystemSymbolName:@(name) accessibilityDescription:nil];
        image = [image imageWithSymbolConfiguration:[NSImageSymbolConfiguration configurationWithPointSize:OUT weight:NSFontWeightMedium]];
        if (!image) return NULL;
        double scale = OUT / fmax(image.size.width, image.size.height), w = image.size.width * scale, h = image.size.height * scale;
        NSBitmapImageRep *out = canvas(OUT);
        draw(out, ^{
            [image drawInRect:NSMakeRect((OUT - w) / 2, (OUT - h) / 2, w, h)];
            [NSColor.whiteColor set];
            NSRectFillUsingOperation(NSMakeRect(0, 0, OUT, OUT), NSCompositingOperationSourceIn);
        });
        return strdup([[out representationUsingType:NSBitmapImageFileTypePNG properties:@{}] base64EncodedStringWithOptions:0].UTF8String);
    }
}

/// The PNG of an installed app in base64, to free with free(). NULL if there is no such app.
char *af_app_glyph(const char *bundle_id) {
    @autoreleasepool {
        NSURL *app = [NSWorkspace.sharedWorkspace URLForApplicationWithBundleIdentifier:@(bundle_id)];
        NSData *png = app ? glyph(app.path) : nil;
        return png ? strdup([png base64EncodedStringWithOptions:0].UTF8String) : NULL;
    }
}
