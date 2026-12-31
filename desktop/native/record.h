// What of record.m its test (test/record_test.m) has too.
#import <AVFoundation/AVFoundation.h>

/// Frames as they come, to an MP4.
@interface FilmFile : NSObject
/// When its first frame was, on the host's clock, in seconds: 0 till then.
@property(atomic) double firstAt;
- (instancetype)initAt:(NSString *)path wide:(size_t)w tall:(size_t)h;
- (void)frame:(CVPixelBufferRef)f at:(CMTime)t;
- (void)endAt:(CMTime)t then:(void (^)(bool ok))then;
@end
NSRect film_part(NSRect r, NSSize room, double scale, size_t *w, size_t *h);
NSRect stop_place(NSRect part, NSRect screen);
NSString *film_path(void);
NSString *film_size(unsigned long long n);
NSString *film_so_far(double t);
unsigned long long film_bytes(NSString *path);
