# @colliery-io/gna-runtime

The runtime of the TypeScript SDKs that [Gná](https://github.com/colliery-io/gna) generates. It holds one WebSocket connection with the global `WebSocket` (Node 22+ and browsers) and keeps it up: reconnect with backoff and jitter, an idle timeout, and auth on each handshake.

Auth: `query` and `protocols` work everywhere. `headers` work in Node only: browsers cannot set handshake headers.

Licence: Apache-2.0.
