# Test corpus

The AsyncAPI documents that the tests of Gná use. Each folder has a `SOURCE.md` that gives the source and the licence of its documents.

| Folder | Documents |
|---|---|
| `asyncapi-spec/2.6`, `3.0`, `3.1` | The example documents of the AsyncAPI specification, at the tags v2.6.0 and v3.0.0 and at the 3.1 commit. |
| `asyncapi-rust` | Documents that asyncapi-rust 0.5.0 emits from its examples. |
| `chanx` | The "twin" document: from chanx 0.1.0 (Rust) and from chanx 2.15.1 (Python). |

## Rules

- A document is a file with the extension `.yml`, `.yaml` or `.json`. The tests find each document in this folder. To add a document, put it in a folder with a `SOURCE.md`. You do not change code.
- A document that must fail to load is in `expected-invalid.txt`, with a part of the error it must give. Each other document must load.
- A document that loads but has no IR is in `expected-unsupported.txt`: it uses a feature that Gná does not support yet (for example an Avro payload), or a channel has messages that Gná cannot tell apart.
- Do not edit a copied document. When the source changes, copy it again and update `SOURCE.md`.

## Not included

- `social-media` of the specification examples. It uses references to other files, which the parser does not support yet.
