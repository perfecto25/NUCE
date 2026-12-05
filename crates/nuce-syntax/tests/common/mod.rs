//! Shared test support: a minimal XML plist reader (first-mate fixtures include plist
//! grammars) and an in-memory asset source.

#![allow(dead_code)]

use std::borrow::Cow;
use std::collections::HashMap;

use nuce_syntax::AssetSource;
use serde_json::{Map, Value};

fn decode_entities(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(j) = tail.find(';') {
            let ent = &tail[1..j];
            let rep = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => ent
                    .strip_prefix("#x")
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32),
            };
            if let Some(c) = rep {
                out.push(c);
                rest = &tail[j + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

struct P<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> P<'a> {
    /// Next tag or text: `(is_tag, content)`.
    fn next(&mut self) -> Option<(bool, &'a str)> {
        let rest = &self.s[self.pos..];
        if rest.is_empty() {
            return None;
        }
        if rest.starts_with("<!--") {
            let end = rest.find("-->")? + 3;
            self.pos += end;
            return self.next();
        }
        if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let end = r.find("]]>")?;
            self.pos += 9 + end + 3;
            return Some((false, &r[..end]));
        }
        if rest.starts_with('<') {
            let end = rest.find('>')?;
            let tag = &rest[1..end];
            self.pos += end + 1;
            if tag.starts_with('?') || tag.starts_with('!') {
                return self.next();
            }
            return Some((true, tag));
        }
        let end = rest.find('<').unwrap_or(rest.len());
        self.pos += end;
        Some((false, &rest[..end]))
    }

    fn text_until(&mut self, close: &str) -> String {
        let mut out = String::new();
        loop {
            match self.next() {
                Some((true, t)) if t == close => break,
                Some((false, t)) => out.push_str(t),
                Some(_) => {}
                None => break,
            }
        }
        decode_entities(&out)
    }

    fn value(&mut self, tag: &str) -> Value {
        match tag {
            "dict" => {
                let mut m = Map::new();
                let mut key = String::new();
                loop {
                    match self.next() {
                        Some((true, "/dict")) | None => break,
                        Some((true, "key")) => key = self.text_until("/key"),
                        Some((true, t)) => {
                            let v = self.value(t);
                            m.insert(std::mem::take(&mut key), v);
                        }
                        Some((false, _)) => {}
                    }
                }
                Value::Object(m)
            }
            "array" => {
                let mut a = Vec::new();
                loop {
                    match self.next() {
                        Some((true, "/array")) | None => break,
                        Some((true, t)) => a.push(self.value(t)),
                        Some((false, _)) => {}
                    }
                }
                Value::Array(a)
            }
            "string" => Value::String(self.text_until("/string")),
            "string/" => Value::String(String::new()),
            "integer" => {
                let t = self.text_until("/integer");
                Value::from(t.trim().parse::<i64>().unwrap_or(0))
            }
            "real" => {
                let t = self.text_until("/real");
                Value::from(t.trim().parse::<f64>().unwrap_or(0.0))
            }
            "true/" => Value::Bool(true),
            "false/" => Value::Bool(false),
            "dict/" => Value::Object(Map::new()),
            "array/" => Value::Array(Vec::new()),
            _ => Value::Null,
        }
    }
}

/// Parse an XML plist into JSON.
pub fn plist_to_json(src: &str) -> Value {
    let mut p = P { s: src, pos: 0 };
    while let Some((is_tag, t)) = p.next() {
        if is_tag && t.starts_with("plist") {
            while let Some((is_tag, inner)) = p.next() {
                if is_tag {
                    return p.value(inner);
                }
            }
        }
    }
    Value::Null
}

/// Grammar file bytes as JSON, converting plists and tmLanguage XML files.
pub fn grammar_json(content: &str) -> Vec<u8> {
    if content.trim_start().starts_with('<') {
        serde_json::to_vec(&plist_to_json(content)).unwrap()
    } else {
        content.as_bytes().to_vec()
    }
}

/// An asset source serving grammars from memory, with optional injection contributions.
#[derive(Default)]
pub struct MemorySource {
    pub grammars: HashMap<String, Vec<u8>>,
    pub languages: Option<Vec<u8>>,
}

impl AssetSource for MemorySource {
    fn grammar(&self, scope: &str) -> Option<Cow<'static, [u8]>> {
        self.grammars.get(scope).map(|b| Cow::Owned(b.clone()))
    }
    fn language_configuration(&self, _: &str) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn theme(&self, _: &str) -> Option<Cow<'static, [u8]>> {
        None
    }
    fn languages(&self) -> Option<Cow<'static, [u8]>> {
        self.languages.clone().map(Cow::Owned)
    }
    fn themes(&self) -> Option<Cow<'static, [u8]>> {
        None
    }
}
