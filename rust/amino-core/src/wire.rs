//! A compact binary form of values in the JSON data model, for hosts that pass records to the core without writing
//! JSON text, such as the WebAssembly bindings. A host writes numbers as their bits and strings as their UTF-8
//! bytes, so the core reads them without parsing text.
//!
//! Integers are little-endian. A value is a tag byte and its data: 0 null, 1 false, 2 true, 3 an `i64`, 4 an `f64`
//! as its `u64` bits, 5 a string, a `u32` length and its bytes, 6 a list, a `u32` count and its values, 7 an object,
//! a `u32` count of name and value pairs, each name a `u32` length and its bytes, 8 a value with no form in the JSON
//! data model, and 9 a number as decimal text in JSON's number syntax, a `u32` length and its bytes, read exactly.
//! A string that is not UTF-8 is [`Json::NotScalar`], and a value of tag 8, or of tag 9 that is not a number, is
//! [`Json::Opaque`]: neither conforms to any type (SPEC.md §8.1, §8.2). An object entry whose name is not UTF-8 is
//! left out, since no schema declares such a name.
//!
//! A record in a batch for one engine may also be tag 10, an object given by its declared top-level fields: a `u32`
//! count of pairs, each a `u32` position in the schema's top-level fields and a value. Its other fields are left
//! out, as validation ignores them, and a host that knows the schema saves writing and matching their names.
//! [`Reader::record`] reads such a record into [`Slots`], including, for an object given for a top-level field of a
//! struct type, the values of that struct's fields, matched by name as they are read.

use crate::record::{Json, Number};
use crate::schema::Struct;

/// How deeply values may nest. Hosts write a container nested deeper than 128 levels as tag 8, so they never reach
/// this.
pub const MAX_NESTING: usize = 200;

/// How [`Reader::record`] reads a record of one schema: for each top-level field in schema order, the struct it has
/// as its type, or None.
pub struct Layout<'s> {
    pub nested: Vec<Option<&'s Struct>>,
}

/// What [`Reader::record`] read for one record. The buffers are reused from record to record.
#[derive(Default)]
pub struct Slots {
    /// The value of each top-level field in schema order, `None` where the record does not give it. An object given
    /// for a field of a struct type is an empty `Json::Object` here, and the values of the struct's fields are in
    /// `nested`, from `start` of that field.
    pub top: Vec<Option<Json>>,
    /// The values of the fields of each struct-typed object the record gives, one run per object.
    pub nested: Vec<Option<Json>>,
    /// For each top-level field, where its run in `nested` starts; meaningful only where `top` holds an object.
    pub start: Vec<usize>,
}

