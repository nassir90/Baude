// What the spotter's own model hears, freely (greedy), with its tokens: heard MODEL_DIR FILE...
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "sherpa-c-api.h"
const SherpaOnnxWave *SherpaOnnxReadWave(const char *filename);
int main(int argc, char **argv) {
  char enc[1024], dec[1024], join[1024], tok[1024];
  snprintf(enc, sizeof enc, "%s/encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx", argv[1]);
  snprintf(dec, sizeof dec, "%s/decoder-epoch-12-avg-2-chunk-16-left-64.onnx", argv[1]);
  snprintf(join, sizeof join, "%s/joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx", argv[1]);
  snprintf(tok, sizeof tok, "%s/tokens.txt", argv[1]);
  SherpaOnnxOnlineRecognizerConfig c; memset(&c, 0, sizeof c);
  c.feat_config.sample_rate = 16000; c.feat_config.feature_dim = 80;
  c.model_config.transducer.encoder = enc; c.model_config.transducer.decoder = dec; c.model_config.transducer.joiner = join;
  c.model_config.tokens = tok; c.model_config.num_threads = 1; c.model_config.provider = "cpu";
  c.decoding_method = argc > 3 && !strcmp(argv[2], "-b") ? "modified_beam_search" : "greedy_search"; c.max_active_paths = 4;
  const SherpaOnnxOnlineRecognizer *r = SherpaOnnxCreateOnlineRecognizer(&c);
  for (int a = 2; a < argc; a++) {
    if (!strcmp(argv[a], "-b")) continue;
    const SherpaOnnxWave *w = SherpaOnnxReadWave(argv[a]); if (!w) continue;
    const SherpaOnnxOnlineStream *s = SherpaOnnxCreateOnlineStream(r);
    SherpaOnnxOnlineStreamAcceptWaveform(s, w->sample_rate, w->samples, w->num_samples);
    float pad[16000] = {0}; SherpaOnnxOnlineStreamAcceptWaveform(s, 16000, pad, 16000);
    SherpaOnnxOnlineStreamInputFinished(s);
    while (SherpaOnnxIsOnlineStreamReady(r, s)) SherpaOnnxDecodeOnlineStream(r, s);
    const SherpaOnnxOnlineRecognizerResult *res = SherpaOnnxGetOnlineStreamResult(r, s);
    printf("%s\t%s\t", argv[a], res->text);
    for (int i = 0; i < res->count; i++) printf("%s ", res->tokens_arr[i]);
    printf("\n");
    SherpaOnnxDestroyOnlineRecognizerResult(res); SherpaOnnxDestroyOnlineStream(s); SherpaOnnxFreeWave(w);
  }
  return 0;
}
