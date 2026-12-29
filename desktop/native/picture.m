// What's attached to a message, made ready as Baude's client-core/src/attach.rs does: a picture of a kind and size Claude takes, a PDF as it is.
#import "native.h"
#import <ImageIO/ImageIO.h>

#define EDGE 1568
#define MOST 3750000
// (ten of them go in a chat's queue, which hosts hold to 8,000,000 characters: larger, it's a JPEG)
#define EACH 560000
#define PDF_MOST (10 << 20)
#define READ_MOST (64ll << 20)
#define SMALL 144

static NSString *base64(NSData *d) { return [d base64EncodedStringWithOptions:0]; }

static CGImageRef sized(CGImageSourceRef from, int edge) {
    return CGImageSourceCreateThumbnailAtIndex(from, 0, (__bridge CFDictionaryRef) @{
        (id)kCGImageSourceCreateThumbnailFromImageAlways: @YES, (id)kCGImageSourceCreateThumbnailWithTransform: @YES, (id)kCGImageSourceThumbnailMaxPixelSize: @(edge)
    });
}

static NSData *written(CGImageRef i, CFStringRef kind, double quality) {
    NSMutableData *out = [NSMutableData data];
    CGImageDestinationRef to = CGImageDestinationCreateWithData((__bridge CFMutableDataRef)out, kind, 1, NULL);
    if (!to) return nil;
    CGImageDestinationAddImage(to, i, (__bridge CFDictionaryRef) @{ (id)kCGImageDestinationLossyCompressionQuality: @(quality) });
    bool ok = CGImageDestinationFinalize(to);
    CFRelease(to);
    return ok ? out : nil;
}

