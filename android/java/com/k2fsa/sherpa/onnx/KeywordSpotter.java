package com.k2fsa.sherpa.onnx;

/** sherpa-onnx's keyword spotter, fed 16 kHz sound. The library is loaded by whoever makes one (baude.blood.Wake).
 *
 * <p>A stream that's heard a lot hears the phrase less well (test/wake/renew.c: 123 of 200 said over 50 minutes, against 141 a stream
 * each), so there are STREAMS of them, each started afresh every RENEW seconds, staggered: a phrase always falls whole in one begun a
 * little before it (161 of 200). */
public final class KeywordSpotter {
    private static final int STREAMS = 3;
    private static final int RENEW = 6;
    private long ptr;
    private final long[] streams = new long[STREAMS];
    private long fed;

    /** The model's files in `dir` (gigaspeech 3.3M), the phrases' tokens in `keywords`, a line each. */
    public KeywordSpotter(String dir, String keywords, float threshold, float score) {
        KeywordSpotterConfig c = new KeywordSpotterConfig();
        c.modelConfig.transducer.encoder = dir + "/encoder.int8.onnx";
        c.modelConfig.transducer.decoder = dir + "/decoder.onnx";
        c.modelConfig.transducer.joiner = dir + "/joiner.int8.onnx";
        c.modelConfig.tokens = dir + "/tokens.txt";
        c.keywordsFile = keywords;
        c.keywordsThreshold = threshold;
        c.keywordsScore = score;
        ptr = newFromFile(c);
        if (ptr == 0) throw new IllegalStateException("The Hey Meta model can't be read");
        for (int j = 0; j < STREAMS; j++) streams[j] = createStream(ptr, "");
    }

    /** Sound, -1 to 1. The phrase heard, or null. */
    public String hear(float[] sound, int rate) {
        long renew = (long) RENEW * rate;
        for (int j = 0; j < STREAMS; j++) {
            if (fed > 0 && (fed + j * renew / STREAMS) % renew < sound.length) anew(j);
            OnlineStream.feed(streams[j], sound, rate);
            while (isReady(ptr, streams[j])) {
                decode(ptr, streams[j]);
                KeywordSpotterResult r = getResult(ptr, streams[j]);
                if (r != null && r.keyword != null && !r.keyword.isEmpty()) { fed += sound.length; reset(); return r.keyword; }
            }
        }
        fed += sound.length;
        return null;
    }

    /** Starts again, nothing heard before counting. */
    public void reset() { for (int j = 0; j < STREAMS; j++) anew(j); }

    private void anew(int j) {
        OnlineStream.free(streams[j]);
        streams[j] = createStream(ptr, "");
    }

    public void release() {
        for (int j = 0; j < STREAMS; j++) if (streams[j] != 0) { OnlineStream.free(streams[j]); streams[j] = 0; }
        if (ptr != 0) { delete(ptr); ptr = 0; }
    }

    private native long newFromFile(KeywordSpotterConfig config);
    private native long createStream(long ptr, String keywords);
    private native boolean isReady(long ptr, long stream);
    private native void decode(long ptr, long stream);
    private native KeywordSpotterResult getResult(long ptr, long stream);
    private native void delete(long ptr);
}
