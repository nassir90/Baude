package com.k2fsa.sherpa.onnx;

/** What the library makes when it's asked what was heard (its constructor's signature is the library's). */
public final class KeywordSpotterResult {
    public final String keyword;
    public final String[] tokens;
    public final float[] timestamps;
    public KeywordSpotterResult(String keyword, String[] tokens, float[] timestamps) { this.keyword = keyword; this.tokens = tokens; this.timestamps = timestamps; }
}
