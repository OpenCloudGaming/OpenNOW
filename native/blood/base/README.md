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
| `cbc::Encryptor`, `Decryptor` with PKCS#7 | `aes_cbc_encrypt`, `aes_cbc_decrypt` |
| `BigUint::modpow` on secrets | `mod_exp(base, exponent, modulus)`, as long as the modulus |
| `p256` ECDH | `p256_generate`, `p256_public`, `p256_ecdh` |
| `ed25519_dalek` `verify_strict`, `sign` | `ed25519_verify_strict`, `ed25519_sign`, `ed25519_public` |
| `subtle::ConstantTimeEq` | `constant_time_eq` |

`Hasher`, `Hmac`, `AesGcm`, `AesCtr` and `AesBlock` hold OpenSSL memory, so they are linear: finish or
release each one. Input and output buffers must be different; OpenSSL's in-place mode has no safe
spelling in Blood.

## base.http

A blocking HTTP/1.1 client that behaves as the Rust core's reqwest does. `base.net.Online` is what its
functions need, plus `std.sys.Env` for `Client.new`. Provide `base.net.Live` in a test.

```blood
let c = base.http.Client.new(base.http.Options { timeout: .Some(std.time.seconds(20)) })?
defer base.http.Client.release(move c)
let r = base.http.Request.post("https://example.com/v1")
r.json("{}")
let response = c.send(r)?
let status = response.status
let body = base.http.Response.bytes(move response)?
```

| Rust | Blood |
|---|---|
| `Client::builder()` and its setters | `Client.new(Options { .. })`, with reqwest's defaults |
| a resolver with its own limit | `lookup_timeout`, within `connect_timeout` |
| `.resolve_to_addrs(host, &addresses)` | `addresses: [(host, addresses)]` |
| `client.clone()` | `c.share()`; release every handle |
| `.no_proxy()`, `.proxy(Proxy::all(url))` | `proxy: .Direct`, `proxy: .All(url)` |
| `redirect::Policy::none()`, `limited(n)` | `redirects: 0`, `redirects: n` |
| `redirect::Policy::custom` | `c.send_checked(request, { next, hops => .Some("why not") }, cancelled)` |
| `.header`, `.headers` | `r.header` adds, `r.set_header` replaces |
| `.query`, `.json`, `.form`, `.multipart`, `.body`, `.timeout` | the same names on `Request`; JSON as text |
| `.send()` | `c.send(r)`, or `c.send_until(r, cancelled)` to stop early |
| `.bytes()`, `.text()` | `Response.bytes(move r)`, `Response.text(move r)` |
| `.take(limit + 1).read_to_end()` | `Response.bytes_within(move r, limit)` |
| `io::Read` on a response | `r.read(mut out, max, cancelled)`, 0 at the end |
| hyper's `HttpInfo` | `r.connection()`: the peer (the proxy, if any) and our port |
| `error.without_url()` as text, `transport_failure` | `e.message()`, `e.failed_step()` |

An HTTP error status is a response, not a failure. A timeout covers getting the headers and then, anew,
each read of the body, as reqwest's blocking client does.

`python3 base/parity/compare.py` compares the requests and results of both clients; see the file.

## base.net and base.tls

`base.net.Stream` is a TCP connection, plain or TLS, on which every wait has a `Deadline` and a cancel
check. That includes DNS: `base.net.resolve` leaves a stuck lookup behind on its own thread. A program's root
provides `{ std.sys.Host, base.net.WithHost }`; a test provides `base.net.Live`. Use these bundles, not
their members one by one, so that a new member breaks nothing. To replace one member, nest a second
`provide`: `provide { base.net.Live } { provide { MyDns } { .. } }`.

`base.tls.Conn` is the TLS part without a socket, for a caller with its own transport.

## base.ws

A `ws` and `wss` client that matches `tungstenite` 0.28, including its error names, limits and closing rules.

| Rust | Blood |
| --- | --- |
| `tungstenite::client_tls_with_config` | `Socket.connect(url, Options { .. }, tls, deadline, cancelled)` |
| `WebSocketConfig::max_message_size`, `max_write_buffer_size` | `Options.max_message`, `Options.max_queue` |
| `socket.read()` on a non-blocking socket | `socket.read(deadline, cancelled)`; `Net(.TimedOut)` replaces `WouldBlock` |
| `socket.write` then `flush` | `socket.send(message)`, then `flush_now()` while it returns false |
| `socket.close(frame)` | `socket.close(frame)`, then `read` until `ConnectionClosed` |
| dropping the socket | `Socket.release(move socket)`, always needed |

Pings are answered for you. A partly received message survives a timed-out read.

## base.fixture

A scripted local HTTP or HTTPS server for tests, in place of the Rust tests' `TcpListener` threads:

```blood
let s = base.fixture.Server.new()?
defer base.fixture.Server.release(move s)
scope {
    let server = fork { s.answer(1) { request => base.fixture.response(200, "", "ok") } }
    let result = try call_the_code_under_test(s.url())
    let requests = std.tasks.Task.join_ok(move server)
}
```

It serves one connection at a time, so answer with `connection: close` before a second client connects.
To lend your own type to a `fork`, leave `linear` off the struct when one of its fields is linear already.
