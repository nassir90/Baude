// Getting the speech models: what rust/voice/models.sh fetches, to the same folder, and only when the person asks: by Install in Settings →
// Dependencies, here in the app, or in a terminal by the command beside it: `"Baude Blood" --install-voice-models cpu` (or parakeet-v2, parakeet-v3). Each file's
// checksum is known before it's asked for; one that isn't what it should be is thrown away.
#import "native.h"
#include <CommonCrypto/CommonDigest.h>
#include <sys/stat.h>
#include <unistd.h>

static NSString *const RELEASE = @"https://github.com/k2-fsa/sherpa-onnx/releases/download/";
static NSString *const VOICES = @"https://huggingface.co/kyutai/tts-voices/resolve/main/";
static NSString *const PARAKEETS = @"https://huggingface.co/csukuangfj/";
static NSString *const STREAMING = @"sherpa-onnx-nemo-streaming-fast-conformer-transducer-en-480ms-int8";
static NSString *const PARAKEET2 = @"sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8";
static NSString *const PARAKEET3 = @"sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
static NSString *const WHISPER = @"sherpa-onnx-whisper-base.en";
static NSString *const POCKET = @"sherpa-onnx-pocket-tts-int8-2026-01-26";

static NSString *const INSTALL = @"--install-voice-models";

static NSString *folder(void) {
    const char *own = getenv("BAUDE_VOICE_DIR");
    if (own && *own) return @(own);
    const char *home = getenv("HOME");
    return [home && *home ? @(home) : NSHomeDirectory() stringByAppendingPathComponent:@".cache/baude-voice"];
}

// ---- what's here

static bool has(NSString *under, NSArray<NSString *> *names) {
    for (NSString *n in names) {
        struct stat st;
        if (stat([[folder() stringByAppendingPathComponent:under] stringByAppendingPathComponent:n].fileSystemRepresentation, &st) != 0 || !S_ISREG(st.st_mode) || st.st_size == 0) return false;
    }
    return true;
}

// What's being got for each kind asked for in the app: how much of it, 0 to 100, or why it stopped.
static NSMutableDictionary<NSString *, id> *getting(void) {
    static NSMutableDictionary *all;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ all = [NSMutableDictionary dictionary]; });
    return all;
}

NSArray *models_here(void) {
    NSArray *transducer = @[ @"encoder.int8.onnx", @"decoder.int8.onnx", @"joiner.int8.onnx", @"tokens.txt" ];
    NSArray *voices = @[ @"alba.wav", @"marius.wav", @"anna.wav", @"fantine.wav", @"javert.wav", @"cosette.wav", @"jean.wav", @"eponine.wav", @"azelma.wav" ];
    NSString *exe = [NSProcessInfo.processInfo.arguments[0].stringByResolvingSymlinksInPath stringByReplacingOccurrencesOfString:@"'" withString:@"'\"'\"'"];
    NSMutableArray *out = [NSMutableArray array];
    void (^row)(NSString *, NSString *, NSString *, NSString *, bool) = ^(NSString *dep, NSString *name, NSString *kind, NSString *at, bool here) {
        id now = nil;
        @synchronized (getting()) { now = getting()[kind]; }
        [out addObject:@{ @"dep": dep, @"name": name, @"fix": [NSString stringWithFormat:@"'%@' %@ %@", exe, INSTALL, kind], @"present": @(here), @"path": here ? [folder() stringByAppendingPathComponent:at] : @"",
            @"kind": kind, @"got": [now isKindOfClass:NSNumber.class] ? now : @(-1), @"why": [now isKindOfClass:NSString.class] ? now : @"" }];
    };
    row(@"silero-vad", @"Silero VAD", @"cpu", @"silero_vad.onnx", has(@"", @[ @"silero_vad.onnx" ]));
    row(@"nemo-streaming", @"CPU / NeMo Streaming", @"cpu", STREAMING, has(STREAMING, transducer));
    row(@"tinyasr", @"CPU / tinyasr (English)", @"tinyasr", @"tinyasr", has(@"tinyasr", @[ @"en-ru-uk.tzf", @"silero_vad.onnx" ]));
    row(@"parakeet-v3", @"CPU / Parakeet TDT v3", @"parakeet-v3", PARAKEET3, has(PARAKEET3, transducer));
    row(@"parakeet-v2", @"CPU / Parakeet TDT v2", @"parakeet-v2", PARAKEET2, has(PARAKEET2, transducer));
    row(@"whisper-base", @"CPU / Whisper Base", @"cpu", WHISPER, has(WHISPER, @[ @"base.en-encoder.int8.onnx", @"base.en-decoder.int8.onnx", @"base.en-tokens.txt" ]));
    row(@"pocket-tts", @"CPU / Pocket TTS", @"cpu", POCKET, has(@"", voices) && has(POCKET, @[ @"lm_flow.int8.onnx", @"lm_main.int8.onnx", @"encoder.onnx", @"decoder.int8.onnx", @"text_conditioner.onnx", @"vocab.json", @"token_scores.json" ]));
    return out;
}

