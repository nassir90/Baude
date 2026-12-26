// A PDF's pages, for the large view: how large each is, and one drawn at a width, handed over as a web page's frame is.
#import <CoreGraphics/CoreGraphics.h>
#import "native.h"

static dispatch_queue_t reader(void) {
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.pages", dispatch_queue_attr_make_with_qos_class(NULL, QOS_CLASS_USER_INITIATED, 0)); });
    return q;
}

// The last one read stays open: its pages are asked for one after another. (On `reader`.)
static CGPDFDocumentRef opened(NSString *path, bool anew) {
    static NSString *g_path;
    static CGPDFDocumentRef g_open;
    if (g_open && !anew && [g_path isEqual:path]) return g_open;
    if (g_open) CGPDFDocumentRelease(g_open);
    g_open = CGPDFDocumentCreateWithURL((__bridge CFURLRef)[NSURL fileURLWithPath:path]);
    if (g_open && (!CGPDFDocumentIsUnlocked(g_open) || !CGPDFDocumentGetNumberOfPages(g_open))) { CGPDFDocumentRelease(g_open); g_open = NULL; }
    g_path = path;
    return g_open;
}

// As it's shown: turned, where the page says so.
static CGSize size_of(CGPDFPageRef page) {
    CGSize s = CGPDFPageGetBoxRect(page, kCGPDFCropBox).size;
    return CGPDFPageGetRotationAngle(page) % 180 ? CGSizeMake(s.height, s.width) : s;
}

void pdf_page(uint32_t window, NSString *key, NSDictionary *d) {
    dispatch_async(reader(), ^{ @autoreleasepool {
        size_t n = [d[@"page"] unsignedLongValue];
        CGPDFDocumentRef pdf = opened([d[@"path"] stringByExpandingTildeInPath] ?: @"", !n);
        if (!pdf) return refuse(window, key, @"it can't be read");
        if (!n) {
            NSMutableArray *all = [NSMutableArray array];
            for (size_t i = 1; i <= CGPDFDocumentGetNumberOfPages(pdf); i++) {
                CGPDFPageRef page = CGPDFDocumentGetPage(pdf, i);
                CGSize s = page ? size_of(page) : CGSizeZero;
                [all addObject:s.width >= 1 && s.height >= 1 ? [NSString stringWithFormat:@"%.2f %.2f", s.width, s.height] : @"612 792"];
            }
            return answer(window, key, @{ @"pages": [all componentsJoinedByString:@","] });
        }
        CGPDFPageRef page = CGPDFDocumentGetPage(pdf, n);
        CGSize s = page ? size_of(page) : CGSizeZero;
        if (s.width < 1 || s.height < 1) return refuse(window, key, @"no such page");
        // (no taller than a picture can be: one page as long as a roll)
        double k = MIN(MIN([d[@"wide"] doubleValue], 4096) / s.width, 8192 / s.height);
        size_t w = MAX(1, (size_t)lround(s.width * k)), h = MAX(1, (size_t)lround(s.height * k));
        NSMutableData *out = [NSMutableData dataWithLength:12 + w * h * 4];
        uint32_t *head = out.mutableBytes;
        head[0] = [d[@"slot"] unsignedIntValue]; head[1] = (uint32_t)w; head[2] = (uint32_t)h;
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef c = CGBitmapContextCreate(head + 3, w, h, 8, w * 4, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (!c) return refuse(window, key, @"it can't be drawn");
        CGContextSetRGBFillColor(c, 1, 1, 1, 1);
        CGContextFillRect(c, CGRectMake(0, 0, w, h));
        CGContextScaleCTM(c, w / s.width, h / s.height);
        CGContextConcatCTM(c, CGPDFPageGetDrawingTransform(page, kCGPDFCropBox, CGRectMake(0, 0, s.width, s.height), 0, true));
        CGContextClipToRect(c, CGPDFPageGetBoxRect(page, kCGPDFCropBox));
        CGContextDrawPDFPage(c, page);
        CGContextRelease(c);
        say_bytes(window, SAY_PIXELS, @"", out.bytes, out.length, NULL);
        answer(window, key, nil);
    } });
}
