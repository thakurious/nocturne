//! A small JSON parser. Objects, arrays, strings (every escape, including surrogate pairs),
//! numbers, true/false/null. No third-party parser: glTF documents are JSON and the only
//! allowed crates are nocturne_core, glam and png.
//!
//! Depth is capped (`MAX_DEPTH`) so a hostile document returns an error instead of blowing
//! the stack. Numbers are kept as their literal text and parsed on demand, so an integer
//! index never loses precision by going through f64.

use std::collections::BTreeMap;
use std::fmt;

/// Hard cap on nesting. glTF documents are shallow; anything deeper is hostile or corrupt.
pub const MAX_DEPTH: usize = 64;

#[derive(Clone, Debug)]
pub enum Value {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

#[derive(Debug)]
pub struct JsonError(pub String);

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "json: {}", self.0)
    }
}

impl Value {
    pub fn as_object(&self) -> Option<&BTreeMap<String, Value>> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_object().and_then(|o| o.get(key))
    }

    /// Missing key and JSON null are both "absent".
    pub fn get_some(&self, key: &str) -> Option<&Value> {
        match self.get(key) {
            Some(Value::Null) | None => None,
            Some(v) => Some(v),
        }
    }

    pub fn f64(&self) -> Result<f64, JsonError> {
        match self {
            Value::Number(s) => s.parse().map_err(|_| JsonError(format!("not a number: {s}"))),
            _ => Err(JsonError("expected number".into())),
        }
    }

    pub fn u64(&self) -> Result<u64, JsonError> {
        let n = self.f64()?;
        if n < 0.0 || n > u64::MAX as f64 || n.fract() != 0.0 {
            return Err(JsonError(format!("expected unsigned integer, got {n}")));
        }
        Ok(n as u64)
    }

    pub fn usize(&self) -> Result<usize, JsonError> {
        Ok(self.u64()? as usize)
    }

    pub fn bool(&self) -> Result<bool, JsonError> {
        match self {
            Value::Bool(b) => Ok(*b),
            _ => Err(JsonError("expected bool".into())),
        }
    }

    pub fn f32_field(&self, key: &str, default: f32) -> Result<f32, JsonError> {
        match self.get_some(key) {
            Some(v) => Ok(v.f64()? as f32),
            None => Ok(default),
        }
    }

    pub fn u32_field(&self, key: &str) -> Result<Option<u32>, JsonError> {
        match self.get_some(key) {
            Some(v) => Ok(Some(v.u64()? as u32)),
            None => Ok(None),
        }
    }

    pub fn str_field(&self, key: &str) -> Option<&str> {
        self.get_some(key).and_then(Value::as_str)
    }

    pub fn array_field(&self, key: &str) -> Option<&[Value]> {
        self.get_some(key).and_then(Value::as_array)
    }

    /// A number array, padded or truncated to `n` with `fill` when shorter.
    #[allow(dead_code)]
    pub fn f32_array(&self, n: usize, fill: f32) -> Result<Vec<f32>, JsonError> {
        let a = self.as_array().ok_or_else(|| JsonError("expected array".into()))?;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(match a.get(i) {
                Some(v) => v.f64()? as f32,
                None => fill,
            });
        }
        Ok(out)
    }
}

pub fn parse(input: &str) -> Result<Value, JsonError> {
    let mut p = Parser { bytes: input.as_bytes(), i: 0 };
    p.skip_ws();
    let v = p.value(0)?;
    p.skip_ws();
    if p.i != p.bytes.len() {
        return Err(JsonError(format!("trailing data at byte {}", p.i)));
    }
    Ok(v)
}

