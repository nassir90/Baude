// The app's logo with its tile in the picked accent (rust/client-core/src/app_list.rs, dock.rs): on the Dock, and on the small apps Settings' Show in Applications
// put there. With none picked, the colours it was drawn in.
#import "native.h"

// The largest a Dock tile gets, in points: AppKit keeps a bitmap of it for as long as the app runs.
static const CGFloat TILE = 128;
static NSString *g_colour = @"";

static dispatch_queue_t drawing(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("logos", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_UTILITY, 0)); });
    return q;
}

// "baude" or "record", as an image a Mac's icon is: its tile 824 of 1024.
static NSImage *logo(NSString *name, NSString *colour) {
    NSString *svg = [NSString stringWithContentsOfFile:came_with([NSString stringWithFormat:@"logos/%@.svg", name]) encoding:NSUTF8StringEncoding error:nil];
    if (!svg) return nil;
    NSRange r = [svg rangeOfString:@"<rect[^>]*fill=\"#[0-9a-fA-F]{6}\"" options:NSRegularExpressionSearch];
    if (colour.length && r.length) svg = [svg stringByReplacingOccurrencesOfString:[svg substringWithRange:NSMakeRange(NSMaxRange(r) - 8, 7)] withString:colour];
    double k = 112.0 * 1024.0 / 824.0, o = 64 - k / 2;
    svg = [svg stringByReplacingOccurrencesOfString:@"viewBox=\"0 0 128 128\"" withString:[NSString stringWithFormat:@"width=\"128\" height=\"128\" viewBox=\"%f %f %f %f\"", o, o, k, k]];
    return [[NSImage alloc] initWithData:[svg dataUsingEncoding:NSUTF8StringEncoding]];
}

static NSBitmapImageRep *drawn(NSImage *image, NSInteger side) {
    NSBitmapImageRep *rep = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:side pixelsHigh:side bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
    rep = [rep bitmapImageRepByRetaggingWithColorSpace:NSColorSpace.sRGBColorSpace] ?: rep;
    [NSGraphicsContext saveGraphicsState];
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
    [image drawInRect:NSMakeRect(0, 0, side, side)];
    [NSGraphicsContext restoreGraphicsState];
    return rep;
}

static NSData *icns(NSImage *image) {
    static const struct { char kind[5]; int side; } SIZES[] = { { "ic07", 128 }, { "ic08", 256 }, { "ic09", 512 }, { "ic10", 1024 } };
    NSMutableData *all = [NSMutableData dataWithBytes:"icns\0\0\0\0" length:8];
    for (int i = 0; i < 4; i++) {
        NSData *png = [drawn(image, SIZES[i].side) representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        if (!png) return nil;
        uint32_t n = htonl((uint32_t)png.length + 8);
        [all appendBytes:SIZES[i].kind length:4];
        [all appendBytes:&n length:4];
        [all appendData:png];
    }
    uint32_t n = htonl((uint32_t)all.length);
    [all replaceBytesInRange:NSMakeRange(4, 4) withBytes:&n];
    return all;
}

static NSString *which(NSString *id) { return [id isEqualToString:@"record"] || [id hasPrefix:@"dev.baude.Record"] ? @"record" : @"baude"; }

// The launchers there are of the two that take the accent, drawn again. (`at`: each small app, and the app it opens.)
void logos_redrawn(NSDictionary<NSString *, NSString *> *at) {
    NSString *colour = g_colour;
    dispatch_async(drawing(), ^{ @autoreleasepool {
        for (NSString *to in at) {
            NSString *app = at[to], *id = [NSDictionary dictionaryWithContentsOfFile:[app stringByAppendingPathComponent:@"Contents/Info.plist"]][@"CFBundleIdentifier"] ?: @"";
            if ([id containsString:@"Emission"] || [id containsString:@"Multiplex"]) continue;
            NSImage *image = colour.length ? logo(which(id), colour) : nil;
            NSData *now = image ? icns(image) : [NSData dataWithContentsOfFile:[app stringByAppendingPathComponent:@"Contents/Resources/icon.icns"]];
            NSString *file = [to stringByAppendingPathComponent:@"Contents/Resources/icon.icns"];
            if (!now || [now isEqualToData:[NSData dataWithContentsOfFile:file]] || ![now writeToFile:file atomically:YES]) continue;
            // (what shows it looks again once the app itself has changed)
            [NSFileManager.defaultManager setAttributes:@{ NSFileModificationDate: NSDate.date } ofItemAtPath:to error:nil];
            note([NSString stringWithFormat:@"! logo %@ %@", colour.length ? colour : @"its own", to.lastPathComponent]);
        }
    } });
}

// `colour`: "#rrggbb", "" for its own.
void native_logo(const uint8_t *p, size_t n) {
    @autoreleasepool {
        g_colour = [[NSString alloc] initWithBytes:p length:n encoding:NSUTF8StringEncoding] ?: @"";
        logos_redrawn(launchers_there());
        if (g_headless) return;
        if (!g_colour.length) { NSApp.applicationIconImage = nil; return; }
        NSImage *image = logo(native_is_record() ? @"record" : @"baude", g_colour);
        if (!image) return;
        NSImage *tile = [[NSImage alloc] initWithSize:NSMakeSize(TILE, TILE)];
        [tile addRepresentation:drawn(image, (NSInteger)TILE * 2)];
        NSApp.applicationIconImage = tile;
    }
}
