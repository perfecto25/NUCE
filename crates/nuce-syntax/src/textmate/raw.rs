// Ported from vscode-textmate `src/rawGrammar.ts` (MIT, Copyright (c) Microsoft Corporation), at
// commit faa1ee7b.

//! The raw grammar types, parsed from JSON with serde. Grammar files are immutable after
//! parsing and shared by `Arc`; rule identity is the address of a [`RawRule`].

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};

/// JS truthiness for the one field grammars write as `true`, `1` or `"1"`.
fn truthy<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.map(|v| match v {
        serde_json::Value::Bool(b) => b,
        serde_json::Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        serde_json::Value::String(s) => !s.is_empty(),
        serde_json::Value::Null => false,
        _ => true,
    }))
}

/// Strings that grammars occasionally write as numbers (for example in converted plists).
/// Anything else reads as absent. Parsed without an intermediate `Value`: this runs for
/// every name and regex of every grammar that loads.
fn lenient_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Option<String>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a string")
        }
        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            Ok(Some(v.to_string()))
        }
        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            Ok(Some(v))
        }
        fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
            Ok(Some(v.to_string()))
        }
        fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
            Ok(Some(v.to_string()))
        }
        fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
            Ok(Some(
                serde_json::Number::from_f64(v).map_or_else(String::new, |n| n.to_string()),
            ))
        }
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
            d.deserialize_any(V)
        }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            while map
                .next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?
                .is_some()
            {}
            Ok(None)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> Result<Self::Value, A::Error> {
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
            Ok(None)
        }
    }
    d.deserialize_any(V)
}

fn patterns<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Arc<Vec<RawRule>>>, D::Error> {
    Ok(Option::<Vec<RawRule>>::deserialize(d)?.map(Arc::new))
}

/// A map that keeps the order of the JSON object (the order of `injections` is significant).
#[derive(Debug, Default)]
pub struct OrderedMap<T>(pub Vec<(String, T)>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for OrderedMap<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = OrderedMap<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a map")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut v = Vec::new();
                while let Some((k, val)) = map.next_entry::<String, T>()? {
                    v.push((k, val));
                }
                Ok(OrderedMap(v))
            }
        }
        d.deserialize_map(V(std::marker::PhantomData))
    }
}

/// A rule map that ignores entries that are not objects (grammars sometimes keep strings, for
/// example documentation links, next to their rules; vscode-textmate never looks at them).
fn rule_map<'de, D: Deserializer<'de>>(d: D) -> Result<Option<HashMap<String, RawRule>>, D::Error> {
    struct Entry(Option<RawRule>);
    impl<'de> Deserialize<'de> for Entry {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Entry;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a rule")
                }
                fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Entry, A::Error> {
                    RawRule::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                        .map(|r| Entry(Some(r)))
                }
                fn visit_seq<A: serde::de::SeqAccess<'de>>(
                    self,
                    mut seq: A,
                ) -> Result<Entry, A::Error> {
                    while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                    Ok(Entry(None))
                }
                fn visit_bool<E>(self, _: bool) -> Result<Entry, E> {
                    Ok(Entry(None))
                }
                fn visit_i64<E>(self, _: i64) -> Result<Entry, E> {
                    Ok(Entry(None))
                }
                fn visit_u64<E>(self, _: u64) -> Result<Entry, E> {
                    Ok(Entry(None))
                }
                fn visit_f64<E>(self, _: f64) -> Result<Entry, E> {
                    Ok(Entry(None))
                }
                fn visit_str<E>(self, _: &str) -> Result<Entry, E> {
                    Ok(Entry(None))
                }
                fn visit_unit<E>(self) -> Result<Entry, E> {
                    Ok(Entry(None))
                }
            }
            d.deserialize_any(V)
        }
    }
    let m = Option::<HashMap<String, Entry>>::deserialize(d)?;
    Ok(m.map(|m| {
        m.into_iter()
            .filter_map(|(k, v)| v.0.map(|r| (k, r)))
            .collect()
    }))
}

fn rule_map_default<'de, D: Deserializer<'de>>(d: D) -> Result<HashMap<String, RawRule>, D::Error> {
    Ok(rule_map(d)?.unwrap_or_default())
}

/// A rule description (`IRawRule`). Every field is optional.
#[derive(Debug, Default, Deserialize)]
pub struct RawRule {
    pub include: Option<String>,
    #[serde(default, deserialize_with = "lenient_string")]
    pub name: Option<String>,
    #[serde(default, rename = "contentName", deserialize_with = "lenient_string")]
    pub content_name: Option<String>,
    #[serde(default, rename = "match", deserialize_with = "lenient_string")]
    pub match_: Option<String>,
    #[serde(default, deserialize_with = "rule_map")]
    pub captures: Option<HashMap<String, RawRule>>,
    #[serde(default, deserialize_with = "lenient_string")]
    pub begin: Option<String>,
    #[serde(default, rename = "beginCaptures", deserialize_with = "rule_map")]
    pub begin_captures: Option<HashMap<String, RawRule>>,
    #[serde(default, deserialize_with = "lenient_string")]
    pub end: Option<String>,
    #[serde(default, rename = "endCaptures", deserialize_with = "rule_map")]
    pub end_captures: Option<HashMap<String, RawRule>>,
    #[serde(default, rename = "while", deserialize_with = "lenient_string")]
    pub while_: Option<String>,
    #[serde(default, rename = "whileCaptures", deserialize_with = "rule_map")]
    pub while_captures: Option<HashMap<String, RawRule>>,
    #[serde(default, deserialize_with = "patterns")]
    pub patterns: Option<Arc<Vec<RawRule>>>,
    #[serde(default, deserialize_with = "rule_map")]
    pub repository: Option<HashMap<String, RawRule>>,
    #[serde(default, rename = "applyEndPatternLast", deserialize_with = "truthy")]
    pub apply_end_pattern_last: Option<bool>,
}

/// A grammar file (`IRawGrammar`).
#[derive(Debug, Default, Deserialize)]
pub struct RawGrammar {
    #[serde(rename = "scopeName")]
    pub scope_name: String,
    #[serde(default, deserialize_with = "patterns")]
    pub patterns: Option<Arc<Vec<RawRule>>>,
    #[serde(default, deserialize_with = "rule_map_default")]
    pub repository: HashMap<String, RawRule>,
    pub injections: Option<OrderedMap<RawRule>>,
    #[serde(
        default,
        rename = "injectionSelector",
        deserialize_with = "lenient_string"
    )]
    pub injection_selector: Option<String>,
}

impl RawGrammar {
    pub fn parse(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }
}