// ---- what there is to get: {name, hash, url}, an archive unpacked where it lands

static NSArray<NSDictionary *> *wanted(NSString *kind) {
    // (a test's own list, of files of its own)
    const char *own = getenv("BAUDE_VOICE_LIST");
    if (own && *own) {
        NSDictionary *all = [NSJSONSerialization JSONObjectWithData:[NSData dataWithContentsOfFile:@(own)] ?: NSData.data options:0 error:nil];
        return [all isKindOfClass:NSDictionary.class] ? all[kind] : nil;
    }
    NSDictionary *(^one)(NSString *, NSString *, NSString *) = ^(NSString *name, NSString *hash, NSString *url) { return @{ @"name": name, @"hash": hash, @"url": url }; };
    NSDictionary *(^archive)(NSString *, NSString *, NSString *) = ^(NSString *model, NSString *hash, NSString *of) {
        NSString *file = [model stringByAppendingString:@".tar.bz2"];
        return one(file, hash, [NSString stringWithFormat:@"%@%@/%@", RELEASE, of, file]);
    };
    NSDictionary *vad = one(@"silero_vad.onnx", @"9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6", [RELEASE stringByAppendingString:@"asr-models/silero_vad.onnx"]);
    // (Parakeet's four files, each on its own: its archives hold more than is wanted, and take twice the room while they're unpacked)
    NSArray *(^parakeet)(NSString *, NSString *, NSArray<NSString *> *) = ^(NSString *model, NSString *commit, NSArray<NSString *> *hashes) {
        NSMutableArray *out = [NSMutableArray arrayWithObject:vad];
        [@[ @"encoder.int8.onnx", @"decoder.int8.onnx", @"joiner.int8.onnx", @"tokens.txt" ] enumerateObjectsUsingBlock:^(NSString *file, NSUInteger i, BOOL *stop) {
            (void)stop;
            [out addObject:one([model stringByAppendingPathComponent:file], hashes[i], [NSString stringWithFormat:@"%@%@/resolve/%@/%@", PARAKEETS, model, commit, file])];
        }];
        return out;
    };
    if ([kind isEqual:@"parakeet-v2"]) return parakeet(PARAKEET2, @"84b478d541cdbf0c296a7ab5f1e20a6f8f998114", @[
        @"92a10bd9c23936ea0566c29f963bc57c2a5df4261b6a8921c39abea66557ca8b", @"4d097bae3bac5c96018d5293ba39f1b657296102b142affda40378f38b020f41",
        @"77a29f3e5ac7d37074e0af465391b80f314015d5b97f0f90c6c7767f1d56f428", @"ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d" ]);
    if ([kind isEqual:@"parakeet-v3"]) return parakeet(PARAKEET3, @"47ae16ffe8296c615b38407145d645adf5f9e8c0", @[
        @"269c3819b33395c9a85b68afa6378d76cb52ccb2f38cb9e657285c23e0a1ebe8", @"0222a86147299d4dee90edf95b6d13827edb42ad8b7c9cf0b2582f030937c0b5",
        @"cbd02f3696e9944970111fb439d9c3fd365a80374565f13f2b9c7007d253fc98", @"d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d" ]);
    if ([kind isEqual:@"tinyasr"]) return @[ vad,
        one(@"tinyasr/silero_vad.onnx.gz", @"4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
            @"https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/models/silero_vad.onnx.gz"),
        one(@"tinyasr/en-ru-uk.tzf.gz", @"5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
            @"https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/models/en-ru-uk.tzf.gz") ];
    if (![kind isEqual:@"cpu"]) return nil;
    NSDictionary *(^voice)(NSString *, NSString *, NSString *) = ^(NSString *name, NSString *hash, NSString *at) { return one([name stringByAppendingString:@".wav"], hash, [VOICES stringByAppendingString:at]); };
    return @[
        vad,
        archive(STREAMING, @"da93061cbf7b708b6b65976f70b29f519be29df750d8cdcabf98c65645930f13", @"asr-models"),
        archive(POCKET, @"f4da7c7bd465f7b91e89191487fe90504396a51d6f0bcf94d0787633e2657293", @"tts-models"),
        archive(WHISPER, @"475bc7052ce299c007f6d5d5407ba8601f819a2867f6eecee510ed17df581542", @"asr-models"),
        voice(@"alba", @"46264e83cb99115c3d210260e029117566d9c64f20266d10daa78107759ede3e", @"alba-mackenna/casual.wav"),
        voice(@"marius", @"076968c3122520f3412eb7090e8c1c3f75fe57be1e24a2f96465583d84c71e16", @"voice-donations/Selfie.wav"),
        voice(@"anna", @"0a6de25cf12bf1540beb85979f306a92be81fecc051c547c5395e7e5237a3856", @"vctk/p228_023_enhanced.wav"),
        voice(@"fantine", @"5f07d4e2a3f20a15572aae885156b43ef3fc12ef3812996fd135680d9956448b", @"vctk/p244_023_enhanced.wav"),
        voice(@"javert", @"b889e080eec3efa824bddaf875b4f531d75464f88128d08941ae648d9d3ade70", @"voice-donations/Butter.wav"),
        voice(@"cosette", @"7f8a92c1b60040f93d82093099a456f0fa997c715065078800a8e95db60bea77", @"expresso/ex04-ex02_confused_001_channel1_499s.wav"),
        voice(@"jean", @"a5a00cb7dd838006bb43f6a9d0c505e79be7ddca9ef1e472d80191d22cb8a784", @"ears/p010/freeform_speech_01_enhanced.wav"),
        voice(@"eponine", @"a13c27fb47627b05223691a0ef2974358a18c886e6c2f9d2762ff1d02c20926b", @"vctk/p262_023_enhanced.wav"),
        voice(@"azelma", @"60e3d26cdf2efdec5df712152c839928f4d5522821e6554ae11fd96c57ab1026", @"vctk/p303_023_enhanced.wav"),
    ];
}

