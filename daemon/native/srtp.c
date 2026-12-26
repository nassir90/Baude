// Cisco's libsrtp 2.8.3 (srtp/, its files unchanged, its licence beside them), built as one: only what a call's sound needs, AES by its own
// tables and HMAC-SHA1. No debug logging and no error file, so nothing of a key is ever written.
#define HAVE_STDLIB_H 1
#define HAVE_STDINT_H 1
#define HAVE_INTTYPES_H 1
#define HAVE_SYS_TYPES_H 1
#define HAVE_NETINET_IN_H 1
#define HAVE_UINT8_T 1
#define HAVE_UINT16_T 1
#define HAVE_UINT32_T 1
#define HAVE_UINT64_T 1
#define HAVE_INT32_T 1
#define SIZEOF_UNSIGNED_LONG 8
#define SIZEOF_UNSIGNED_LONG_LONG 8
#define CPU_CISC 1
#define PACKAGE_STRING "libsrtp2 2.8.3"
#define PACKAGE_VERSION "2.8.3"
#if defined(__BYTE_ORDER__) && __BYTE_ORDER__ != __ORDER_LITTLE_ENDIAN__
#define WORDS_BIGENDIAN 1
#endif
#pragma GCC diagnostic ignored "-Wunused-parameter"
#pragma GCC diagnostic ignored "-Wsign-compare"
// (what of its headers waits for its configure to have run)
#define HAVE_CONFIG_H 1
#include "srtp/datatypes.h"
#undef HAVE_CONFIG_H
#include "srtp/aes.c"
#include "srtp/aes_icm.c"
#include "srtp/alloc.c"
#include "srtp/auth.c"
#include "srtp/auth_test_cases.c"
#include "srtp/cipher.c"
#include "srtp/cipher_test_cases.c"
#include "srtp/crypto_kernel.c"
#include "srtp/datatypes.c"
#include "srtp/err.c"
#include "srtp/hmac.c"
#include "srtp/key.c"
#include "srtp/null_auth.c"
#include "srtp/null_cipher.c"
#include "srtp/rdb.c"
#include "srtp/rdbx.c"
#include "srtp/sha1.c"
#include "srtp/srtp.c"
