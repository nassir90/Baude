// What a call's WebRTC peer (daemon/peer/, a process of its own) needs of the system: DTLS by the system's own libssl, opened
// here as it's asked for (OpenSSL 1.1 or 3; the Mac's LibreSSL), so a machine without it only has no calls; and its UDP sockets.
// Its sound is sealed by Cisco's libsrtp (srtp.c), with the keys that handshake gives.
// One peer a process, one thread. Below 0 is a failure, `host_peer_why` its words.
#include <arpa/inet.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <unistd.h>
#include "srtp/srtp.h"

#define PACKET 1500
#define QUEUED 64
#define SOCKETS 16
// A record that fits any way there is, with room for IP's, UDP's and a tunnel's headers.
#define MTU 1200

// libssl's, by their documented types; the numbers are its headers'.
#define LIB(X) \
    X(void *, DTLS_method, (void)) X(void *, SSL_CTX_new, (const void *)) X(long, SSL_CTX_ctrl, (void *, int, long, void *)) \
    X(int, SSL_CTX_use_certificate, (void *, void *)) X(int, SSL_CTX_use_PrivateKey, (void *, void *)) \
    X(void, SSL_CTX_set_verify, (void *, int, int (*)(int, void *))) X(int, SSL_CTX_set_tlsext_use_srtp, (void *, const char *)) \
    X(void *, SSL_new, (void *)) X(long, SSL_ctrl, (void *, int, long, void *)) X(void, SSL_set_bio, (void *, void *, void *)) \
    X(void, SSL_set_connect_state, (void *)) X(void, SSL_set_accept_state, (void *)) X(int, SSL_do_handshake, (void *)) \
    X(int, SSL_read, (void *, void *, int)) X(int, SSL_write, (void *, const void *, int)) X(int, SSL_get_error, (const void *, int)) \
    X(int, SSL_shutdown, (void *)) X(void *, SSL_get_selected_srtp_profile, (void *)) \
    X(int, SSL_export_keying_material, (void *, unsigned char *, size_t, const char *, size_t, const unsigned char *, size_t, int)) \
    X(void *, BIO_meth_new, (int, const char *)) X(int, BIO_meth_set_write, (void *, int (*)(void *, const char *, int))) \
    X(int, BIO_meth_set_read, (void *, int (*)(void *, char *, int))) X(int, BIO_meth_set_ctrl, (void *, long (*)(void *, int, long, void *))) \
    X(void *, BIO_new, (void *)) X(void, BIO_set_init, (void *, int)) X(void, BIO_set_flags, (void *, int)) X(void, BIO_clear_flags, (void *, int)) \
    X(void *, EVP_PKEY_CTX_new_id, (int, void *)) X(int, EVP_PKEY_keygen_init, (void *)) X(int, EVP_PKEY_CTX_ctrl, (void *, int, int, int, int, void *)) \
    X(int, EVP_PKEY_keygen, (void *, void **)) X(const void *, EVP_sha256, (void)) X(const void *, EVP_sha1, (void)) X(const void *, EVP_get_digestbyname, (const char *)) \
    X(void *, X509_new, (void)) X(int, X509_set_version, (void *, long)) X(void *, X509_get_serialNumber, (void *)) X(int, ASN1_INTEGER_set, (void *, long)) \
    X(void *, X509_getm_notBefore, (const void *)) X(void *, X509_getm_notAfter, (const void *)) X(void *, X509_gmtime_adj, (void *, long)) \
    X(int, X509_set_pubkey, (void *, void *)) X(void *, X509_get_subject_name, (const void *)) \
    X(int, X509_NAME_add_entry_by_txt, (void *, const char *, int, const unsigned char *, int, int, int)) X(int, X509_set_issuer_name, (void *, void *)) \
    X(int, X509_sign, (void *, void *, const void *)) X(int, X509_digest, (const void *, const void *, unsigned char *, unsigned int *)) \
    X(unsigned char *, HMAC, (const void *, const void *, int, const unsigned char *, size_t, unsigned char *, unsigned int *)) \
    X(unsigned long, ERR_get_error, (void)) X(void, ERR_error_string_n, (unsigned long, char *, size_t)) X(void, ERR_clear_error, (void))
#define X(ret, name, args) ret(*name) args;
static struct { LIB(X) void *(*peer_certificate)(const void *); } L;
#undef X

