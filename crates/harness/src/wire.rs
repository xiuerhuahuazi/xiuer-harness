use crate::Fault;
use serde::{
    Deserialize, Deserializer,
    de::{self, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::{
    fmt,
    io::{BufRead, Read},
    sync::LazyLock,
};

pub const LIMIT: usize = 2 * 1024 * 1024;

static SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema =
        serde_json::from_str(include_str!("../../../contracts/bridge.v1.schema.json")).unwrap();
    jsonschema::validator_for(&schema).unwrap()
});

pub fn read_line(reader: &mut impl BufRead) -> Result<Vec<u8>, Fault> {
    let mut line = Vec::new();
    reader
        .take((LIMIT + 2) as u64)
        .read_until(b'\n', &mut line)
        .map_err(|_| Fault::WorkerLost)?;
    if line.is_empty() {
        return Err(Fault::WorkerLost);
    }
    if line.pop() != Some(b'\n') {
        return Err(if line.len() >= LIMIT {
            Fault::TooLarge
        } else {
            Fault::Protocol
        });
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line.len() > LIMIT {
        return Err(Fault::TooLarge);
    }
    Ok(line)
}

pub fn decode(line: &[u8]) -> Result<Value, Fault> {
    let Strict(frame) = serde_json::from_slice(line).map_err(|_| Fault::Protocol)?;
    if frame["v"] != 1 {
        return Err(Fault::UnsupportedVersion);
    }
    if frame["from"] != "pi" || !SCHEMA.is_valid(&frame) {
        return Err(Fault::Protocol);
    }
    Ok(frame)
}

// serde_json::Value normally overwrites duplicate keys before Schema can see them.
struct Strict(Value);
struct StrictVisitor;
impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor).map(Strict)
    }
}

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a v1 JSON value")
    }
    fn visit_bool<E>(self, x: bool) -> Result<Value, E> {
        Ok(x.into())
    }
    fn visit_i64<E>(self, x: i64) -> Result<Value, E> {
        Ok(x.into())
    }
    fn visit_u64<E>(self, x: u64) -> Result<Value, E> {
        Ok(x.into())
    }
    fn visit_str<E>(self, x: &str) -> Result<Value, E> {
        Ok(x.into())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(v)) = seq.next_element()? {
            items.push(v);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut fields = Map::new();
        while let Some(k) = map.next_key::<String>()? {
            if fields.contains_key(&k) {
                return Err(de::Error::custom("duplicate key"));
            }
            let Strict(v) = map.next_value()?;
            fields.insert(k, v);
        }
        Ok(Value::Object(fields))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_limits_bytes_and_never_splits_unicode_separators() {
        let mut lines = "one\u{2028}two\r\nnext\n".as_bytes();
        assert_eq!(read_line(&mut lines).unwrap(), "one\u{2028}two".as_bytes());
        assert_eq!(read_line(&mut lines).unwrap(), b"next");
        let mut huge = vec![b'x'; LIMIT * 2];
        let mut input = huge.as_slice();
        assert_eq!(read_line(&mut input), Err(Fault::TooLarge));
        assert_eq!(input.len(), LIMIT - 2);
        huge[LIMIT..LIMIT + 2].copy_from_slice(b"\r\n");
        assert_eq!(read_line(&mut huge.as_slice()).unwrap().len(), LIMIT);
        assert_eq!(read_line(&mut &b"{}"[..]), Err(Fault::Protocol));
    }

    #[test]
    fn strict_json_rejects_duplicate_keys_even_inside_arrays() {
        assert!(serde_json::from_str::<Strict>(r#"[{"a":1,"\u0061":2}]"#).is_err());
        assert!(serde_json::from_slice::<Strict>(b"\xef\xbb\xbf{}").is_err());
        assert!(serde_json::from_slice::<Strict>(b"\"\xff\"").is_err());
    }
}
