// What we use of sherpa-onnx 2.0.4's C interface: its library comes without a header. The layouts are those of the
// sherpa-onnx-sys 2.0.4 the Rust app is built with, field by field.
#include <stdint.h>

typedef const char *S;

typedef struct { S model; float threshold, min_silence_duration, min_speech_duration; int32_t window_size; float max_speech_duration; } VadOne;
typedef struct { VadOne silero_vad; int32_t sample_rate, num_threads; S provider; int32_t debug; VadOne ten_vad; } VadModelConfig;

typedef struct { S encoder, decoder, joiner; } Transducer;
typedef struct { S model; } OneModel;
typedef struct { S encoder, decoder; } TwoModels;
typedef struct { int32_t sample_rate, feature_dim; } FeatureConfig;
typedef struct { S graph; int32_t max_active; } FstDecoder;
typedef struct { S dict_dir, lexicon, rule_fsts; } Homophones;

typedef struct {
    Transducer transducer; TwoModels paraformer; OneModel zipformer2_ctc;
    S tokens; int32_t num_threads; S provider; int32_t debug; S model_type, modeling_unit, bpe_vocab; const uint8_t *tokens_buf; int32_t tokens_buf_size;
    OneModel nemo_ctc, t_one_ctc, kaldi;
} OnlineModelConfig;
typedef struct {
    FeatureConfig feat_config; OnlineModelConfig model_config; S decoding_method; int32_t max_active_paths, enable_endpoint;
    float rule1_min_trailing_silence, rule2_min_trailing_silence, rule3_min_utterance_length; S hotwords_file; float hotwords_score;
    FstDecoder ctc_fst_decoder_config; S rule_fsts, rule_fars; float blank_penalty; const uint8_t *hotwords_buf; int32_t hotwords_buf_size; Homophones hr;
} OnlineRecognizerConfig;

typedef struct { S encoder, decoder, language, task; int32_t tail_paddings, enable_token_timestamps, enable_segment_timestamps; } Whisper;
typedef struct { S model, language; int32_t use_itn; } SenseVoice;
typedef struct { S preprocessor, encoder, uncached_decoder, cached_decoder, merged_decoder; } Moonshine;
typedef struct { S encoder, decoder, src_lang, tgt_lang; int32_t use_pnc; } Canary;
typedef struct { S encoder_adaptor, llm, embedding, tokenizer, system_prompt, user_prompt; int32_t max_new_tokens; float temperature, top_p; int32_t seed; S language; int32_t itn; S hotwords; } FunAsr;
typedef struct { S conv_frontend, encoder, decoder, tokenizer; int32_t max_total_len, max_new_tokens; float temperature, top_p; int32_t seed; S hotwords; } Qwen3;
typedef struct { S encoder, decoder, language; int32_t use_punct, use_itn; } Cohere;
typedef struct {
    Transducer transducer; OneModel paraformer, nemo_ctc; Whisper whisper; OneModel tdnn;
    S tokens; int32_t num_threads, debug; S provider, model_type, modeling_unit, bpe_vocab, telespeech_ctc;
    SenseVoice sense_voice; Moonshine moonshine; TwoModels fire_red_asr; OneModel dolphin, zipformer_ctc; Canary canary; OneModel wenet_ctc, omnilingual, medasr;
    FunAsr funasr_nano; OneModel fire_red_asr_ctc; Qwen3 qwen3_asr; Cohere cohere_transcribe; OneModel w2v_bert_ctc, kaldi;
} OfflineModelConfig;
typedef struct {
    FeatureConfig feat_config; OfflineModelConfig model_config; struct { S model; float scale; } lm_config; S decoding_method; int32_t max_active_paths;
    S hotwords_file; float hotwords_score; S rule_fsts, rule_fars; float blank_penalty; Homophones hr; FstDecoder ctc_fst_decoder_config;
} OfflineRecognizerConfig;