/// Reads values in the binary form from a byte slice.
pub struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data }
    }

    /// The bytes not read yet.
    pub fn rest(&self) -> &'a [u8] {
        self.data
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.data.len() < n {
            return Err("malformed value".to_owned());
        }
        let (head, rest) = self.data.split_at(n);
        self.data = rest;
        Ok(head)
    }

    pub fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, String> {
        let b = self.take(8)?;
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(b);
        Ok(u64::from_le_bytes(bytes))
    }

    fn bytes(&mut self) -> Result<&'a [u8], String> {
        let n = self.u32()? as usize;
        self.take(n)
    }

    /// Reads one value.
    pub fn value(&mut self) -> Result<Json, String> {
        let tag = self.take(1)?[0];
        self.value_at(tag, 0)
    }

    /// Reads one record of a batch. Returns the record as a value, or None for tag 10, after putting what it gives
    /// in `slots` as their documentation describes. The entries of an object given for a top-level field of a
    /// struct type that the struct does not declare are read and dropped. A repeated name keeps its last value.
    /// The work and memory are in proportion to the top-level fields and to the fields of the structs given.
    pub fn record(&mut self, layout: &Layout<'_>, slots: &mut Slots) -> Result<Option<Json>, String> {
        let tag = self.take(1)?[0];
        if tag != 10 {
            return self.value_at(tag, 0).map(Some);
        }
        let width = layout.nested.len();
        slots.top.clear();
        slots.top.resize(width, None);
        slots.nested.clear();
        slots.start.resize(width, 0);
        for _ in 0..self.u32()? {
            let index = self.u32()? as usize;
            let nested = *layout.nested.get(index).ok_or("malformed value")?;
            let tag = self.take(1)?[0];
            let value = match nested {
                Some(st) if tag == 7 => {
                    let n = st.fields.len();
                    let start = if matches!(slots.top[index], Some(Json::Object(_))) {
                        let start = slots.start[index];
                        slots.nested[start..start + n].fill(None);
                        start
                    } else {
                        slots.nested.resize(slots.nested.len() + n, None);
                        slots.nested.len() - n
                    };
                    slots.start[index] = start;
                    for _ in 0..self.u32()? {
                        let key = self.bytes()?;
                        let tag = self.take(1)?[0];
                        let value = self.value_at(tag, 1)?;
                        if let Some((j, _)) = std::str::from_utf8(key).ok().and_then(|k| st.field(k)) {
                            slots.nested[start + j] = Some(value);
                        }
                    }
                    Json::Object(Vec::new())
                }
                _ => self.value_at(tag, 0)?,
            };
            slots.top[index] = Some(value);
        }
        Ok(None)
    }

    /// Reads a `u32` count and that many values, such as a batch of records.
    pub fn values(&mut self) -> Result<Vec<Json>, String> {
        let n = self.u32()? as usize;
        let mut out = Vec::with_capacity(n.min(self.data.len()));
        for _ in 0..n {
            out.push(self.value()?);
        }
        Ok(out)
    }

    fn value_at(&mut self, tag: u8, depth: usize) -> Result<Json, String> {
        if depth > MAX_NESTING {
            return Err("a value is nested too deeply".to_owned());
        }
        Ok(match tag {
            0 => Json::Null,
            1 => Json::Bool(false),
            2 => Json::Bool(true),
            3 => Json::int(self.u64()? as i64),
            4 => Json::float(f64::from_bits(self.u64()?)),
            5 => match std::str::from_utf8(self.bytes()?) {
                Ok(s) => Json::Str(s.to_owned()),
                Err(_) => Json::NotScalar,
            },
            6 => {
                let n = self.u32()? as usize;
                let mut items = Vec::with_capacity(n.min(self.data.len()));
                for _ in 0..n {
                    let tag = self.take(1)?[0];
                    items.push(self.value_at(tag, depth + 1)?);
                }
                Json::Array(items)
            }
            7 => {
                let n = self.u32()? as usize;
                let mut entries = Vec::with_capacity(n.min(self.data.len()));
                for _ in 0..n {
                    let key = std::str::from_utf8(self.bytes()?).map(str::to_owned);
                    let tag = self.take(1)?[0];
                    let value = self.value_at(tag, depth + 1)?;
                    if let Ok(key) = key {
                        entries.push((key, value));
                    }
                }
                Json::Object(entries)
            }
            8 => Json::Opaque,
            9 => std::str::from_utf8(self.bytes()?).ok().and_then(decimal).map_or(Json::Opaque, Json::Number),
            _ => return Err("malformed value".to_owned()),
        })
    }
}