struct Parser<'a> {
    bytes: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while let Some(b) = self.bytes.get(self.i) {
            if b.is_ascii_whitespace() {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.i).copied()
    }

    fn bump(&mut self) -> Result<u8, JsonError> {
        match self.peek() {
            Some(b) => {
                self.i += 1;
                Ok(b)
            }
            None => Err(JsonError("unexpected end of input".into())),
        }
    }

    fn expect(&mut self, c: u8) -> Result<(), JsonError> {
        let got = self.bump()?;
        if got != c {
            return Err(JsonError(format!("expected '{}', got '{}'", c as char, got as char)));
        }
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Value, JsonError> {
        if depth > MAX_DEPTH {
            return Err(JsonError(format!("nesting deeper than {MAX_DEPTH}")));
        }
        self.skip_ws();
        match self.peek() {
            Some(b'n') => self.literal(b"null", Value::Null),
            Some(b't') => self.literal(b"true", Value::Bool(true)),
            Some(b'f') => self.literal(b"false", Value::Bool(false)),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b'[') => self.array(depth),
            Some(b'{') => self.object(depth),
            Some(b'-') | Some(b'0'..=b'9') => Ok(Value::Number(self.number()?)),
            Some(b) => Err(JsonError(format!("unexpected '{}' at byte {}", b as char, self.i))),
            None => Err(JsonError("unexpected end of input".into())),
        }
    }

    fn literal(&mut self, lit: &[u8], v: Value) -> Result<Value, JsonError> {
        for &c in lit {
            self.expect(c)?;
        }
        Ok(v)
    }

    fn array(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.expect(b'[')?;
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.i += 1;
                return Ok(Value::Array(out));
            }
            if !out.is_empty() {
                self.expect(b',')?;
            }
            out.push(self.value(depth + 1)?);
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.expect(b'{')?;
        let mut out = BTreeMap::new();
        loop {
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.i += 1;
                return Ok(Value::Object(out));
            }
            if !out.is_empty() {
                self.expect(b',')?;
                self.skip_ws();
            }
            if self.peek() != Some(b'"') {
                return Err(JsonError(format!("expected key string at byte {}", self.i)));
            }
            let key = self.string()?;
            self.skip_ws();
            self.expect(b':')?;
            let val = self.value(depth + 1)?;
            out.insert(key, val);
        }
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            match self.bump()? {
                b'"' => return Ok(out),
                b'\\' => out.push(self.escape()?),
                b @ 0x00..=0x1F => {
                    return Err(JsonError(format!("raw control byte 0x{b:02x} in string")));
                }
                b => {
                    // Validate UTF-8 by consuming the whole sequence.
                    let width = utf8_width(b)?;
                    let start = self.i - 1;
                    self.i += width - 1;
                    let seq = self
                        .bytes
                        .get(start..self.i)
                        .ok_or_else(|| JsonError("truncated utf-8".into()))?;
                    let s = std::str::from_utf8(seq)
                        .map_err(|_| JsonError("invalid utf-8 in string".into()))?;
                    out.push_str(s);
                }
            }
        }
    }

    fn escape(&mut self) -> Result<char, JsonError> {
        match self.bump()? {
            b'"' => Ok('"'),
            b'\\' => Ok('\\'),
            b'/' => Ok('/'),
            b'b' => Ok('\u{0008}'),
            b'f' => Ok('\u{000c}'),
            b'n' => Ok('\n'),
            b'r' => Ok('\r'),
            b't' => Ok('\t'),
            b'u' => self.unicode_escape(),
            b => Err(JsonError(format!("unknown escape \\{}", b as char))),
        }
    }

    fn unicode_escape(&mut self) -> Result<char, JsonError> {
        let unit = self.hex4()?;
        // Surrogate pair: \uD800-\uDBFF followed by \uDC00-\uDFFF.
        if (0xD800..=0xDBFF).contains(&unit) {
            self.expect(b'\\')?;
            self.expect(b'u')?;
            let low = self.hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(JsonError(format!("lone high surrogate \\u{unit:04X}")));
            }
            let cp = 0x10000 + (((unit as u32) - 0xD800) << 10) + ((low as u32) - 0xDC00);
            return char::from_u32(cp).ok_or_else(|| JsonError(format!("bad code point {cp:X}")));
        }
        if (0xDC00..=0xDFFF).contains(&unit) {
            return Err(JsonError(format!("lone low surrogate \\u{unit:04X}")));
        }
        char::from_u32(unit as u32).ok_or_else(|| JsonError(format!("bad code point {unit:X}")))
    }

    fn hex4(&mut self) -> Result<u16, JsonError> {
        let mut n = 0u16;
        for _ in 0..4 {
            let b = self.bump()?;
            let d = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(JsonError(format!("bad hex digit '{}'", b as char))),
            };
            n = (n << 4) | d as u16;
        }
        Ok(n)
    }

    fn number(&mut self) -> Result<String, JsonError> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        match self.peek() {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
            }
            _ => return Err(JsonError(format!("bad number at byte {start}"))),
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError("trailing decimal point".into()));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError("bad exponent".into()));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
        }
        Ok(std::str::from_utf8(&self.bytes[start..self.i]).unwrap().to_string())
    }
}

