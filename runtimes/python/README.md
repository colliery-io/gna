# gna-runtime

The runtime of the Python SDKs that [Gná](https://github.com/colliery-io/gna) generates. It holds one WebSocket connection and keeps it up: reconnect with backoff and jitter, a heartbeat, and auth on each handshake. The generated SDK gives it the message types.

It is not published: gna copies this source into each generated package as `<package>/_runtime` (GNA-A-0004).

Licence: Apache-2.0.
