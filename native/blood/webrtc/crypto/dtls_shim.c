/* DTLS 1.2 over memory buffers. OpenSSL reports through macros, callbacks and out-pointers that
 * Blood cannot name, so this file turns them into plain calls. It holds no policy. */
#include <openssl/bio.h>
#include <openssl/ec.h>
#include <openssl/err.h>
#include <openssl/evp.h>
#include <openssl/rand.h>
#include <openssl/srtp.h>
#include <openssl/ssl.h>
#include <openssl/x509.h>
#include <stdint.h>
#include <string.h>
#include <time.h>
#ifdef _WIN32
#include <winsock2.h>
#else
#include <sys/time.h>
#endif

typedef struct {
    SSL_CTX *ctx;
    SSL *ssl;
    BIO *in;
    BIO *out;
} opennow_dtls;

/* WebRTC certificates are self-signed. The caller compares the fingerprint with the SDP. */
static int accept_certificate(X509_STORE_CTX *store, void *arg) {
    (void)store;
    (void)arg;
    return 1;
}

static int use_new_certificate(SSL_CTX *ctx, uint8_t fingerprint[32]) {
    EVP_PKEY *key = NULL;
    X509 *cert = NULL;
    uint8_t serial[16];
    unsigned int len = 0;
    int ok = 0;
    EVP_PKEY_CTX *gen = EVP_PKEY_CTX_new_id(EVP_PKEY_EC, NULL);
    if (!gen || EVP_PKEY_keygen_init(gen) != 1 ||
        EVP_PKEY_CTX_set_ec_paramgen_curve_nid(gen, NID_X9_62_prime256v1) != 1 ||
        EVP_PKEY_CTX_set_ec_param_enc(gen, OPENSSL_EC_NAMED_CURVE) != 1 ||
        EVP_PKEY_keygen(gen, &key) != 1)
        goto done;
    cert = X509_new();
    if (!cert || RAND_bytes(serial, sizeof serial) != 1) goto done;
    serial[0] &= 0x7f;
    BIGNUM *number = BN_bin2bn(serial, sizeof serial, NULL);
    if (!number) goto done;
    ASN1_INTEGER *set = BN_to_ASN1_INTEGER(number, X509_get_serialNumber(cert));
    BN_free(number);
    if (!set) goto done;
    X509_NAME *name = X509_get_subject_name(cert);
    if (X509_set_version(cert, X509_VERSION_3) != 1 ||
        !X509_gmtime_adj(X509_getm_notBefore(cert), 0) ||
        !X509_gmtime_adj(X509_getm_notAfter(cert), 365L * 24 * 3600) ||
        X509_NAME_add_entry_by_txt(name, "O", MBSTRING_UTF8, (const uint8_t *)"DTLS", -1, -1, 0) != 1 ||
        X509_NAME_add_entry_by_txt(name, "CN", MBSTRING_UTF8, (const uint8_t *)"DTLS Peer", -1, -1, 0) != 1 ||
        X509_set_issuer_name(cert, name) != 1 || X509_set_pubkey(cert, key) != 1 ||
        X509_sign(cert, key, EVP_sha256()) == 0 ||
        X509_digest(cert, EVP_sha256(), fingerprint, &len) != 1 || len != 32)
        goto done;
    ok = SSL_CTX_use_certificate(ctx, cert) == 1 && SSL_CTX_use_PrivateKey(ctx, key) == 1;
done:
    X509_free(cert);
    EVP_PKEY_free(key);
    EVP_PKEY_CTX_free(gen);
    return ok;
}

void opennow_dtls_free(opennow_dtls *d) {
    if (!d) return;
    SSL_free(d->ssl);
    SSL_CTX_free(d->ctx);
    OPENSSL_free(d);
}

opennow_dtls *opennow_dtls_new(uint32_t mtu, uint8_t *fingerprint) {
    ERR_clear_error();
    opennow_dtls *d = OPENSSL_zalloc(sizeof *d);
    if (!d) return NULL;
    d->ctx = SSL_CTX_new(DTLS_method());
    if (!d->ctx || SSL_CTX_set_min_proto_version(d->ctx, DTLS1_2_VERSION) != 1 ||
        SSL_CTX_set_max_proto_version(d->ctx, DTLS1_2_VERSION) != 1 ||
        SSL_CTX_set_cipher_list(d->ctx, "ECDHE-ECDSA-AES128-GCM-SHA256:ECDHE-ECDSA-AES256-GCM-SHA384:"
                                        "ECDHE-ECDSA-CHACHA20-POLY1305") != 1 ||
        SSL_CTX_set1_groups_list(d->ctx, "X25519:P-256:P-384") != 1 ||
        !use_new_certificate(d->ctx, fingerprint))
        goto fail;
    SSL_CTX_set_options(d->ctx, SSL_OP_NO_QUERY_MTU | SSL_OP_NO_RENEGOTIATION | SSL_OP_NO_TICKET);
    SSL_CTX_set_session_cache_mode(d->ctx, SSL_SESS_CACHE_OFF);
    SSL_CTX_set_read_ahead(d->ctx, 1);
    SSL_CTX_set_verify(d->ctx, SSL_VERIFY_PEER | SSL_VERIFY_FAIL_IF_NO_PEER_CERT, NULL);
    SSL_CTX_set_cert_verify_callback(d->ctx, accept_certificate, NULL);
    d->ssl = SSL_new(d->ctx);
    if (!d->ssl) goto fail;
    d->in = BIO_new(BIO_s_mem());
    d->out = BIO_new(BIO_s_mem());
    if (!d->in || !d->out) {
        BIO_free(d->in);
        BIO_free(d->out);
        goto fail;
    }
    BIO_set_mem_eof_return(d->in, -1);
    BIO_set_mem_eof_return(d->out, -1);
    SSL_set_bio(d->ssl, d->in, d->out);
    SSL_set_mtu(d->ssl, mtu);
    return d;
fail:
    opennow_dtls_free(d);
    return NULL;
}

