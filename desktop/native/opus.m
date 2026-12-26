// Opus, 20 ms at a time, 48 kHz and one channel, as a host's Codex call takes and gives it (voice_speak, voice_event). The Mac's own.
#import "native.h"
#include <AudioToolbox/AudioToolbox.h>

#define FRAMES 960
#define MOST 1275

typedef struct { const void *bytes; UInt32 size, packets; AudioStreamPacketDescription is; } Piece;

static AudioStreamBasicDescription packets(void) { return (AudioStreamBasicDescription){ .mSampleRate = 48000, .mFormatID = kAudioFormatOpus, .mFramesPerPacket = FRAMES, .mChannelsPerFrame = 1 }; }
static AudioStreamBasicDescription samples(void) {
    return (AudioStreamBasicDescription){ .mSampleRate = 48000, .mFormatID = kAudioFormatLinearPCM, .mFormatFlags = kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
                                          .mBytesPerPacket = 2, .mFramesPerPacket = 1, .mBytesPerFrame = 2, .mChannelsPerFrame = 1, .mBitsPerChannel = 16 };
}

// The one piece there is, then none for now (which isn't the end: the converter goes on with the next).
static OSStatus give_piece(AudioConverterRef c, UInt32 *n, AudioBufferList *to, AudioStreamPacketDescription **is, void *of) {
    (void)c;
    Piece *p = of;
    if (!p->bytes) { *n = 0; return 1; }
    to->mBuffers[0].mData = (void *)p->bytes;
    to->mBuffers[0].mDataByteSize = p->size;
    to->mBuffers[0].mNumberChannels = 1;
    *n = p->packets;
    if (is) { p->is = (AudioStreamPacketDescription){ .mDataByteSize = p->size }; *is = &p->is; }
    p->bytes = NULL;
    return noErr;
}

struct Opus { AudioConverterRef in, out; };

Opus *opus_new(void) {
    Opus *o = calloc(1, sizeof *o);
    AudioStreamBasicDescription a = samples(), b = packets();
    if (AudioConverterNew(&a, &b, &o->in) != noErr || AudioConverterNew(&b, &a, &o->out) != noErr) { opus_end(o); return NULL; }
    UInt32 rate = 32000;
    AudioConverterSetProperty(o->in, kAudioConverterEncodeBitRate, sizeof rate, &rate);
    return o;
}
void opus_end(Opus *o) {
    if (!o) return;
    if (o->in) AudioConverterDispose(o->in);
    if (o->out) AudioConverterDispose(o->out);
    free(o);
}

// 960 samples as a packet, or nil: the encoder may want more before it gives its first.
NSData *opus_pack(Opus *o, const int16_t *pcm) {
    Piece p = { pcm, FRAMES * 2, FRAMES };
    uint8_t out[MOST];
    AudioBufferList to = { 1, { { 1, sizeof out, out } } };
    AudioStreamPacketDescription is = { 0 };
    UInt32 n = 1;
    OSStatus e = AudioConverterFillComplexBuffer(o->in, give_piece, &p, &n, &to, &is);
    if ((e != noErr && e != 1) || n == 0) return nil;
    return [NSData dataWithBytes:out + is.mStartOffset length:is.mDataByteSize];
}

// A packet as 16-bit sound; nil: it isn't one.
NSData *opus_open(Opus *o, NSData *packet) {
    if (!packet.length) return nil;
    Piece p = { packet.bytes, (UInt32)packet.length, 1 };
    // (up to 120 ms in one)
    NSMutableData *out = [NSMutableData dataWithLength:FRAMES * 6 * 2];
    AudioBufferList to = { 1, { { 1, (UInt32)out.length, out.mutableBytes } } };
    UInt32 n = FRAMES * 6;
    OSStatus e = AudioConverterFillComplexBuffer(o->out, give_piece, &p, &n, &to, NULL);
    if ((e != noErr && e != 1) || n == 0) return nil;
    out.length = n * 2;
    return out;
}
