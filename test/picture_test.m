// Pictures made ready to be sent: ten large ones go in one message to a chat at work. test/card.py.
#import "../desktop/native/picture.m"
NSDictionary *about_file(NSString *path) { return @{ @"name": path.lastPathComponent, @"size": @([NSFileManager.defaultManager attributesOfItemAtPath:path error:nil].fileSize) }; }
void say_bytes(uint32_t w, uint32_t op, NSString *key, const void *b, size_t n, const void *from) { (void)w; (void)op; (void)key; (void)b; (void)n; (void)from; }
static int bad;
static void is(bool ok, NSString *what) { printf("%s %s\n", ok ? "ok  " : "FAIL", what.UTF8String); bad += !ok; }
// (`rough`: how much of it is noise, as a drawn scene has)
static NSData *made(int w, int h, unsigned rough) {
    NSMutableData *px = [NSMutableData dataWithLength:(NSUInteger)w * h * 4];
    uint8_t *p = px.mutableBytes;
    srandom(7);
    for (int y = 0; y < h; y++) for (int x = 0; x < w; x++, p += 4) { p[0] = (uint8_t)(x * 200 / w); p[1] = (uint8_t)(y * 200 / h); p[2] = 90; p[3] = 255; if (rough) for (int k = 0; k < 3; k++) p[k] = (uint8_t)(p[k] + random() % rough); }
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef c = CGBitmapContextCreate(px.mutableBytes, w, h, 8, w * 4, rgb, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
    CGImageRef i = CGBitmapContextCreateImage(c);
    NSData *out = written(i, CFSTR("public.png"), 1);
    CGImageRelease(i); CGContextRelease(c); CGColorSpaceRelease(rgb);
    return out;
}
int main(void) { @autoreleasepool {
    NSData *scene = made(3024, 1964, 56), *part = made(1400, 900, 56), *plain = made(800, 500, 0);
    for (NSData *d in @[scene, part]) {
        NSDictionary *r = picture_ready(d);
        is([r[@"data"] length] && [r[@"data"] length] * 10 < 7900000, [NSString stringWithFormat:@"one of %lu bytes is sent as %lu characters: ten go together", d.length, [r[@"data"] length]]);
        is([r[@"media"] isEqual:@"image/jpeg"] && MAX([r[@"w"] intValue], [r[@"h"] intValue]) >= 1400, @"no fewer dots for it");
    }
    NSDictionary *r = picture_ready(plain);
    is([r[@"media"] isEqual:@"image/png"] && [r[@"data"] isEqual:base64(plain)], @"a small one goes as it is");
    return bad;
} }