fn utf8_width(first: u8) -> Result<usize, JsonError> {
    match first {
        0x00..=0x7F => Ok(1),
        0xC2..=0xDF => Ok(2),
        0xE0..=0xEF => Ok(3),
        0xF0..=0xF4 => Ok(4),
        _ => Err(JsonError(format!("invalid utf-8 lead byte 0x{first:02x}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalars_and_structure() {
        let v = parse(r#"{"a": [1, -2.5, true, false, null], "b": "hi"}"#).unwrap();
        assert_eq!(v.get("a").unwrap().as_array().unwrap()[0].u64().unwrap(), 1);
        assert!((v.get("a").unwrap().as_array().unwrap()[1].f64().unwrap() + 2.5).abs() < 1e-9);
        assert!(v.get("a").unwrap().as_array().unwrap()[2].bool().unwrap());
        assert!(!v.get("a").unwrap().as_array().unwrap()[3].bool().unwrap());
        assert!(matches!(v.get("a").unwrap().as_array().unwrap()[4], Value::Null));
        assert_eq!(v.str_field("b"), Some("hi"));
        assert!(v.get("missing").is_none());
        assert!(v.get_some("nope").is_none());
    }

    #[test]
    fn escapes_and_surrogates() {
        let v = parse(r#""\n\t\"\\\/\b\fA""#).unwrap();
        assert_eq!(v.as_str().unwrap(), "\n\t\"\\/\u{0008}\u{000c}A");
        // U+1F600 GRINNING FACE is 😀.
        let v = parse(r#""😀""#).unwrap();
        assert_eq!(v.as_str().unwrap(), "\u{1F600}");
        assert!(parse(r#""\uDE00""#).is_err(), "lone low surrogate");
        assert!(parse(r#""\uD83D""#).is_err(), "lone high surrogate");
        assert!(parse(r#""\uD83DA""#).is_err(), "high surrogate without low");
    }

    #[test]
    fn rejects_malformed() {
        for bad in ["{", "[", "]", ",", "\"unterminated", "01", "-", "1.", "1e", "{,}", "[,]", "{\"a\" 1}", "truee", "nul"] {
            assert!(parse(bad).is_err(), "accepted {bad:?}");
        }
        assert!(parse("{\"a\":1} trailing").is_err());
    }

    #[test]
    fn depth_limit() {
        let deep = "[".repeat(MAX_DEPTH + 2) + &"]".repeat(MAX_DEPTH + 2);
        let err = parse(&deep).unwrap_err();
        assert!(err.0.contains("nesting"), "{err}");
        // Exactly the limit still parses.
        let ok = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
        assert!(parse(&ok).is_ok());
    }

    #[test]
    fn whitespace_and_empty() {
        let v = parse("  { \"k\" : [ ] , \"n\" : { } }  ").unwrap();
        assert!(v.get("k").unwrap().as_array().unwrap().is_empty());
        assert!(v.get("n").unwrap().as_object().unwrap().is_empty());
    }

    #[test]
    fn exponent_numbers() {
        let v = parse("[1e2, -3.5E-1, 0]").unwrap();
        let a = v.as_array().unwrap();
        assert!((a[0].f64().unwrap() - 100.0).abs() < 1e-9);
        assert!((a[1].f64().unwrap() + 0.35).abs() < 1e-9);
        assert_eq!(a[2].u64().unwrap(), 0);
        let arr = parse("[1, 2]").unwrap();
        assert_eq!(arr.f32_array(4, 9.0).unwrap(), vec![1.0, 2.0, 9.0, 9.0]);
    }
}