/* `profiles` is in order of preference. */
int32_t opennow_dtls_start(opennow_dtls *d, int32_t active, const char *profiles) {
    ERR_clear_error();
    if (active) SSL_set_connect_state(d->ssl);
    else SSL_set_accept_state(d->ssl);
    /* Returns 0 on success. */
    return SSL_set_tlsext_use_srtp(d->ssl, profiles) == 0 ? 1 : -1;
}

/* 1 done, 0 needs more input or time, -1 failed, -2 closed by the peer. */
static int32_t outcome(opennow_dtls *d, int result) {
    if (result > 0) return 1;
    switch (SSL_get_error(d->ssl, result)) {
    case SSL_ERROR_WANT_READ:
    case SSL_ERROR_WANT_WRITE: return 0;
    case SSL_ERROR_ZERO_RETURN: return -2;
    default: return -1;
    }
}

int32_t opennow_dtls_handshake(opennow_dtls *d) {
    ERR_clear_error();
    return outcome(d, SSL_do_handshake(d->ssl));
}

int32_t opennow_dtls_has_extended_master_secret(opennow_dtls *d) {
    return SSL_get_extms_support(d->ssl) == 1;
}

/* One datagram. Take everything it holds with opennow_dtls_read before the next one. */
int32_t opennow_dtls_input(opennow_dtls *d, const uint8_t *data, int32_t len) {
    return BIO_write(d->in, data, len) == len ? 1 : -1;
}

/* Bytes read, or as `outcome` where 0 means nothing is left. */
int32_t opennow_dtls_read(opennow_dtls *d, uint8_t *out, int32_t cap) {
    ERR_clear_error();
    int n = SSL_read(d->ssl, out, cap);
    return n > 0 ? n : outcome(d, n);
}

int32_t opennow_dtls_write(opennow_dtls *d, const uint8_t *data, int32_t len) {
    ERR_clear_error();
    return outcome(d, SSL_write(d->ssl, data, len));
}

/* Records written since the last call, without datagram borders. 0 when there are none. */
int32_t opennow_dtls_output(opennow_dtls *d, uint8_t *out, int32_t cap) {
    int n = BIO_read(d->out, out, cap);
    return n > 0 ? n : 0;
}

/* Microseconds until the handshake must be retransmitted, or -1. */
int64_t opennow_dtls_timeout(opennow_dtls *d) {
    struct timeval left;
    if (DTLSv1_get_timeout(d->ssl, &left) != 1) return -1;
    return (int64_t)left.tv_sec * 1000000 + left.tv_usec;
}

/* 1 retransmitted, 0 not due, -1 failed. */
int32_t opennow_dtls_handle_timeout(opennow_dtls *d) {
    ERR_clear_error();
    return (int32_t)DTLSv1_handle_timeout(d->ssl);
}

/* The DTLS-SRTP protection profile number, or 0. */
uint32_t opennow_dtls_srtp_profile(opennow_dtls *d) {
    SRTP_PROTECTION_PROFILE *p = SSL_get_selected_srtp_profile(d->ssl);
    return p ? (uint32_t)p->id : 0;
}

int32_t opennow_dtls_export_srtp(opennow_dtls *d, uint8_t *out, int32_t len) {
    static const char label[] = "EXTRACTOR-dtls_srtp";
    ERR_clear_error();
    return SSL_export_keying_material(d->ssl, out, (size_t)len, label, sizeof label - 1, NULL, 0, 0);
}

int32_t opennow_dtls_peer_fingerprint(opennow_dtls *d, uint8_t *out) {
    unsigned int len = 0;
    X509 *cert = SSL_get1_peer_certificate(d->ssl);
    if (!cert) return 0;
    int ok = X509_digest(cert, EVP_sha256(), out, &len);
    X509_free(cert);
    return ok == 1 && len == 32;
}

int32_t opennow_dtls_shutdown(opennow_dtls *d) {
    ERR_clear_error();
    return SSL_shutdown(d->ssl) >= 0 ? 1 : -1;
}

/* The oldest queued error as text. */
int32_t opennow_dtls_error(uint8_t *out, int32_t cap) {
    unsigned long code = ERR_peek_error();
    ERR_error_string_n(code, (char *)out, (size_t)cap);
    return (int32_t)strlen((char *)out);
}

/* The wall clock in nanoseconds since 1970. */
uint64_t opennow_unix_time_ns(void) {
    struct timespec now;
    timespec_get(&now, TIME_UTC);
    return (uint64_t)now.tv_sec * 1000000000u + (uint64_t)now.tv_nsec;
}
