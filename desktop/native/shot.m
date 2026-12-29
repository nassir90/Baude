// What's on the screen the voice card is on, as the person cuts and marks it (mark.m), in a file of its own: the card's button, and nothing else,
// asks for it. Left, it's answered with no file.
#import "native.h"
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import <ImageIO/ImageIO.h>

#define HOST_TAKES (10 << 20)

static bool kept(CGImageRef i, NSString *path, CFStringRef kind) {
    CGImageDestinationRef to = CGImageDestinationCreateWithURL((__bridge CFURLRef)[NSURL fileURLWithPath:path], kind, 1, NULL);
    if (!to) return false;
    CGImageDestinationAddImage(to, i, (__bridge CFDictionaryRef) @{ (id)kCGImageDestinationLossyCompressionQuality: @0.9 });
    bool ok = CGImageDestinationFinalize(to);
    CFRelease(to);
    return ok;
}

static void given(uint32_t window, NSString *key, CGImageRef i) {
    NSString *dir = [NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString];
    NSDateFormatter *f = [NSDateFormatter new];
    f.locale = [NSLocale localeWithLocaleIdentifier:@"en_US_POSIX"];
    f.dateFormat = @"yyyy-MM-dd 'at' HH.mm.ss";
    NSString *path = [dir stringByAppendingPathComponent:[NSString stringWithFormat:@"Screenshot %@.png", [f stringFromDate:NSDate.date]]];
    NSFileManager *m = NSFileManager.defaultManager;
    if (![m createDirectoryAtPath:dir withIntermediateDirectories:NO attributes:@{ NSFilePosixPermissions: @0700 } error:nil] || !kept(i, path, CFSTR("public.png"))) return refuse(window, key, @"The screenshot couldn't be kept");
    if ([m attributesOfItemAtPath:path error:nil].fileSize > HOST_TAKES) {
        NSString *less = [path.stringByDeletingPathExtension stringByAppendingPathExtension:@"jpg"];
        if (kept(i, less, CFSTR("public.jpeg"))) { [m removeItemAtPath:path error:nil]; path = less; }
    }
    answer(window, key, @{ @"path": path });
}

// A test's: a picture of ours, never the person's screen.
static void pretended(uint32_t window, NSString *key) {
    if (getenv("BAUDE_SHOT_LEFT")) return answer(window, key, @{});
    if (getenv("BAUDE_NO_SCREEN")) return refuse(window, key, @"Allow Baude to record the screen in System Settings, then open it again");
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(NULL, 640, 400, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGColorSpaceRelease(rgb);
    CGContextSetRGBFillColor(c, 0.1, 0.5, 0.45, 1);
    CGContextFillRect(c, CGRectMake(0, 0, 640, 400));
    CGContextSetRGBFillColor(c, 0.95, 0.9, 0.8, 1);
    CGContextFillRect(c, CGRectMake(120, 80, 400, 240));
    CGImageRef i = CGBitmapContextCreateImage(c);
    CGContextRelease(c);
    given(window, key, i);
    CGImageRelease(i);
}

// `on`: the screen it's of. macOS asks the person the first time; after a no only its settings can allow it.
void screen_shot(uint32_t window, NSString *key, uint32_t on) {
    if (g_headless || g_quiet) return pretended(window, key);
    if (marking()) return answer(window, key, @{});
    if (!CGPreflightScreenCaptureAccess()) {
        NSUserDefaults *d = NSUserDefaults.standardUserDefaults;
        if ([d boolForKey:@"asked-screen"]) on_main(^{ [NSWorkspace.sharedWorkspace openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"]]; });
        else { [d setBool:YES forKey:@"asked-screen"]; CGRequestScreenCaptureAccess(); }
        return refuse(window, key, @"Allow Baude to record the screen in System Settings, then open it again");
    }
    [SCShareableContent getShareableContentExcludingDesktopWindows:NO onScreenWindowsOnly:YES completionHandler:^(SCShareableContent *all, NSError *no) {
        SCDisplay *at = nil;
        for (SCDisplay *x in all.displays) if (!at || x.displayID == on) at = x;
        if (!at) return refuse(window, key, no.localizedDescription ?: @"No screen to take a picture of");
        // (our own card, and its tip, aren't what's being looked at)
        NSMutableArray *less = [NSMutableArray array];
        for (SCWindow *w in all.windows) if (w.owningApplication.processID == getpid() && w.windowLayer > 0) [less addObject:w];
        SCContentFilter *f = [[SCContentFilter alloc] initWithDisplay:at excludingWindows:less];
        SCStreamConfiguration *how = [SCStreamConfiguration new];
        how.width = (size_t)(f.contentRect.size.width * f.pointPixelScale);
        how.height = (size_t)(f.contentRect.size.height * f.pointPixelScale);
        how.showsCursor = YES;
        [SCScreenshotManager captureImageWithFilter:f configuration:how completionHandler:^(CGImageRef i, NSError *why) {
            if (!i) return refuse(window, key, why.localizedDescription ?: @"The screenshot couldn't be taken");
            CGImageRetain(i);
            on_main(^{
                NSScreen *there = NSScreen.mainScreen;
                for (NSScreen *x in NSScreen.screens) if ([x.deviceDescription[@"NSScreenNumber"] unsignedIntValue] == at.displayID) there = x;
                mark_up(i, there, ^(CGImageRef made) {
                    card_level();
                    if (!made) return answer(window, key, @{});
                    // (written away from the drawing: a large one takes a while)
                    CGImageRetain(made);
                    AWAY({ given(window, key, made); CGImageRelease(made); });
                });
                card_level();
                CGImageRelease(i);
            });
        }];
    }];
}