// (a JPEG has nothing clear in it: laid on white)
static CGImageRef on_white(CGImageRef i) CF_RETURNS_RETAINED;
static CGImageRef on_white(CGImageRef i) {
    size_t w = CGImageGetWidth(i), h = CGImageGetHeight(i);
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(NULL, w, h, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGColorSpaceRelease(rgb);
    if (!c) return NULL;
    CGContextSetRGBFillColor(c, 1, 1, 1, 1);
    CGContextFillRect(c, CGRectMake(0, 0, w, h));
    CGContextDrawImage(c, CGRectMake(0, 0, w, h), i);
    CGImageRef out = CGBitmapContextCreateImage(c);
    CGContextRelease(c);
    return out;
}

// {media, data, small, w, h} of a picture; nil if it isn't one, or can't be made small enough.
static NSDictionary *preview(CGImageSourceRef from, NSData *any) {
    if (!from) return nil;
    NSString *kind = (__bridge NSString *)CGImageSourceGetType(from);
    NSDictionary *about = kind && CGImageSourceGetCount(from) ? CFBridgingRelease(CGImageSourceCopyPropertiesAtIndex(from, 0, NULL)) : nil;
    int w = [about[(id)kCGImagePropertyPixelWidth] intValue], h = [about[(id)kCGImagePropertyPixelHeight] intValue];
    NSString *media = @{ @"public.png": @"image/png", @"public.jpeg": @"image/jpeg", @"com.compuserve.gif": @"image/gif", @"org.webmproject.webp": @"image/webp" }[kind ?: @""];
    CGImageRef little = w > 0 && h > 0 ? sized(from, MIN(SMALL, MAX(w, h))) : NULL;
    NSData *data = nil, *small = little ? written(little, CFSTR("public.png"), 1) : nil;
    if (little) CGImageRelease(little);
    if (small && media && MAX(w, h) <= EDGE && any.length && any.length <= ([media isEqual:@"image/gif"] ? MOST : EACH)) {
        data = any;
        // (its size as it's seen: one turned on its side says so beside its pixels)
        if ([about[(id)kCGImagePropertyOrientation] intValue] >= 5) { int x = w; w = h; h = x; }
    } else if (small) {
        CGImageRef i = sized(from, MIN(EDGE, MAX(w, h)));
        if (i) {
            w = (int)CGImageGetWidth(i);
            h = (int)CGImageGetHeight(i);
            media = @"image/png";
            data = written(i, CFSTR("public.png"), 1);
            if (data.length > EACH) {
                media = @"image/jpeg";
                CGImageRef flat = on_white(i);
                for (NSNumber *q in @[@0.9, @0.8, @0.7, @0.55, @0.4]) if (flat && data.length > EACH) data = written(flat, CFSTR("public.jpeg"), q.doubleValue);
                if (flat) CGImageRelease(flat);
            }
            CGImageRelease(i);
        }
    }
    CFRelease(from);
    if (!data.length || data.length > MOST) return nil;
    return @{ @"media": media, @"data": base64(data), @"small": base64(small), @"w": @(w), @"h": @(h) };
}

NSDictionary *picture_ready(NSData *any) {
    return preview(any.length ? CGImageSourceCreateWithData((__bridge CFDataRef)any, (__bridge CFDictionaryRef) @{ (id)kCGImageSourceShouldCache: @NO }) : NULL, any);
}

// What a file is as it's attached: `media` is "" for one whose path goes in the message instead.
NSDictionary *file_ready(NSString *path) {
    NSDictionary *about = about_file(path);
    NSMutableDictionary *out = [@{ @"name": about[@"name"], @"size": about[@"size"], @"folder": about[@"folder"] ?: @NO, @"media": @"" } mutableCopy];
    long long size = [about[@"size"] longLongValue];
    if ([about[@"folder"] boolValue] || size <= 0 || size > READ_MOST) return out;
    NSFileHandle *f = [NSFileHandle fileHandleForReadingAtPath:path];
    NSData *head = [f readDataUpToLength:4 error:nil];
    [f closeAndReturnError:nil];
    if (head.length == 4 && !memcmp(head.bytes, "%PDF", 4)) {
        NSData *pdf = size <= PDF_MOST ? [NSData dataWithContentsOfFile:path] : nil;
        if (pdf) { out[@"media"] = @"application/pdf"; out[@"data"] = base64(pdf); }
        return out;
    }
    // (only the start of it is read to tell what it is)
    CGImageSourceRef from = CGImageSourceCreateWithURL((__bridge CFURLRef)[NSURL fileURLWithPath:path], NULL);
    NSDictionary *ready = preview(from, size <= MOST ? [NSData dataWithContentsOfFile:path] : nil);
    if (ready) [out addEntriesFromDictionary:ready];
    return out;
}

// The middle of a picture as a circle, a PNG: who a notification's from.
NSData *picture_round(NSData *any) {
    CGImageSourceRef from = any.length ? CGImageSourceCreateWithData((__bridge CFDataRef)any, NULL) : NULL;
    CGImageRef i = from ? sized(from, 512) : NULL;
    if (from) CFRelease(from);
    if (!i) return nil;
    const int side = 192;
    CGFloat w = CGImageGetWidth(i), h = CGImageGetHeight(i), k = side / MIN(w, h);
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(NULL, side, side, 8, 0, rgb, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(rgb);
    CGImageRef round = NULL;
    if (c) {
        CGContextSetInterpolationQuality(c, kCGInterpolationHigh);
        CGContextAddEllipseInRect(c, CGRectMake(0, 0, side, side));
        CGContextClip(c);
        CGContextDrawImage(c, CGRectMake((side - w * k) / 2, (side - h * k) / 2, w * k, h * k), i);
        round = CGBitmapContextCreateImage(c);
        CGContextRelease(c);
    }
    CGImageRelease(i);
    NSData *out = round ? written(round, CFSTR("public.png"), 1) : nil;
    if (round) CGImageRelease(round);
    return out;
}

// Same little-endian request as the Android still-image worker. Only one
// portrait at a time is in flight, owned by Pictures until SAY_PORTRAIT.
void portrait(uint32_t window, NSData *job) {
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool {
            const uint8_t *p = job.bytes;
            uint32_t w = 0, h = 0;
            if (job.length > 14) {
                memcpy(&w, p + 5, 4);
                memcpy(&h, p + 9, 4);
            }
            NSMutableData *out = nil;
            if (w && h && (uint64_t)w * h <= 2000000) {
                NSData *data = [job subdataWithRange:NSMakeRange(14, job.length - 14)];
                CGImageSourceRef src = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
                CGImageRef image = src ? sized(src, 2 * MAX(w, h)) : NULL;
                if (src) CFRelease(src);
                if (image) {
                    out = [NSMutableData dataWithLength:w * h * 4];
                    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
                    CGContextRef c = CGBitmapContextCreate(out.mutableBytes, w, h, 8, w * 4, rgb, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
                    CGColorSpaceRelease(rgb);
                    if (c) {
                        double iw = CGImageGetWidth(image), ih = CGImageGetHeight(image);
                        double k = MAX(w / iw, h / ih);
                        CGRect rect = p[13] ? CGRectMake((w-iw*k)/2, (h-ih*k)/2, iw*k, ih*k) : CGRectMake(0, 0, w, h);
                        CGContextDrawImage(c, rect, image);
                        CGContextRelease(c);
                        // The kit takes straight RGBA.
                        uint8_t *rgba = out.mutableBytes;
                        for (size_t i = 0; i < out.length; i += 4) {
                            unsigned alpha = rgba[i+3];
                            if (alpha && alpha < 255)
                                for (int j = 0; j < 3; j++) rgba[i+j] = MIN(255u, rgba[i+j]*255u/alpha);
                        }
                    } else out = nil;
                    CGImageRelease(image);
                }
            }
            say_bytes(window, SAY_PORTRAIT, @"", out.bytes, out.length, NULL);
        }
    });
}
