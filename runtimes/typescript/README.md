# @colliery-io/gna-runtime

The runtime of the TypeScript SDKs that [Gná](https://github.com/colliery-io/gna) generates. It holds one WebSocket connection with the global `WebSocket` (Node 22+ and browsers) and keeps it up: reconnect with backoff and jitter, an idle timeout, and auth on each handshake. Where there is no global, such as on Node 20, give a constructor in `Config.webSocket` (for example from the `ws` package).

It is not published: gna copies this source into each generated package as `src/runtime.ts` (GNA-A-0004). The examples import it by its package name; in a generated SDK, import from the SDK.

```ts
import { WebSocket } from "ws";
import { Client } from "@colliery-io/gna-runtime";

const client = await Client.connect({ url: "wss://example.test/ws", webSocket: WebSocket });
```

With `ws`, the runtime also uses the handshake status (a 4xx gives `RefusedError`, counted by `maxRefusals`), the response headers (`handshake.headers`), and pings (`heartbeat: { interval, timeout }`). The standard WebSocket API gives none of these.

Auth: `query` and `protocols` work everywhere. `headers` work in Node only: browsers cannot set handshake headers.

Licence: Apache-2.0.