/// The exact value of decimal number text in JSON's number syntax (RFC 8259 §6).
pub fn decimal(text: &str) -> Option<Number> {
    let b = text.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let start = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - start
    };
    let lead = i;
    if digits(&mut i) == 0 || (b[lead] == b'0' && i - lead > 1) {
        return None;
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return None;
        }
    }
    if i == b.len() { Number::parse(text) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(bytes: &[u8]) -> Json {
        Reader::new(bytes).value().unwrap()
    }

    #[test]
    fn reads_each_tag() {
        assert_eq!(value(&[0]), Json::Null);
        assert_eq!(value(&[2]), Json::Bool(true));
        let mut int = vec![3];
        int.extend_from_slice(&(-5i64).to_le_bytes());
        assert_eq!(value(&int), Json::int(-5));
        let mut float = vec![4];
        float.extend_from_slice(&2.5f64.to_bits().to_le_bytes());
        assert_eq!(value(&float), Json::float(2.5));
        assert_eq!(value(&[5, 2, 0, 0, 0, b'h', b'i']), Json::Str("hi".into()));
        assert_eq!(value(&[5, 1, 0, 0, 0, 0xff]), Json::NotScalar);
        assert_eq!(value(&[8]), Json::Opaque);
        let mut dec = vec![9, 19, 0, 0, 0];
        dec.extend_from_slice(b"9223372036854775807");
        assert_eq!(value(&dec), Json::int(i64::MAX));
        assert_eq!(value(&[9, 2, 0, 0, 0, b'0', b'1']), Json::Opaque);
        let obj = [7, 2, 0, 0, 0, 1, 0, 0, 0, b'a', 1, 1, 0, 0, 0, 0xff, 2];
        assert_eq!(value(&obj), Json::Object(vec![("a".into(), Json::Bool(false))]));
        assert_eq!(value(&[6, 2, 0, 0, 0, 0, 2]), Json::Array(vec![Json::Null, Json::Bool(true)]));
    }

    fn engine() -> crate::Engine {
        crate::Engine::builder("struct S { a: Int, b: Bool }\ns: S\nx: Bool\nt: S?").build().unwrap()
    }

    #[test]
    fn reads_a_record_by_field_position() {
        let engine = engine();
        let layout = engine.schema().layout();
        let mut slots = Slots::default();
        let data = [10, 2, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0];
        assert_eq!(Reader::new(&data).record(&layout, &mut slots), Ok(None));
        assert_eq!(slots.top, vec![Some(Json::Null), Some(Json::Bool(true)), None]);
        assert!(slots.nested.is_empty());
        assert_eq!(Reader::new(&[0]).record(&layout, &mut slots), Ok(Some(Json::Null)));
        assert!(Reader::new(&[10, 1, 0, 0, 0, 3, 0, 0, 0, 0]).record(&layout, &mut slots).is_err());
        assert!(Reader::new(&[6, 1, 0, 0, 0, 10, 0, 0, 0, 0]).value().is_err());
    }

    #[test]
    fn reads_an_object_for_a_struct_field_into_slots() {
        let engine = engine();
        let layout = engine.schema().layout();
        let mut slots = Slots::default();
        let object = |entries: &[(&[u8], u8)]| {
            let mut out = vec![7];
            out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
            for (key, tag) in entries {
                out.extend_from_slice(&(key.len() as u32).to_le_bytes());
                out.extend_from_slice(key);
                out.push(*tag);
            }
            out
        };
        let mut data = vec![10, 3, 0, 0, 0, 2, 0, 0, 0];
        data.extend(object(&[(b"a", 0)]));
        data.extend_from_slice(&[0, 0, 0, 0]);
        data.extend(object(&[(b"b", 1), (b"x", 2), (b"b", 2), (b"\xff", 0)]));
        data.extend_from_slice(&[0, 0, 0, 0]);
        data.extend(object(&[(b"a", 0)]));
        assert_eq!(Reader::new(&data).record(&layout, &mut slots), Ok(None));
        let marker = Some(Json::Object(Vec::new()));
        assert_eq!(slots.top, vec![marker.clone(), None, marker]);
        assert_eq!(slots.nested, vec![Some(Json::Null), None, Some(Json::Null), None]);
        assert_eq!((slots.start[0], slots.start[2]), (2, 0));
        let not_an_object = [10, 1, 0, 0, 0, 0, 0, 0, 0, 2];
        assert_eq!(Reader::new(&not_an_object).record(&layout, &mut slots), Ok(None));
        assert_eq!(slots.top, vec![Some(Json::Bool(true)), None, None]);
        assert!(slots.nested.is_empty());
    }

    #[test]
    fn refuses_what_is_cut_short_or_nested_too_deeply() {
        assert!(Reader::new(&[3, 1]).value().is_err());
        assert!(Reader::new(&[42]).value().is_err());
        let mut deep = Vec::new();
        for _ in 0..=MAX_NESTING + 1 {
            deep.extend_from_slice(&[6, 1, 0, 0, 0]);
        }
        deep.push(0);
        assert!(Reader::new(&deep).value().is_err());
    }
}
