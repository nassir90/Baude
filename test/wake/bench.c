// Keyword spotting over WAV files (16 kHz, mono, 16-bit), fed 100 ms at a time as the phone does.
//   bench MODEL_DIR KEYWORDS THRESHOLD SCORE FILE...   prints "file<TAB>seconds<TAB>keyword" per hit, then "audio N cpu M"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include "sherpa-c-api.h"

static double cpu(void) {
  struct rusage u; getrusage(RUSAGE_SELF, &u);
  return u.ru_utime.tv_sec + u.ru_utime.tv_usec / 1e6 + u.ru_stime.tv_sec + u.ru_stime.tv_usec / 1e6;
}

static float *wav(const char *path, long *n) {
  FILE *f = fopen(path, "rb"); if (!f) return NULL;
  fseek(f, 0, SEEK_END); long size = ftell(f); fseek(f, 0, SEEK_SET);
  unsigned char *b = malloc(size); fread(b, 1, size, f); fclose(f);
  long at = 12, data = -1, len = 0;
  while (at + 8 <= size) {
    long l = b[at + 4] | b[at + 5] << 8 | b[at + 6] << 16 | (long)b[at + 7] << 24;
    if (!memcmp(b + at, "data", 4)) { data = at + 8; len = l; break; }
    at += 8 + l + (l & 1);
  }
  if (data < 0) { free(b); return NULL; }
  if (data + len > size) len = size - data;
  *n = len / 2;
  float *s = malloc(sizeof(float) * *n);
  for (long i = 0; i < *n; i++) s[i] = (short)(b[data + 2 * i] | b[data + 2 * i + 1] << 8) / 32768.0f;
  free(b);
  // (FLOOR=x: a quiet microphone's own hiss, x of full scale, where a file has none: no real one is ever exactly silent)
  const char *floor = getenv("FLOOR");
  if (floor) { float a = atof(floor); unsigned r = 1; for (long i = 0; i < *n; i++) { r = r * 1103515245 + 12345; s[i] += a * ((r >> 8) / 8388608.0f - 1.0f); } }
  return s;
}

int main(int argc, char **argv) {
  if (argc < 6) { fprintf(stderr, "bench MODEL_DIR KEYWORDS THRESHOLD SCORE FILE...\n"); return 2; }
  char enc[1024], dec[1024], join[1024], tok[1024];
  snprintf(enc, sizeof enc, "%s/encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx", argv[1]);
  snprintf(dec, sizeof dec, "%s/decoder-epoch-12-avg-2-chunk-16-left-64.onnx", argv[1]);
  snprintf(join, sizeof join, "%s/joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx", argv[1]);
  snprintf(tok, sizeof tok, "%s/tokens.txt", argv[1]);
  SherpaOnnxKeywordSpotterConfig c; memset(&c, 0, sizeof c);
  c.feat_config.sample_rate = 16000; c.feat_config.feature_dim = 80;
  c.model_config.transducer.encoder = enc; c.model_config.transducer.decoder = dec; c.model_config.transducer.joiner = join;
  c.model_config.tokens = tok; c.model_config.num_threads = 1; c.model_config.provider = "cpu";
  c.max_active_paths = getenv("PATHS") ? atoi(getenv("PATHS")) : 4; c.num_trailing_blanks = getenv("BLANKS") ? atoi(getenv("BLANKS")) : 1;
  c.keywords_score = atof(argv[4]); c.keywords_threshold = atof(argv[3]); c.keywords_file = argv[2];
  const SherpaOnnxKeywordSpotter *k = SherpaOnnxCreateKeywordSpotter(&c);
  if (!k) { fprintf(stderr, "no spotter\n"); return 1; }
  double audio = 0, t0 = cpu();
  for (int a = 5; a < argc; a++) {
    long n; float *s = wav(argv[a], &n);
    if (!s) { fprintf(stderr, "can't read %s\n", argv[a]); continue; }
    const SherpaOnnxOnlineStream *st = SherpaOnnxCreateKeywordStream(k);
    long fed = 0;
    float pad[8000] = {0};
    long step = getenv("CHUNK") ? atol(getenv("CHUNK")) : 1600;
    for (long i = 0; i <= n; i += step) {
      long m = n - i < step ? n - i : step;
      if (m > 0) SherpaOnnxOnlineStreamAcceptWaveform(st, 16000, s + i, m), fed += m;
      else SherpaOnnxOnlineStreamAcceptWaveform(st, 16000, pad, 8000);
      while (SherpaOnnxIsKeywordStreamReady(k, st)) {
        SherpaOnnxDecodeKeywordStream(k, st);
        const SherpaOnnxKeywordResult *r = SherpaOnnxGetKeywordResult(k, st);
        if (r && r->keyword && r->keyword[0]) {
          printf("%s\t%.2f\t%s\t%.2f\t%.2f\n", argv[a], fed / 16000.0, r->keyword, r->count ? r->timestamps[r->count - 1] : -1.0, r->start_time);
          if (getenv("ANEW")) { SherpaOnnxDestroyKeywordResult(r); r = NULL; SherpaOnnxDestroyOnlineStream(st); st = SherpaOnnxCreateKeywordStream(k); break; }
          SherpaOnnxResetKeywordStream(k, st);
        }
        if (r) SherpaOnnxDestroyKeywordResult(r);
      }
    }
    audio += n / 16000.0;
    SherpaOnnxDestroyOnlineStream(st);
    free(s);
  }
  printf("audio %.1f cpu %.2f\n", audio, cpu() - t0);
  SherpaOnnxDestroyKeywordSpotter(k);
  return 0;
}