typedef struct { S model, lexicon, tokens, data_dir; float noise_scale, noise_scale_w, length_scale; S dict_dir; } Vits;
typedef struct { S acoustic_model, vocoder, lexicon, tokens, data_dir; float noise_scale, length_scale; S dict_dir; } Matcha;
typedef struct { S model, voices, tokens, data_dir; float length_scale; S dict_dir, lexicon, lang; } Kokoro;
typedef struct { S model, voices, tokens, data_dir; float length_scale; S lexicon; } Kitten;
typedef struct { S tokens, encoder, decoder, vocoder, data_dir, lexicon; float feat_scale, t_shift, target_rms, guidance_scale; } Zipvoice;
typedef struct { S lm_flow, lm_main, encoder, decoder, text_conditioner, vocab_json, token_scores_json; int32_t voice_embedding_cache_capacity; } Pocket;
typedef struct { S duration_predictor, text_encoder, vector_estimator, vocoder, tts_json, unicode_indexer, voice_style; } Supertonic;
typedef struct { Vits vits; int32_t num_threads, debug; S provider; Matcha matcha; Kokoro kokoro; Kitten kitten; Zipvoice zipvoice; Pocket pocket; Supertonic supertonic; } OfflineTtsModelConfig;
typedef struct { OfflineTtsModelConfig model; S rule_fsts; int32_t max_num_sentences; S rule_fars; float silence_scale; } OfflineTtsConfig;
typedef struct {
    float silence_scale, speed; int32_t sid; const float *reference_audio; int32_t reference_audio_len, reference_sample_rate; S reference_text; int32_t num_steps; S extra;
    const int32_t *phoneme_codepoints, *phoneme_codepoints_lens; int32_t phoneme_codepoints_num_sentences; S *tokens; const int32_t *tokens_lens; int32_t tokens_num_sentences;
} GenerationConfig;
typedef struct { const float *samples; int32_t sample_rate, num_samples; } Wave;
typedef struct { const float *samples; int32_t n, sample_rate; } Generated;

typedef struct Tts Tts;
typedef struct Vad Vad;
typedef struct Online Online;
typedef struct OnlineStream OnlineStream;
typedef struct Offline Offline;
typedef struct OfflineStream OfflineStream;

const Vad *SherpaOnnxCreateVoiceActivityDetector(const VadModelConfig *, float buffer_seconds);
void SherpaOnnxDestroyVoiceActivityDetector(const Vad *);
void SherpaOnnxVoiceActivityDetectorAcceptWaveform(const Vad *, const float *, int32_t);
int32_t SherpaOnnxVoiceActivityDetectorEmpty(const Vad *);
int32_t SherpaOnnxVoiceActivityDetectorDetected(const Vad *);
void SherpaOnnxVoiceActivityDetectorPop(const Vad *);
void SherpaOnnxVoiceActivityDetectorReset(const Vad *);

const Online *SherpaOnnxCreateOnlineRecognizer(const OnlineRecognizerConfig *);
const OnlineStream *SherpaOnnxCreateOnlineStream(const Online *);
void SherpaOnnxDestroyOnlineStream(const OnlineStream *);
void SherpaOnnxOnlineStreamAcceptWaveform(const OnlineStream *, int32_t rate, const float *, int32_t);
int32_t SherpaOnnxIsOnlineStreamReady(const Online *, const OnlineStream *);
void SherpaOnnxDecodeOnlineStream(const Online *, const OnlineStream *);
const char *SherpaOnnxGetOnlineStreamResultAsJson(const Online *, const OnlineStream *);
void SherpaOnnxDestroyOnlineStreamResultJson(const char *);
void SherpaOnnxOnlineStreamInputFinished(const OnlineStream *);

const Offline *SherpaOnnxCreateOfflineRecognizer(const OfflineRecognizerConfig *);
void SherpaOnnxDestroyOfflineRecognizer(const Offline *);
const OfflineStream *SherpaOnnxCreateOfflineStream(const Offline *);
void SherpaOnnxDestroyOfflineStream(const OfflineStream *);
void SherpaOnnxAcceptWaveformOffline(const OfflineStream *, int32_t rate, const float *, int32_t);
void SherpaOnnxOfflineStreamSetOption(const OfflineStream *, const char *key, const char *value);
void SherpaOnnxDecodeOfflineStream(const Offline *, const OfflineStream *);
const char *SherpaOnnxGetOfflineStreamResultAsJson(const OfflineStream *);
void SherpaOnnxDestroyOfflineStreamResultJson(const char *);

const Tts *SherpaOnnxCreateOfflineTts(const OfflineTtsConfig *);
int32_t SherpaOnnxOfflineTtsSampleRate(const Tts *);
// (it goes on for as long as `each` says 1)
const Generated *SherpaOnnxOfflineTtsGenerateWithConfig(const Tts *, const char *text, const GenerationConfig *, int32_t (*each)(const float *, int32_t n, float progress, void *), void *);
void SherpaOnnxDestroyOfflineTtsGeneratedAudio(const Generated *);
const Wave *SherpaOnnxReadWave(const char *path);
