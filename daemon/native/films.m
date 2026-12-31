/* A video's frames by the Mac's own AVFoundation, for a host with no ffmpeg (chats/films.blood): how long and large it is,
 * where its scenes change, and a frame of it as a JPEG, the right way up. Nothing is shown, played or heard. */
#import <AVFoundation/AVFoundation.h>
#import <CoreMedia/CoreMedia.h>
#import <ImageIO/ImageIO.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

/* (the synchronous calls are the ones wanted: this runs on one of the host's work threads, never its loop) */
#pragma clang diagnostic ignored "-Wdeprecated-declarations"

static NSString *text_of(const uint8_t *b, uint64_t n) { return [[[NSString alloc] initWithBytes:b length:(NSUInteger)n encoding:NSUTF8StringEncoding] autorelease]; }

static AVAssetImageGenerator *generator(AVAsset *asset, double side) {
    AVAssetImageGenerator *g = [AVAssetImageGenerator assetImageGeneratorWithAsset:asset];
    g.appliesPreferredTrackTransform = YES;
    g.maximumSize = CGSizeMake(side, side);
    return g;
}

/* Its frame at `t` drawn into a w×h grey picture. */
static bool grey(AVAssetImageGenerator *g, double t, uint8_t *px, int w, int h) {
    CGImageRef im = [g copyCGImageAtTime:CMTimeMakeWithSeconds(t, 600) actualTime:NULL error:NULL];
    if (!im) return false;
    CGColorSpaceRef space = CGColorSpaceCreateDeviceGray();
    CGContextRef c = CGBitmapContextCreate(px, (size_t)w, (size_t)h, 8, (size_t)w, space, (CGBitmapInfo)kCGImageAlphaNone);
    if (c) { CGContextDrawImage(c, CGRectMake(0, 0, w, h), im); CGContextRelease(c); }
    CGColorSpaceRelease(space);
    CGImageRelease(im);
    return c != NULL;
}

/* {"length":s,"w":n,"h":n,"sound":b,"scenes":[s…]} into `into`: its length, -1 where it's no video AVFoundation reads.
 * Scenes are looked for in one up to `scenes_ms` long: where the mean change between small frames half a second apart (at
 * most 240 of them) is over `cut` thousandths. */
int32_t host_film_probe(const uint8_t *path, uint64_t path_len, int64_t scenes_ms, int64_t cut, uint8_t *into, uint64_t room) {
    @autoreleasepool {
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:text_of(path, path_len)] options:nil];
        NSArray<AVAssetTrack *> *videos = [asset tracksWithMediaType:AVMediaTypeVideo];
        double length = CMTimeGetSeconds(asset.duration);
        if (!videos.count || !(length > 0)) return -1;
        AVAssetTrack *v = videos[0];
        CGSize size = CGSizeApplyAffineTransform(v.naturalSize, v.preferredTransform);
        long w = labs(lround(size.width)), h = labs(lround(size.height));
        bool sound = [asset tracksWithMediaType:AVMediaTypeAudio].count > 0;
        NSMutableString *scenes = [NSMutableString string];
        if (length * 1000 <= scenes_ms) {
            enum { S = 16 };
            AVAssetImageGenerator *g = generator(asset, 64);
            g.requestedTimeToleranceBefore = CMTimeMakeWithSeconds(0.1, 600);
            g.requestedTimeToleranceAfter = CMTimeMakeWithSeconds(0.1, 600);
            int n = (int)fmin(240, fmax(2, ceil(length * 2)));
            uint8_t was[S * S], now[S * S];
            bool had = false;
            for (int i = 0; i < n; i++) {
                double t = length * i / n;
                if (!grey(g, t, now, S, S)) continue;
                if (had) {
                    long d = 0;
                    for (int k = 0; k < S * S; k++) d += labs((long)now[k] - (long)was[k]);
                    if (d * 1000 / (S * S * 255) > cut) [scenes appendFormat:@"%s%.3f", scenes.length ? "," : "", t];
                }
                memcpy(was, now, sizeof was);
                had = true;
            }
        }
        // (only what a Mac of ours wrote there: nothing in it to be escaped)
        NSString *comment = @"";
        for (AVMetadataItem *m in asset.metadata) if ([m.identifier isEqual:AVMetadataIdentifieriTunesMetadataUserComment] && [m.stringValue hasPrefix:@"baude-marks "] && ![m.stringValue rangeOfCharacterFromSet:[[NSCharacterSet characterSetWithCharactersInString:@"baude-mrks 0123456789."] invertedSet]].length) comment = m.stringValue;
        int n = snprintf((char *)into, (size_t)room, "{\"length\":%.3f,\"w\":%ld,\"h\":%ld,\"sound\":%s,\"scenes\":[%s],\"comment\":\"%s\"}", length, w, h, sound ? "true" : "false", scenes.UTF8String, comment.UTF8String);
        return n < 0 || (uint64_t)n >= room ? -1 : n;
    }
}

/* Its frame at `ms` as a JPEG at `to`, no larger than `side` along its longer side: 1, or 0 where it couldn't be. */
int32_t host_film_frame(const uint8_t *path, uint64_t path_len, int64_t ms, int64_t side, const uint8_t *to, uint64_t to_len) {
    @autoreleasepool {
        AVURLAsset *asset = [AVURLAsset URLAssetWithURL:[NSURL fileURLWithPath:text_of(path, path_len)] options:nil];
        AVAssetImageGenerator *g = generator(asset, (double)side);
        g.requestedTimeToleranceBefore = CMTimeMakeWithSeconds(0.05, 600);
        g.requestedTimeToleranceAfter = CMTimeMakeWithSeconds(0.05, 600);
        CGImageRef im = [g copyCGImageAtTime:CMTimeMakeWithSeconds(ms / 1000.0, 600) actualTime:NULL error:NULL];
        if (!im) return 0;
        NSURL *out = [NSURL fileURLWithPath:text_of(to, to_len)];
        CGImageDestinationRef d = CGImageDestinationCreateWithURL((CFURLRef)out, CFSTR("public.jpeg"), 1, NULL);
        bool done = false;
        if (d) {
            CGImageDestinationAddImage(d, im, (CFDictionaryRef)@{ (NSString *)kCGImageDestinationLossyCompressionQuality: @0.6 });
            done = CGImageDestinationFinalize(d);
            CFRelease(d);
        }
        CGImageRelease(im);
        return done ? 1 : 0;
    }
}
