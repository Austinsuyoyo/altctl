//! Changes one key of a JSON file and keeps every other byte of its values.

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::{RawValue, to_raw_value};
use std::fmt;

struct Entries(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Entries {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Entries, D::Error> {
        struct Rows;
        impl<'de> Visitor<'de> for Rows {
            type Value = Entries;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Entries, M::Error> {
                let mut rows = Vec::new();
                while let Some(row) = map.next_entry()? {
                    rows.push(row);
                }
                Ok(Entries(rows))
            }
        }
        d.deserialize_map(Rows)
    }
}

/// serde_json can quote the value it stopped at, and here that can be a token.
pub fn error(e: &serde_json::Error) -> String {
    format!("unexpected JSON at line {} column {}", e.line(), e.column())
}

pub fn set(text: &[u8], key: &str, value: &impl serde::Serialize) -> Result<Vec<u8>, String> {
    let mut rows = serde_json::from_slice::<Entries>(text).map_err(|e| error(&e))?.0;
    let value = to_raw_value(value).map_err(|e| error(&e))?;
    let at = rows.iter().position(|r| r.0 == key).unwrap_or(rows.len());
    rows.retain(|r| r.0 != key);
    rows.insert(at, (key.to_string(), value));
    let (open, between, close) = if text.contains(&b'\n') { ("{\n  ", ",\n  ", "\n}") } else { ("{", ",", "}") };
    let rows: Vec<String> =
        rows.iter().map(|(k, v)| format!("{}:{}{}", serde_json::Value::from(k.as_str()), if open.len() > 1 { " " } else { "" }, v.get())).collect();
    Ok(format!("{open}{}{close}", rows.join(between)).into_bytes())
}
