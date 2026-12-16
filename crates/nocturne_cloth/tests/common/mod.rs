#![allow(dead_code)]
//! Tiny JSON parser shared by integration tests (zero extra dependencies).

use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

impl Json {
    pub fn get(&self, key: &str) -> &Json {
        match self {
            Json::Obj(m) => m.get(key).unwrap_or(&Json::Null),
            _ => &Json::Null,
        }
    }
    pub fn arr(&self) -> &[Json] {
        match self {
            Json::Arr(a) => a,
            _ => &[],
        }
    }
    pub fn num(&self) -> f64 {
        match self {
            Json::Num(n) => *n,
            Json::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => 0.0,
        }
    }
    pub fn bool(&self) -> bool {
        match self {
            Json::Bool(b) => *b,
            Json::Num(n) => *n != 0.0,
            _ => false,
        }
    }
    pub fn str(&self) -> &str {
        match self {
            Json::Str(s) => s,
            _ => "",
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.pos += 1;
        }
    }
    fn parse_value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        if self.pos >= self.bytes.len() {
            return Err("unexpected eof".into());
        }
        match self.bytes[self.pos] {
            b'{' => self.parse_obj(),
            b'[' => self.parse_arr(),
            b'"' => self.parse_str().map(Json::Str),
            b't' => {
                self.expect(b"true")?;
                Ok(Json::Bool(true))
            }
            b'f' => {
                self.expect(b"false")?;
                Ok(Json::Bool(false))
            }
            b'n' => {
                self.expect(b"null")?;
                Ok(Json::Null)
            }
            _ => self.parse_num(),
        }
    }
    fn expect(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes.len() >= self.pos + lit.len() && &self.bytes[self.pos..self.pos + lit.len()] == lit
        {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!("expected literal at {}", self.pos))
        }
    }
    fn parse_str(&mut self) -> Result<String, String> {
        if self.bytes[self.pos] != b'"' {
            return Err("expected string".into());
        }
        self.pos += 1;
        let mut s = String::new();
        while self.pos < self.bytes.len() {
            let c = self.bytes[self.pos];
            self.pos += 1;
            if c == b'"' {
                return Ok(s);
            }
            if c == b'\\' {
                if self.pos >= self.bytes.len() {
                    break;
                }
                let e = self.bytes[self.pos];
                self.pos += 1;
                match e {
                    b'"' => s.push('"'),
                    b'\\' => s.push('\\'),
                    b'/' => s.push('/'),
                    b'n' => s.push('\n'),
                    b't' => s.push('\t'),
                    b'r' => s.push('\r'),
                    b'b' => s.push('\u{8}'),
                    b'f' => s.push('\u{c}'),
                    b'u' => {
                        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
                            .map_err(|e| format!("unicode: {e}"))?;
                        self.pos += 4;
                        let code = u32::from_str_radix(hex, 16).map_err(|e| format!("hex: {e}"))?;
                        s.push(char::from_u32(code).unwrap_or('?'));
                    }
                    _ => s.push(e as char),
                }
            } else {
                s.push(c as char);
            }
        }
        Err("unterminated string".into())
    }
    fn parse_num(&mut self) -> Result<Json, String> {
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let c = self.bytes[self.pos];
            if c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|e| format!("utf8: {e}"))?;
        let n: f64 = s.parse().map_err(|e| format!("number `{s}`: {e}"))?;
        Ok(Json::Num(n))
    }
    fn parse_arr(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err("unterminated array".into());
            }
            if self.bytes[self.pos] == b']' {
                self.pos += 1;
                return Ok(Json::Arr(out));
            }
            out.push(self.parse_value()?);
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b',' {
                self.pos += 1;
            }
        }
    }
    fn parse_obj(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut map = BTreeMap::new();
        loop {
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err("unterminated object".into());
            }
            if self.bytes[self.pos] == b'}' {
                self.pos += 1;
                return Ok(Json::Obj(map));
            }
            let key = self.parse_str()?;
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b':' {
                self.pos += 1;
            } else {
                return Err("expected ':'".into());
            }
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b',' {
                self.pos += 1;
            }
        }
    }
}

pub fn parse(text: &str) -> Result<Json, String> {
    let mut p = Parser { bytes: text.as_bytes(), pos: 0 };
    p.parse_value()
}

pub fn tri3(v: &Json) -> [f32; 3] {
    [v.arr()[0].num() as f32, v.arr()[1].num() as f32, v.arr()[2].num() as f32]
}
