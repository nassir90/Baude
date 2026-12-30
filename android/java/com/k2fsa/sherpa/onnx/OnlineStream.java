package com.k2fsa.sherpa.onnx;

/** The library's own names for a stream's sound and its end (jni/online-stream.cc): instance methods there, the object unused. */
final class OnlineStream {
    private static final OnlineStream ONE = new OnlineStream();
    private native void acceptWaveform(long ptr, float[] samples, int sampleRate);
    private native void delete(long ptr);
    static void feed(long ptr, float[] s, int rate) { ONE.acceptWaveform(ptr, s, rate); }
    static void free(long ptr) { ONE.delete(ptr); }
}
