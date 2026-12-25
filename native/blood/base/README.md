# base

What the other packages share: OpenSSL 3, HTTP and WebSocket.

## base.crypto

Every function needs `base.crypto.Native`. Write `needs { base.crypto.Native }` on callers and provide it
once at the root: `provide { base.crypto.Native } { .. }`. It works from any thread.

| Rust | Blood |
|---|---|
| `rand::rng().fill_bytes`, `getrandom::fill` | `random(mut out)`, `random_bytes(n)`, `random_u64()` |
| `Sha256::digest`, `Sha1`, `md5` | `sha256(data)`, `sha256_hex(data)`, `sha1`, `sha512`, `md5` |
| `Sha256::new` / `update` / `finalize` | `Hasher.new(.Sha256)` / `update` / `Hasher.finish(move h)` |
| `Hmac<Sha1>` | `hmac(.Sha1, key, data)`, or `Hmac` to reuse a key |
| `Hkdf`, `scrypt` | `hkdf`, `hkdf_extract`, `hkdf_expand`, `scrypt` |
| `Aes128Gcm`, `Aes256Gcm` | `AesGcm` (the key's length picks the cipher) |
| AES-CTR, one AES block | `AesCtr`, `AesBlock` |
| `p256` ECDH | `p256_generate`, `p256_public`, `p256_ecdh` |
| `ed25519_dalek` `verify_strict`, `sign` | `ed25519_verify_strict`, `ed25519_sign`, `ed25519_public` |
| `subtle::ConstantTimeEq` | `constant_time_eq` |

`Hasher`, `Hmac`, `AesGcm`, `AesCtr` and `AesBlock` hold OpenSSL memory, so they are linear: finish or
release each one. Input and output buffers must be different; OpenSSL's in-place mode has no safe
spelling in Blood.
