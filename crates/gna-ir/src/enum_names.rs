//! Names for the values of integer enums that the document does not name
//! (`gna generate --enum-names`).
//!
//! A document gives a schema such as `{type: integer, enum: [0, 1]}` and
//! names its values only in prose, if at all. The user gives the names in a
//! file, by the JSON Pointer of the schema in the document as gna reads it
//! (AsyncAPI 3.x). [`apply`] writes them to the schema as `x-enum-varnames`,
//! so the IR reads them as it reads names that the document gives.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::normalize::Error;

/// Schema pointer (`#/components/schemas/Side`) → value → name.
pub type EnumNames = BTreeMap<String, BTreeMap<i64, String>>;

/// Write each schema's names as `x-enum-varnames`. An error when a pointer
/// leads to no schema, when the schema has no `enum` of integers, or when the
/// names and the values are not the same set.
pub(crate) fn apply(root: &mut Value, names: &EnumNames) -> Result<(), Error> {
    for (pointer, by_value) in names {
        let local = pointer.strip_prefix('#').unwrap_or(pointer);
        let schema = root
            .pointer_mut(local)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| Error::new(local, "--enum-names: no schema here"))?;
        let values = integer_values(schema, local)?;
        let list = names_in_order(&values, by_value, local)?;
        schema.insert("x-enum-varnames".into(), list.into());
    }
    Ok(())
}

/// The values of the schema's `enum` that are not `null`: all integers.
fn integer_values(schema: &Map<String, Value>, pointer: &str) -> Result<Vec<i64>, Error> {
    let values: Vec<&Value> = schema
        .get("enum")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter(|v| !v.is_null()).collect())
        .unwrap_or_default();
    if values.is_empty() {
        return Err(Error::new(
            pointer,
            "--enum-names: the schema has no `enum`",
        ));
    }
    values
        .into_iter()
        .map(|v| {
            v.as_i64().ok_or_else(|| {
                Error::new(
                    pointer,
                    format!("--enum-names: the value {v} is not an integer"),
                )
            })
        })
        .collect()
}

/// A name for each value, in the order of the values.
fn names_in_order(
    values: &[i64],
    by_value: &BTreeMap<i64, String>,
    pointer: &str,
) -> Result<Vec<String>, Error> {
    if let Some(extra) = by_value.keys().find(|v| !values.contains(v)) {
        return Err(Error::new(
            pointer,
            format!("--enum-names: the value {extra} is not in the `enum`"),
        ));
    }
    values
        .iter()
        .map(|v| {
            by_value.get(v).cloned().ok_or_else(|| {
                Error::new(pointer, format!("--enum-names: no name for the value {v}"))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names(pointer: &str, pairs: &[(i64, &str)]) -> EnumNames {
        let by_value = pairs.iter().map(|(v, n)| (*v, (*n).to_owned())).collect();
        BTreeMap::from([(pointer.to_owned(), by_value)])
    }

    fn doc() -> Value {
        json!({ "components": { "schemas": {
            "Side": { "type": "integer", "enum": [1, 0] },
            "Level": { "type": ["integer", "null"], "enum": [1, 2, null] },
            "Word": { "type": "string", "enum": ["a", "b"] },
        }}})
    }

    #[test]
    fn the_names_go_in_the_order_of_the_values() {
        let mut root = doc();
        let given = names("#/components/schemas/Side", &[(0, "Buy"), (1, "Sell")]);
        apply(&mut root, &given).unwrap();
        assert_eq!(
            root.pointer("/components/schemas/Side/x-enum-varnames"),
            Some(&json!(["Sell", "Buy"]))
        );
    }

    #[test]
    fn null_takes_no_name() {
        let mut root = doc();
        let given = names("/components/schemas/Level", &[(1, "Low"), (2, "High")]);
        apply(&mut root, &given).unwrap();
        assert_eq!(
            root.pointer("/components/schemas/Level/x-enum-varnames"),
            Some(&json!(["Low", "High"]))
        );
    }

    #[test]
    fn each_mismatch_is_an_error() {
        let cases = [
            (
                names("#/components/schemas/Nope", &[(0, "A")]),
                "no schema here",
            ),
            (
                names("#/components/schemas/Word", &[(0, "A")]),
                "is not an integer",
            ),
            (
                names("#/components/schemas/Side", &[(0, "Buy")]),
                "no name for the value 1",
            ),
            (
                names(
                    "#/components/schemas/Side",
                    &[(0, "Buy"), (1, "Sell"), (2, "Hold")],
                ),
                "the value 2 is not in the `enum`",
            ),
        ];
        for (given, expected) in cases {
            let error = apply(&mut doc(), &given).unwrap_err();
            assert!(error.message.contains(expected), "{error}");
        }
    }
}