struct packet { uint16_t len; uint8_t bytes[PACKET]; };
static struct {
    void *ctx, *ssl, *cert;
    int state; // 0 not yet, 1 up, 2 over, below 0 failed
    const uint8_t *in;
    size_t in_len;
    struct packet out[QUEUED];
    unsigned first, waiting;
    char digest[32], proof[256], why[256];
    int socks[SOCKETS], bound;
    uint32_t leads;
    srtp_t ours, theirs;
} P;

static int fail(const char *what) {
    unsigned long e = L.ERR_get_error ? L.ERR_get_error() : 0;
    char said[160] = "";
    if (e) L.ERR_error_string_n(e, said, sizeof said);
    snprintf(P.why, sizeof P.why, "%s%s%s", what, *said ? ": " : "", said);
    return P.state = -1;
}

int32_t host_peer_why(uint8_t *into, size_t len) {
    size_t n = strlen(P.why);
    if (n > len) n = len;
    memcpy(into, P.why, n);
    return (int32_t)n;
}

static int load(void) {
    static const char *const names[] = {
#ifdef __APPLE__
        // (the unversioned one ends the program that opens it)
        "/usr/lib/libssl.48.dylib",
#else
        "libssl.so.3", "libssl.so.1.1",
#endif
    };
    void *lib = NULL;
    for (size_t i = 0; !lib && i < sizeof names / sizeof *names; i++) lib = dlopen(names[i], RTLD_NOW | RTLD_LOCAL);
    if (!lib) return fail("this machine has no libssl a call can use");
#define X(ret, name, args) \
    *(void **)&L.name = dlsym(lib, #name); \
    if (!L.name) { L.ERR_get_error = NULL; return fail("this machine's libssl has no " #name); }
    LIB(X)
#undef X
    *(void **)&L.peer_certificate = dlsym(lib, "SSL_get1_peer_certificate");
    if (!L.peer_certificate) *(void **)&L.peer_certificate = dlsym(lib, "SSL_get_peer_certificate");
    return L.peer_certificate ? 0 : fail("this machine's libssl gives no certificate");
}

static int put(void *b, const char *from, int len) {
    (void)b;
    if (len < 0 || len > PACKET) return -1;
    // (full: lost, as on any network; the handshake says it again)
    if (P.waiting < QUEUED) {
        struct packet *p = &P.out[(P.first + P.waiting++) % QUEUED];
        p->len = (uint16_t)len;
        memcpy(p->bytes, from, (size_t)len);
    }
    return len;
}

static int get(void *b, char *into, int len) {
    L.BIO_clear_flags(b, 0x0f);
    if (!P.in_len) { L.BIO_set_flags(b, 0x01 | 0x08); return -1; }
    // (a datagram's read whole or cut, never in two)
    size_t n = P.in_len < (size_t)len ? P.in_len : (size_t)len;
    memcpy(into, P.in, n);
    P.in_len = 0;
    return (int)n;
}

static long ctrl(void *b, int what, long n, void *at) {
    (void)b, (void)n, (void)at;
    switch (what) {
    case 11: return 1;            // flush
    case 40: case 47: return MTU; // the way's MTU, or a safe one
    case 49: return 28;           // what IP and UDP take of it
    default: return 0;
    }
}

// Whose the certificate is is judged by its fingerprint, once it's here.
static int any(int ok, void *store) { (void)ok, (void)store; return 1; }

static size_t hex(const void *cert, const void *with, char *into, size_t len) {
    unsigned char sum[64];
    unsigned int n = 0;
    if (!with || !L.X509_digest(cert, with, sum, &n) || n * 3 > len) return 0;
    for (unsigned i = 0; i < n; i++) snprintf(into + i * 3, 4, i + 1 < n ? "%02X:" : "%02X", sum[i]);
    return n * 3 - 1;
}

// This peer's own certificate made, for this call alone: its SHA-256 as SDP has it.
int32_t host_peer_open(uint8_t *print, size_t len) {
    if (load()) return -1;
    void *key = NULL, *make = L.EVP_PKEY_CTX_new_id(408 /* EC */, NULL);
    // (P-256, said by its name)
    if (!make || L.EVP_PKEY_keygen_init(make) <= 0 || L.EVP_PKEY_CTX_ctrl(make, 408, 2 | 4, 0x1001, 415, NULL) <= 0 ||
        L.EVP_PKEY_CTX_ctrl(make, 408, 2 | 4, 0x1002, 1, NULL) <= 0 || L.EVP_PKEY_keygen(make, &key) <= 0) return fail("no key could be made");
    void *c = P.cert = L.X509_new();
    if (!c || !L.X509_set_version(c, 2) || !L.ASN1_INTEGER_set(L.X509_get_serialNumber(c), 1) || !L.X509_gmtime_adj(L.X509_getm_notBefore(c), -86400) ||
        !L.X509_gmtime_adj(L.X509_getm_notAfter(c), 86400 * 30L) || !L.X509_set_pubkey(c, key) ||
        !L.X509_NAME_add_entry_by_txt(L.X509_get_subject_name(c), "CN", 0x1001 /* ASCII */, (const unsigned char *)"WebRTC", -1, -1, 0) ||
        !L.X509_set_issuer_name(c, L.X509_get_subject_name(c)) || !L.X509_sign(c, key, L.EVP_sha256())) return fail("no certificate could be made");
    P.ctx = L.SSL_CTX_new(L.DTLS_method());
    if (!P.ctx || !L.SSL_CTX_ctrl(P.ctx, 123, 0xfefd, NULL) /* DTLS 1.2 at least */ || L.SSL_CTX_use_certificate(P.ctx, c) != 1 || L.SSL_CTX_use_PrivateKey(P.ctx, key) != 1 ||
        L.SSL_CTX_set_tlsext_use_srtp(P.ctx, "SRTP_AES128_CM_SHA1_80")) return fail("DTLS couldn't be set up");
    L.SSL_CTX_set_verify(P.ctx, 1 | 2, any);
    char text[200];
    size_t n = hex(c, L.EVP_sha256(), text, sizeof text);
    if (!n || n > len) return fail("no fingerprint could be made");
    memcpy(print, text, n);
    return (int32_t)n;
}

// The handshake begun, by us or waited for, with whoever has the certificate of this fingerprint (`digest`: "sha-256").
int32_t host_peer_begin(uint32_t first, const char *digest, size_t digest_len, const char *proof, size_t proof_len) {
    if (!P.ctx || P.ssl) return fail("the call has begun already");
    // (libssl's names have no dash)
    size_t n = 0;
    for (size_t i = 0; i < digest_len && n + 1 < sizeof P.digest; i++) if (digest[i] != '-') P.digest[n++] = digest[i];
    if (strcasecmp(P.digest, "sha256") && strcasecmp(P.digest, "sha384") && strcasecmp(P.digest, "sha512")) return fail("the answer's fingerprint isn't of a kind that's trusted");
    if (!proof_len || proof_len >= sizeof P.proof) return fail("the answer has no fingerprint");
    memcpy(P.proof, proof, proof_len);
    void *way = L.BIO_meth_new(100 | 0x400, "call");
    if (!way || !L.BIO_meth_set_write(way, put) || !L.BIO_meth_set_read(way, get) || !L.BIO_meth_set_ctrl(way, ctrl)) return fail("DTLS couldn't be set up");
    void *b = L.BIO_new(way);
    P.ssl = L.SSL_new(P.ctx);
    if (!b || !P.ssl) return fail("DTLS couldn't be set up");
    L.BIO_set_init(b, 1);
    L.SSL_set_bio(P.ssl, b, b);
    L.SSL_ctrl(P.ssl, 17, MTU, NULL);
    P.leads = first;
    if (first) L.SSL_set_connect_state(P.ssl); else L.SSL_set_accept_state(P.ssl);
    return 0;
}

int32_t host_peer_state(void) { return P.state; }

// The sound's keys, of the handshake (RFC 5764): who began it has the first of each pair. AES-128 and HMAC-SHA1-80, what was agreed on.
static int sound(void) {
    enum { KEY = 16, SALT = 14, BOTH = 2 * (KEY + SALT) };
    static const char label[] = "EXTRACTOR-dtls_srtp";
    unsigned char all[BOTH], one[2][KEY + SALT];
    if (L.SSL_export_keying_material(P.ssl, all, BOTH, label, sizeof label - 1, NULL, 0, 0) != 1) return fail("the sound has no keys");
    for (int i = 0; i < 2; i++) memcpy(one[i], all + i * KEY, KEY), memcpy(one[i] + KEY, all + 2 * KEY + i * SALT, SALT);
    int bad = srtp_init();
    for (int i = 0; i < 2 && !bad; i++) {
        bool mine = i == (P.leads ? 0 : 1);
        srtp_policy_t p = { .ssrc.type = mine ? ssrc_any_outbound : ssrc_any_inbound, .key = one[i], .window_size = 1024 };
        srtp_crypto_policy_set_aes_cm_128_hmac_sha1_80(&p.rtp);
        srtp_crypto_policy_set_aes_cm_128_hmac_sha1_80(&p.rtcp);
        bad = srtp_create(mine ? &P.ours : &P.theirs, &p);
    }
    for (volatile unsigned char *b = all, *e = b + sizeof all; b < e; b++) *b = 0;
    for (volatile unsigned char *b = one[0], *e = b + sizeof one; b < e; b++) *b = 0;
    return bad ? fail("the sound couldn't be sealed") : 0;
}

// A packet of sound (RTP, `len` of what's in `packet`) sealed where it is, which has room for the seal: its length then, or below 0.
int32_t host_peer_seal(uint8_t *packet, size_t room, uint32_t len) {
    int n = (int)len;
    if (!P.ours || len < 12 || room < (size_t)len + SRTP_MAX_TRAILER_LEN || srtp_protect(P.ours, packet, &n)) return -1;
    return n;
}
// One that came opened where it is: its length, or below 0 if it isn't theirs or came before.
int32_t host_peer_unseal(uint8_t *packet, size_t len) {
    int n = (int)len;
    if (!P.theirs || len < 12 || len > PACKET * 4 || srtp_unprotect(P.theirs, packet, &n)) return -1;
    return n;
}

// The handshake taken further, with what came (or nothing): its state.
int32_t host_peer_step(const uint8_t *from, size_t len) {
    if (!P.ssl || P.state) return P.state;
    P.in = from, P.in_len = len;
    // (what was sent and never answered is sent again when its time's come)
    if (!len) L.SSL_ctrl(P.ssl, 74, 0, NULL);
    L.ERR_clear_error();
    int r = L.SSL_do_handshake(P.ssl);
    P.in_len = 0;
    if (r != 1) {
        int e = L.SSL_get_error(P.ssl, r);
        return e == 2 || e == 3 ? 0 : fail("the secure connection failed");
    }
    char theirs[200];
    void *cert = L.peer_certificate(P.ssl);
    if (!cert || !hex(cert, L.EVP_get_digestbyname(P.digest), theirs, sizeof theirs) || strcasecmp(theirs, P.proof)) return fail("the other end isn't the one that answered");
    if (!L.SSL_get_selected_srtp_profile(P.ssl)) return fail("the other end has no sound we can open");
    if (sound()) return -1;
    return P.state = 1;
}

// What came opened: its length, 0 for nothing (`host_peer_step` says whether it's over).
int32_t host_peer_open_data(const uint8_t *from, size_t len, uint8_t *into, size_t room) {
    if (P.state != 1) return 0;
    P.in = from, P.in_len = len;
    L.ERR_clear_error();
    int n = L.SSL_read(P.ssl, into, (int)room);
    P.in_len = 0;
    if (n > 0) return n;
    int e = L.SSL_get_error(P.ssl, n);
    if (e == 6) P.state = 2;
    else if (e != 2 && e != 3) { fail("the secure connection failed"); }
    return 0;
}

int32_t host_peer_send_data(const uint8_t *from, size_t len) { return P.state == 1 && L.SSL_write(P.ssl, from, (int)len) == (int)len ? 0 : -1; }

// The other end told it's over.
void host_peer_shut(void) { if (P.state == 1) { L.SSL_shutdown(P.ssl); P.state = 2; } }

// The next datagram DTLS has to send, 0 for none.
int32_t host_peer_next(uint8_t *into, size_t len) {
    if (!P.waiting) return 0;
    struct packet *p = &P.out[P.first];
    P.first = (P.first + 1) % QUEUED, P.waiting--;
    if (p->len > len) return 0;
    memcpy(into, p->bytes, p->len);
    return p->len;
}

// STUN's proof of who sent it: HMAC-SHA1.
int32_t host_peer_hmac(const uint8_t *key, size_t key_len, const uint8_t *of, size_t len, uint8_t *into, size_t room) {
    unsigned int n = 0;
    return room >= 20 && L.HMAC && L.HMAC(L.EVP_sha1(), key, (int)key_len, of, len, into, &n) && n == 20 ? 0 : -1;
}

static socklen_t address(const char *ip, size_t ip_len, uint32_t port, struct sockaddr_storage *a) {
    char text[INET6_ADDRSTRLEN];
    memset(a, 0, sizeof *a);
    if (ip_len >= sizeof text || port > 65535) return 0;
    memcpy(text, ip, ip_len);
    text[ip_len] = 0;
    struct sockaddr_in *four = (void *)a;
    struct sockaddr_in6 *six = (void *)a;
    if (inet_pton(AF_INET, text, &four->sin_addr) == 1) { four->sin_family = AF_INET, four->sin_port = htons((uint16_t)port); return sizeof *four; }
    if (inet_pton(AF_INET6, text, &six->sin6_addr) == 1) { six->sin6_family = AF_INET6, six->sin6_port = htons((uint16_t)port); return sizeof *six; }
    return 0;
}

// A UDP socket on one of this machine's addresses, on a port of the system's choosing: its number here, and that port.
int32_t host_peer_bind(const char *ip, size_t ip_len, uint32_t *port) {
    struct sockaddr_storage a;
    socklen_t len = address(ip, ip_len, 0, &a);
    if (!len || P.bound == SOCKETS) return -EINVAL;
    int fd = socket(a.ss_family, SOCK_DGRAM, 0);
    if (fd < 0) return -errno;
    fcntl(fd, F_SETFD, FD_CLOEXEC);
    fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK);
    if (bind(fd, (void *)&a, len) || getsockname(fd, (void *)&a, &len)) { int e = errno; close(fd); return -e; }
    *port = ntohs(a.ss_family == AF_INET ? ((struct sockaddr_in *)&a)->sin_port : ((struct sockaddr_in6 *)&a)->sin6_port);
    P.socks[P.bound] = fd;
    return P.bound++;
}

int32_t host_peer_to(uint32_t sock, const char *ip, size_t ip_len, uint32_t port, const uint8_t *from, size_t len) {
    struct sockaddr_storage a;
    socklen_t at = address(ip, ip_len, port, &a);
    if (!at || sock >= (uint32_t)P.bound) return -EINVAL;
    return sendto(P.socks[sock], from, len, 0, (void *)&a, at) < 0 ? -errno : 0;
}

// The next datagram of a socket, and whom it's from: its length, 0 for none.
int32_t host_peer_from(uint32_t sock, uint8_t *into, size_t len, uint8_t *ip, size_t ip_room, uint32_t *port) {
    struct sockaddr_storage a;
    socklen_t at = sizeof a;
    if (sock >= (uint32_t)P.bound || ip_room < INET6_ADDRSTRLEN) return 0;
    ssize_t n = recvfrom(P.socks[sock], into, len, 0, (void *)&a, &at);
    if (n <= 0) return 0;
    int four = a.ss_family == AF_INET;
    memset(ip, 0, ip_room);
    inet_ntop(a.ss_family, four ? (void *)&((struct sockaddr_in *)&a)->sin_addr : (void *)&((struct sockaddr_in6 *)&a)->sin6_addr, (char *)ip, (socklen_t)ip_room);
    *port = ntohs(four ? ((struct sockaddr_in *)&a)->sin_port : ((struct sockaddr_in6 *)&a)->sin6_port);
    return (int32_t)n;
}

// Waits so long for what's said to this process (1) or a socket (2, 4, 8…).
uint32_t host_peer_wait(int32_t ms) {
    struct pollfd f[SOCKETS + 1] = {{.fd = 0, .events = POLLIN}};
    for (int i = 0; i < P.bound; i++) f[i + 1] = (struct pollfd){.fd = P.socks[i], .events = POLLIN};
    if (poll(f, (nfds_t)P.bound + 1, ms) <= 0) return 0;
    uint32_t got = 0;
    for (int i = 0; i <= P.bound; i++) if (f[i].revents) got |= 1u << i;
    return got;
}
