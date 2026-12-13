# Template contract

Contract version: 8

Each file of a generated package comes from an entry of a template set, one set per language (GNA-A-0004). A **rendered** entry is a [MiniJinja](https://docs.rs/minijinja) template (`*.j2`). A **copied** entry (the runtime) is written as it is. `gna generate --templates <dir>` replaces entries by name, and `gna templates --lang <lang> --out <dir>` writes the built-in set. The README tells how to use them.

This document lists the variables that each rendered entry gets. That list is the contract for override templates.

## Rendering

- The blocks trim their newline (`trim_blocks`) and their leading spaces (`lstrip_blocks`).
- There is no escaping: the output is plain text, whatever the file name.
- The final newline of a template is dropped. End a template with an empty line to end the file with a newline.

## Versioning

Every rendered entry gets `ir_version`, the contract version above. It is the same number as `gna_ir::IR_VERSION`. A template can check it, for example:

```jinja
{% if ir_version != 8 %}{{ raise("written for contract version 8") }}{% endif %}
```

A change that removes or renames a variable, or changes its kind, bumps `IR_VERSION` and this version. A new variable does not. The test `the_template_contract_is_documented` (crates/gna-codegen/tests/template_contract.rs) fails when the list below and the code differ. To make the list again, run the test with `GNA_UPDATE_CONTRACT=1`.

## Variables

A path names a variable: `a.b` is the field `b` of the map `a`, and `a[]` is an item of the list `a`. The kind is the kind of value seen there when the whole corpus is generated. `none` means that the value can be missing. Variants of a union share one path, so some fields are present only for some variants: check them with `is defined` or `is none`.

<!-- contract:begin -->
### Rust

Copied as they are: `runtime/mod.rs`, `runtime/native.rs`, `runtime/browser.rs`.

#### `Cargo.toml.j2`

| Variable | Kind |
|---|---|
| `description` | string |
| `description_lit` | string |
| `extra_dependencies` | string |
| `ir_version` | number |
| `name` | string |
| `name_lit` | string |
| `runtime_dependencies` | string |
| `runtime_sections` | string |
| `types_only` | bool |
| `version` | string |
| `version_lit` | string |

#### `lib.rs.j2`

| Variable | Kind |
|---|---|
| `ir_version` | number |
| `title` | string |
| `types_only` | bool |
| `version` | string |

#### `types.rs.j2`

| Variable | Kind |
|---|---|
| `base64` | bool |
| `ir_version` | number |
| `items` | list |
| `items[]` | map |
| `items[].content` | none, string |
| `items[].doc` | list |
| `items[].doc[]` | string |
| `items[].fields` | list |
| `items[].fields[]` | map |
| `items[].fields[].attrs` | list |
| `items[].fields[].attrs[]` | string |
| `items[].fields[].doc` | list |
| `items[].fields[].doc[]` | string |
| `items[].fields[].name` | string |
| `items[].fields[].ty` | string |
| `items[].kind` | string |
| `items[].name` | string |
| `items[].tag` | none, string |
| `items[].ty` | string |
| `items[].unknown` | string |
| `items[].variants` | list |
| `items[].variants[]` | list, map |
| `items[].variants[].name` | string |
| `items[].variants[].tag` | none, string |
| `items[].variants[].ty` | string |
| `items[].variants[][]` | string |
| `title` | string |
| `version` | string |

#### `client.rs.j2`

| Variable | Kind |
|---|---|
| `auth` | list |
| `auth[]` | map |
| `auth[].doc` | list |
| `auth[].doc[]` | string |
| `auth[].kind` | string |
| `auth[].name` | string |
| `auth[].param` | none, string |
| `auth[].scheme` | string |
| `clients` | list |
| `clients[]` | map |
| `clients[].address` | string |
| `clients[].binary` | string |
| `clients[].binary_patterns` | list |
| `clients[].binary_patterns[]` | string |
| `clients[].channel` | string |
| `clients[].doc` | list |
| `clients[].doc[]` | string |
| `clients[].end_codes` | list |
| `clients[].end_codes[]` | number |
| `clients[].has_inbound` | bool |
| `clients[].has_outbound` | bool |
| `clients[].inbound` | string |
| `clients[].max_message_bytes` | none, number |
| `clients[].name` | string |
| `clients[].outbound` | string |
| `clients[].params` | list |
| `clients[].params[]` | list |
| `clients[].params[][]` | string |
| `clients[].path` | string |
| `clients[].sends` | list |
| `clients[].sends[]` | map |
| `clients[].sends[].method` | string |
| `clients[].sends[].ty` | string |
| `clients[].sends[].variant` | string |
| `clients[].stop_codes` | list |
| `clients[].stop_codes[]` | number |
| `ir_version` | number |
| `servers` | list |
| `servers[]` | list |
| `servers[][]` | string |
| `title` | string |
| `version` | string |

### Python

Copied as they are: `_runtime/__init__.py`, `_runtime/_client.py`.

#### `pyproject.toml.j2`

| Variable | Kind |
|---|---|
| `dependencies` | string |
| `description` | string |
| `description_lit` | string |
| `ir_version` | number |
| `module` | string |
| `name` | string |
| `name_lit` | string |
| `types_only` | bool |
| `version` | string |
| `version_lit` | string |

#### `__init__.py.j2`

| Variable | Kind |
|---|---|
| `ir_version` | number |
| `title` | string |
| `types_only` | bool |
| `version` | string |

#### `types.py.j2`

| Variable | Kind |
|---|---|
| `aliases` | list |
| `aliases[]` | map |
| `aliases[].discriminator` | map, none |
| `aliases[].discriminator.attr_tag` | string |
| `aliases[].discriminator.json_tag` | string |
| `aliases[].discriminator.known` | list |
| `aliases[].discriminator.known[]` | string |
| `aliases[].discriminator.name` | string |
| `aliases[].doc` | none, string |
| `aliases[].name` | string |
| `aliases[].value` | string |
| `base64` | bool |
| `byte_list` | bool |
| `class_names` | list |
| `class_names[]` | string |
| `classes` | list |
| `classes[]` | map |
| `classes[].doc` | none, string |
| `classes[].extra_allow` | bool |
| `classes[].fields` | list |
| `classes[].fields[]` | map |
| `classes[].fields[].annotation` | string |
| `classes[].fields[].default` | none, string |
| `classes[].fields[].doc` | none, string |
| `classes[].fields[].name` | string |
| `classes[].name` | string |
| `ir_version` | number |
| `title` | string |
| `unknown_tag` | string |
| `version` | string |

#### `client.py.j2`

| Variable | Kind |
|---|---|
| `auth` | list |
| `auth[]` | map |
| `auth[].doc` | string |
| `auth[].kind` | string |
| `auth[].name` | string |
| `auth[].param` | none, string |
| `auth[].scheme` | string |
| `clients` | list |
| `clients[]` | map |
| `clients[].address` | string |
| `clients[].binary` | string |
| `clients[].binary_expr` | string |
| `clients[].binary_tag` | none, string |
| `clients[].binary_tags` | list |
| `clients[].binary_tags[]` | string |
| `clients[].channel` | string |
| `clients[].doc` | none, string |
| `clients[].end_codes` | list |
| `clients[].end_codes[]` | number |
| `clients[].inbound` | none, string |
| `clients[].max_message_bytes` | none, number |
| `clients[].name` | string |
| `clients[].outbound` | none, string |
| `clients[].params` | list |
| `clients[].params[]` | list |
| `clients[].params[][]` | string |
| `clients[].path` | string |
| `clients[].sends` | list |
| `clients[].sends[]` | map |
| `clients[].sends[].make` | string |
| `clients[].sends[].method` | string |
| `clients[].sends[].ty` | string |
| `clients[].sends[].variant` | string |
| `clients[].sends[].wrap` | none, string |
| `clients[].snake` | string |
| `clients[].stop_codes` | list |
| `clients[].stop_codes[]` | number |
| `ir_version` | number |
| `servers` | list |
| `servers[]` | list |
| `servers[][]` | string |
| `title` | string |
| `version` | string |

### TypeScript

Copied as they are: `runtime.ts`.

#### `package.json.j2`

| Variable | Kind |
|---|---|
| `description` | string |
| `description_lit` | string |
| `ir_version` | number |
| `name` | string |
| `name_lit` | string |
| `types_only` | bool |
| `version` | string |
| `version_lit` | string |

#### `tsconfig.json.j2`

| Variable | Kind |
|---|---|
| `ir_version` | number |
| `types_only` | bool |

#### `index.ts.j2`

| Variable | Kind |
|---|---|
| `ir_version` | number |
| `title` | string |
| `types_only` | bool |
| `version` | string |

#### `types.ts.j2`

| Variable | Kind |
|---|---|
| `base64` | bool |
| `ir_version` | number |
| `items` | list |
| `items[]` | map |
| `items[].doc` | list |
| `items[].doc[]` | string |
| `items[].fields` | list |
| `items[].fields[]` | map |
| `items[].fields[].doc` | list |
| `items[].fields[].doc[]` | string |
| `items[].fields[].key` | string |
| `items[].fields[].optional` | bool |
| `items[].fields[].ty` | string |
| `items[].index` | bool |
| `items[].kind` | string |
| `items[].members` | list |
| `items[].members[]` | map |
| `items[].members[].nested` | none, string |
| `items[].members[].tag` | none, string |
| `items[].members[].ty` | string |
| `items[].name` | string |
| `items[].tag_key` | none, string |
| `items[].tag_lit` | none, string |
| `items[].ty` | string |
| `items[].unknown` | string |
| `title` | string |
| `version` | string |

#### `client.ts.j2`

| Variable | Kind |
|---|---|
| `auth` | list |
| `auth[]` | map |
| `auth[].doc` | list |
| `auth[].doc[]` | string |
| `auth[].kind` | string |
| `auth[].name` | string |
| `auth[].param` | none, string |
| `auth[].scheme` | string |
| `clients` | list |
| `clients[]` | map |
| `clients[].address` | string |
| `clients[].binary_expr` | string |
| `clients[].channel` | string |
| `clients[].doc` | list |
| `clients[].doc[]` | string |
| `clients[].end_codes` | list |
| `clients[].end_codes[]` | number |
| `clients[].inbound` | none, string |
| `clients[].max_message_bytes` | none, number |
| `clients[].name` | string |
| `clients[].outbound` | none, string |
| `clients[].params` | list |
| `clients[].params[]` | list |
| `clients[].params[][]` | string |
| `clients[].path` | string |
| `clients[].sends` | list |
| `clients[].sends[]` | map |
| `clients[].sends[].make` | string |
| `clients[].sends[].method` | string |
| `clients[].sends[].ty` | string |
| `clients[].sends[].variant` | string |
| `clients[].sends[].wrap` | none, string |
| `clients[].stop_codes` | list |
| `clients[].stop_codes[]` | number |
| `imports` | list |
| `imports[]` | string |
| `ir_version` | number |
| `servers` | list |
| `servers[]` | list |
| `servers[][]` | string |
| `title` | string |
| `version` | string |

<!-- contract:end -->
