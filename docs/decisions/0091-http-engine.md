# 0091: Our own HTTP engine over `hyper`

**Context.** A request may have to leave from a saved host, through a stream that SSH opens. The interface shows how long each
step took and the certificate of the server, and a certificate can be approved by its fingerprint. `reqwest`, which the sync
uses, accepts neither a stream nor a verifier for one address, and hides the steps.

**Decision.** `crates/http` uses `hyper` for HTTP/1.1 and HTTP/2, and `rustls` with `ring` for TLS, over a stream that it
opens directly, through a proxy or through `SshChannels`. Redirects, cookies, decompression, the authentication schemes and
OAuth 2.0 are ours. WebSocket uses the frames of `tokio-tungstenite`, and gRPC uses `prost-reflect` with `protox`, which
compiles `.proto` files without `protoc`.

- Certificates are always verified. One that fails can only be approved by its fingerprint, for one address. A collection that
  asks for no verification gets that same flow.
- On a redirect to another origin, authentication, cookies and any header with a known secret stay behind. The exchange of
  an OAuth token follows no redirect.
- Through a host, the name is resolved on the server, and TLS still checks the original name.

**Consequences.** What a library would give has to be written and tested here. JSONPath and XPath are ours as well, to keep
the text of numbers and the order of keys. TLS sessions are not resumed, because a resumed one would skip the check of the
approved certificate.