static NSString *hash_of(NSString *path) {
    NSInputStream *in = [NSInputStream inputStreamWithFileAtPath:path];
    [in open];
    CC_SHA256_CTX c;
    CC_SHA256_Init(&c);
    NSMutableData *part = [NSMutableData dataWithLength:1 << 20];
    NSInteger n;
    while ((n = [in read:part.mutableBytes maxLength:part.length]) > 0) CC_SHA256_Update(&c, part.bytes, (CC_LONG)n);
    [in close];
    uint8_t sum[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256_Final(sum, &c);
    NSMutableString *out = [NSMutableString string];
    for (size_t i = 0; i < sizeof sum; i++) [out appendFormat:@"%02x", sum[i]];
    return out;
}

// ---- getting it

@interface Getting : NSObject <NSURLSessionDownloadDelegate>
@property(strong) NSString *name, *why;
@property(strong) NSString *nth;
@property(strong) dispatch_semaphore_t came;
@property double told;
// Told how much of the file is here, 0 to 1; without it, it's said on the terminal.
@property(copy) void (^far)(double);
@end

@implementation Getting
// On a terminal the line's written over; elsewhere there's a line a file.
- (void)say:(int64_t)done of:(int64_t)of {
    if (self.far) { if (of > 0) self.far((double)done / of); return; }
    if (!isatty(1)) return;
    if (of > 0) printf("\r\033[K%s %s  %lld%% of %.1f MB", self.nth.UTF8String, self.name.UTF8String, done * 100 / of, of / 1e6);
    else printf("\r\033[K%s %s  %.1f MB", self.nth.UTF8String, self.name.UTF8String, done / 1e6);
    fflush(stdout);
}
- (NSString *)to { return [folder() stringByAppendingPathComponent:self.name]; }
- (NSString *)part { return [self.to stringByAppendingString:@".part"]; }
- (void)URLSession:(NSURLSession *)s downloadTask:(NSURLSessionDownloadTask *)t didWriteData:(int64_t)part totalBytesWritten:(int64_t)done totalBytesExpectedToWrite:(int64_t)of {
    (void)s; (void)t; (void)part;
    double now = (double)clock_gettime_nsec_np(CLOCK_UPTIME_RAW) / NSEC_PER_SEC;
    if (now - self.told < 0.2 && done != of) return;
    self.told = now;
    [self say:done of:of];
}
- (void)URLSession:(NSURLSession *)s downloadTask:(NSURLSessionDownloadTask *)t didFinishDownloadingToURL:(NSURL *)at {
    (void)s;
    NSInteger code = [t.response isKindOfClass:NSHTTPURLResponse.class] ? ((NSHTTPURLResponse *)t.response).statusCode : 200;
    if (code >= 400) { self.why = [NSString stringWithFormat:@"the server said %ld", (long)code]; return; }
    NSError *e = nil;
    [NSFileManager.defaultManager removeItemAtPath:self.part error:nil];
    if (![NSFileManager.defaultManager moveItemAtURL:at toURL:[NSURL fileURLWithPath:self.part] error:&e]) self.why = e.localizedDescription;
}
- (void)URLSession:(NSURLSession *)s task:(NSURLSessionTask *)t didCompleteWithError:(NSError *)e {
    (void)s; (void)t;
    if (e) self.why = e.localizedDescription;
    dispatch_semaphore_signal(self.came);
}

// One file, whole and as it should be. Why it isn't, or nil.
- (NSString *)get:(NSDictionary *)f with:(NSURLSession *)session {
    NSString *hash = f[@"hash"];
    bool came = false;
    if (![hash_of(self.to) isEqual:hash]) {
        NSURL *from = [NSURL URLWithString:f[@"url"]];
        [NSFileManager.defaultManager createDirectoryAtPath:self.to.stringByDeletingLastPathComponent withIntermediateDirectories:YES attributes:nil error:nil];
        if (![from.scheme isEqual:@"https"] && !getenv("BAUDE_VOICE_LIST")) return @"its address isn't a secure one";
        for (int turn = 0; turn < 3; turn++) {
            self.why = nil;
            [[session downloadTaskWithURL:from] resume];
            dispatch_semaphore_wait(self.came, DISPATCH_TIME_FOREVER);
            if (!self.why) break;
        }
        if (self.why) return self.why;
        if (![hash_of(self.part) isEqual:hash]) {
            [NSFileManager.defaultManager removeItemAtPath:self.part error:nil];
            return @"it isn't what it should be: its checksum is another's. It's been thrown away";
        }
        if (rename(self.part.fileSystemRepresentation, self.to.fileSystemRepresentation) != 0) return @(strerror(errno));
        came = true;
    }
    if ([self.name hasSuffix:@".gz"]) {
        NSString *out = self.to.stringByDeletingPathExtension;
        if (![NSFileManager.defaultManager createFileAtPath:self.part contents:nil attributes:nil]) return @"couldn't create the model file";
        NSTask *t = [NSTask new];
        t.executableURL = [NSURL fileURLWithPath:@"/usr/bin/gzip"];
        t.arguments = @[ @"-dc", self.to ];
        t.standardInput = NSFileHandle.fileHandleWithNullDevice;
        NSError *e = nil;
        NSFileHandle *file = [NSFileHandle fileHandleForWritingToURL:[NSURL fileURLWithPath:self.part] error:&e];
        if (!file) return e.localizedDescription;
        t.standardOutput = file;
        if ([t launchAndReturnError:&e]) [t waitUntilExit];
        [file closeFile];
        if (!e && !t.terminationStatus && !rename(self.part.fileSystemRepresentation, out.fileSystemRepresentation)) {
            [NSFileManager.defaultManager removeItemAtPath:self.to error:nil];
            return nil;
        }
        [NSFileManager.defaultManager removeItemAtPath:self.part error:nil];
        return e.localizedDescription ?: @"it couldn't be unpacked";
    }
    if (![self.name hasSuffix:@".tar.bz2"]) {
        // (one of a model's own files, where its archive was got before: what's left of that is only in the way)
        NSString *model = self.name.stringByDeletingLastPathComponent;
        if (model.length) for (NSString *end in @[ @".tar.bz2", @".tar.bz2.part" ]) [NSFileManager.defaultManager removeItemAtPath:[[folder() stringByAppendingPathComponent:model] stringByAppendingString:end] error:nil];
        return nil;
    }
    // (as models.sh marks what's unpacked: neither does it over)
    NSString *ready = [[self.to substringToIndex:self.to.length - 8] stringByAppendingPathComponent:@".ready"];
    if (!came && access(ready.fileSystemRepresentation, F_OK) == 0) return nil;
    if (!self.far && isatty(1)) { printf("\r\033[K%s %s  unpacking", self.nth.UTF8String, self.name.UTF8String); fflush(stdout); }
    NSTask *t = [NSTask new];
    t.executableURL = [NSURL fileURLWithPath:@"/usr/bin/tar"];
    t.arguments = @[ @"-xjf", self.name ];
    t.currentDirectoryURL = [NSURL fileURLWithPath:folder()];
    t.standardInput = NSFileHandle.fileHandleWithNullDevice;
    NSError *e = nil;
    if (![t launchAndReturnError:&e]) return e.localizedDescription;
    [t waitUntilExit];
    if (t.terminationStatus != 0) return @"it couldn't be unpacked";
    [NSData.data writeToFile:ready atomically:NO];
    return nil;
}
@end

// Every file of a kind, one after another. Why it stopped, or nil. `ends`, told of each.
static NSString *get_all(NSArray<NSDictionary *> *files, void (^far)(NSUInteger, double), void (^ends)(Getting *, NSString *)) {
    NSError *e = nil;
    if (![NSFileManager.defaultManager createDirectoryAtPath:folder() withIntermediateDirectories:YES attributes:nil error:&e]) return e.localizedDescription;
    NSURLSessionConfiguration *c = NSURLSessionConfiguration.ephemeralSessionConfiguration;
    c.timeoutIntervalForRequest = 60;
    Getting *g = [Getting new];
    g.came = dispatch_semaphore_create(0);
    NSURLSession *session = [NSURLSession sessionWithConfiguration:c delegate:g delegateQueue:nil];
    NSString *stopped = nil;
    for (NSUInteger i = 0; i < files.count && !stopped; i++) @autoreleasepool {
        g.name = files[i][@"name"];
        g.nth = [NSString stringWithFormat:@"%lu/%lu", (unsigned long)i + 1, (unsigned long)files.count];
        if (far) { far(i, 0); g.far = ^(double part) { far(i, part); }; }
        NSString *why = [g get:files[i] with:session];
        if (ends) ends(g, why);
        if (why) stopped = [NSString stringWithFormat:@"%@: %@", g.name, why];
    }
    // (it holds its delegate until it's told)
    [session finishTasksAndInvalidate];
    return stopped;
}

// About how many MB a file is: how far along the whole is goes by these.
static double weight(NSDictionary *f) {
    NSString *name = f[@"name"];
    if ([name hasSuffix:@".tzf.gz"]) return 33;
    if ([name hasPrefix:STREAMING]) return 100;
    if ([name hasPrefix:POCKET]) return 94;
    if ([name hasPrefix:WHISPER]) return 199;
    return [name hasSuffix:@"encoder.int8.onnx"] ? 640 : 1;
}

// Asked for in the app. One kind at a time: they share files.
bool models_get(NSString *kind) {
    NSArray<NSDictionary *> *files = wanted(kind);
    if (!files.count) return false;
    @synchronized (getting()) {
        if ([getting()[kind] isKindOfClass:NSNumber.class]) return true;
        getting()[kind] = @0;
    }
    static dispatch_queue_t q;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ q = dispatch_queue_create("baude.models", dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_UTILITY, 0)); });
    dispatch_async(q, ^{
        double all = 0;
        for (NSDictionary *f in files) all += weight(f);
        NSString *why = get_all(files, ^(NSUInteger i, double part) {
            double have = weight(files[i]) * MIN(part, 1);
            for (NSUInteger k = 0; k < i; k++) have += weight(files[k]);
            // (all of it only once it's unpacked too)
            @synchronized (getting()) { getting()[kind] = @(MIN((int)(have * 100 / all), 99)); }
        }, nil);
        @synchronized (getting()) { getting()[kind] = why; }
    });
    return true;
}

// This start is only to install them: the program's exit code. -1: it isn't.
int models_install(void) {
    NSArray<NSString *> *args = NSProcessInfo.processInfo.arguments;
    if (args.count < 2 || ![args[1] isEqual:INSTALL]) return -1;
    NSArray<NSDictionary *> *files = args.count == 3 ? wanted(args[2]) : nil;
    if (!files.count) { fprintf(stderr, "Expected %s cpu, tinyasr, parakeet-v2 or parakeet-v3\n", INSTALL.UTF8String); return 2; }
    NSString *stopped = get_all(files, nil, ^(Getting *g, NSString *why) {
        printf("%s%s %s  %s\n", isatty(1) ? "\r\033[K" : "", g.nth.UTF8String, g.name.UTF8String, why ? "failed" : "installed");
        fflush(stdout);
    });
    if (stopped) fprintf(stderr, "%s\n", stopped.UTF8String);
    return stopped ? 1 : 0;
}
