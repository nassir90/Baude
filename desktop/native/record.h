// What of record.m its test (test/record_test.m) has too.
#import <AVFoundation/AVFoundation.h>

/// Frames as they come, to an MP4.
@interface FilmFile : NSObject
- (instancetype)initAt:(NSString *)path wide:(size_t)w tall:(size_t)h;
- (void)frame:(CVPixelBufferRef)f at:(CMTime)t;
- (void)endAt:(CMTime)t then:(void (^)(bool ok))then;
@end
NSRect film_part(NSRect r, NSSize room, double scale, size_t *w, size_t *h);
NSRect stop_place(NSRect part, NSRect screen);
NSString *film_path(void);
