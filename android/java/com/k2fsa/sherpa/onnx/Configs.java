package com.k2fsa.sherpa.onnx;

// sherpa-onnx 2.0.4's Kotlin classes (kotlin-api/*.kt), as its libsherpa-onnx-jni.so reads them by name: only what keyword spotting
// uses. Apache License 2.0, Xiaomi Corporation. Every field it reads is here and never null, or the library stops the app.
final class FeatureConfig { int sampleRate = 16000, featureDim = 80; float dither; }
final class QnnConfig { String backendLib = "", contextBinary = "", systemLib = ""; boolean htpPerfMode; }
final class OnlineTransducerModelConfig { String encoder = "", decoder = "", joiner = ""; QnnConfig qnnConfig = new QnnConfig(); }
final class OnlineParaformerModelConfig { String encoder = "", decoder = ""; }
final class OnlineZipformer2CtcModelConfig { String model = ""; }
final class OnlineNeMoCtcModelConfig { String model = ""; }
final class OnlineToneCtcModelConfig { String model = ""; }
final class KaldiModelConfig { String modelDir = ""; }
final class OnlineModelConfig {
    OnlineTransducerModelConfig transducer = new OnlineTransducerModelConfig();
    OnlineParaformerModelConfig paraformer = new OnlineParaformerModelConfig();
    OnlineZipformer2CtcModelConfig zipformer2Ctc = new OnlineZipformer2CtcModelConfig();
    OnlineNeMoCtcModelConfig neMoCtc = new OnlineNeMoCtcModelConfig();
    OnlineToneCtcModelConfig toneCtc = new OnlineToneCtcModelConfig();
    KaldiModelConfig kaldi = new KaldiModelConfig();
    String tokens = "", provider = "cpu", modelType = "zipformer2", modelingUnit = "", bpeVocab = "";
    int numThreads = 1;
    boolean debug;
}
final class KeywordSpotterConfig {
    FeatureConfig featConfig = new FeatureConfig();
    OnlineModelConfig modelConfig = new OnlineModelConfig();
    int maxActivePaths = 4, numTrailingBlanks = 1;
    String keywordsFile = "";
    float keywordsScore = 1.5f, keywordsThreshold = 0.25f;
}
