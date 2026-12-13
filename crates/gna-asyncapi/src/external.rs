//! References to other files (GNA-T-0092): a `$ref` such as
//! `./schemas/order.avsc` or `common.yaml#/components/schemas/Id` is loaded
//! from the document's folder and put in place of the reference, so the rest
//! of Gná sees one document. A reference into a loaded file (`#/...`) is
//! resolved against that file; a reference to a further file is resolved from
//! that file's folder. Remote references (`http://`, `https://`) are not
//! loaded: they stay as they are, and the step that needs the schema says so.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::load::Error;

/// The most files deep a chain of references may go.
const MAX_DEPTH: usize = 32;

/// Put each reference to another file in `value` in place, from `base`.
pub(crate) fn inline_files(value: &mut Value, base: &Path) -> Result<(), Error> {
    inline(value, base, None, &mut Vec::new())
}

/// `root` is the file `value` is in, for `#/...` references; `None` for the
/// document itself (its own references stay for the later steps).
fn inline(
    value: &mut Value,
    base: &Path,
    root: Option<&Value>,
    chain: &mut Vec<String>,
) -> Result<(), Error> {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.get("$ref") {
                let reference = reference.clone();
                if let Some(target) = target(&reference, base, root, chain)? {
                    *value = target;
                    return Ok(());
                }
            }
            for child in map.values_mut() {
                inline(child, base, root, chain)?;
            }
        }
        Value::Array(items) => {
            for child in items {
                inline(child, base, root, chain)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The value a reference stands for, when it is a file to load or (inside
/// a loaded file) a pointer into that file. `None`: leave it as it is.
fn target(
    reference: &str,
    base: &Path,
    root: Option<&Value>,
    chain: &mut Vec<String>,
) -> Result<Option<Value>, Error> {
    if reference.contains("://") {
        return Ok(None);
    }
    let (file, fragment) = match reference.split_once('#') {
        Some((file, fragment)) => (file, Some(fragment)),
        None => (reference, None),
    };
    if file.is_empty() {
        // `#/...`: in the document itself, a later step resolves it; in a
        // loaded file, resolve it against that file.
        let Some(root) = root else {
            return Ok(None);
        };
        let key = format!("{}#{}", base.display(), fragment.unwrap_or(""));
        return enter(chain, &key, reference, |chain| {
            let mut found = pointer(root, fragment.unwrap_or(""), reference)?;
            inline(&mut found, base, Some(root), chain)?;
            Ok(found)
        })
        .map(Some);
    }
    let path: PathBuf = base.join(file);
    let key = format!("{}#{}", path.display(), fragment.unwrap_or(""));
    enter(chain, &key, reference, |chain| {
        let text = std::fs::read_to_string(&path).map_err(|e| Error::Reference {
            reference: reference.to_owned(),
            message: format!("cannot read {}: {e}", path.display()),
        })?;
        let loaded: Value = crate::yaml::from_str(&text).map_err(|e| Error::Reference {
            reference: reference.to_owned(),
            message: format!("{} is not YAML or JSON: {e}", path.display()),
        })?;
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut found = pointer(&loaded, fragment.unwrap_or(""), reference)?;
        inline(&mut found, &folder, Some(&loaded), chain)?;
        Ok(found)
    })
    .map(Some)
}

/// Run `f` with `key` on the chain of references being followed, so a loop
/// or a chain that is too deep stops with an error.
fn enter(
    chain: &mut Vec<String>,
    key: &str,
    reference: &str,
    f: impl FnOnce(&mut Vec<String>) -> Result<Value, Error>,
) -> Result<Value, Error> {
    if chain.iter().any(|k| k == key) {
        return Err(Error::Reference {
            reference: reference.to_owned(),
            message: format!("a reference loop through {key}"),
        });
    }
    if chain.len() >= MAX_DEPTH {
        return Err(Error::Reference {
            reference: reference.to_owned(),
            message: format!("more than {MAX_DEPTH} references deep"),
        });
    }
    chain.push(key.to_owned());
    let result = f(chain);
    chain.pop();
    result
}

/// The value at a JSON pointer (`/a/b`, or empty for the whole value).
fn pointer(value: &Value, fragment: &str, reference: &str) -> Result<Value, Error> {
    if fragment.is_empty() {
        return Ok(value.clone());
    }
    value
        .pointer(fragment)
        .cloned()
        .ok_or_else(|| Error::Reference {
            reference: reference.to_owned(),
            message: format!("no `{fragment}` in the file"),
        })
}
