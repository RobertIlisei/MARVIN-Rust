//! graph.json read straight into small structures: no tree of JSON values is
//! built, and a repeated path or name is held once.

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::v8_json;

pub type Text = Option<Arc<str>>;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum Label {
    #[default]
    Missing,
    Str(Arc<str>),
    /// Something that is not a string: the original throws on it.
    Other,
}

#[derive(Debug, Default, Clone)]
pub struct Node {
    pub id: Text,
    pub label: Label,
    pub community: Option<f64>,
    pub community_name: Text,
    pub file_type: Text,
    pub source_file: Text,
    pub source_location: Text,
}

impl Node {
    pub fn label(&self) -> Option<&str> {
        match &self.label {
            Label::Str(s) => Some(s),
            _ => None,
        }
    }
    /// `n.id` as it prints.
    pub fn id_text(&self) -> &str {
        self.id.as_deref().unwrap_or("undefined")
    }
    /// `n.label ?? n.id`.
    pub fn name(&self) -> &str {
        self.label().unwrap_or_else(|| self.id_text())
    }
    /// `(n.label ?? n.id).toLowerCase()`.
    pub fn lower_name(&self) -> Result<String, String> {
        match (&self.label, &self.id) {
            (Label::Str(s), _) => Ok(s.to_lowercase()),
            (Label::Missing, Some(id)) => Ok(id.to_lowercase()),
            (Label::Missing, None) => {
                Err("Cannot read properties of undefined (reading 'toLowerCase')".into())
            }
            (Label::Other, _) => Err("(n.label ?? n.id).toLowerCase is not a function".into()),
        }
    }
    /// `source_file` when it is not empty.
    pub fn file(&self) -> Option<&str> {
        self.source_file.as_deref().filter(|f| !f.is_empty())
    }
    /// The line of the definition, when the graph has it.
    pub fn line(&self) -> Option<u32> {
        line_of(self.source_location.as_deref()?)
    }
}

/// `"L68"` → 68.
pub fn line_of(location: &str) -> Option<u32> {
    location.strip_prefix('L').unwrap_or(location).parse().ok()
}

/// A file and a line in it, as a link names one.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Place {
    pub source_file: Text,
    pub source_location: Text,
}

#[derive(Debug, Default, Clone)]
pub struct Link {
    pub source: Text,
    pub target: Text,
    pub relation: Text,
    pub confidence: Text,
    pub source_file: Text,
    pub source_location: Text,
    /// Where the same relation was seen again: graphify keeps one link for two
    /// ends, whatever the number of calls.
    pub also_seen: Vec<Place>,
    /// The two ends call each other: the place of the call the other way.
    /// An empty one when graphify says that much and no more.
    pub reverse_call: Option<Place>,
}

#[derive(Debug, Default)]
pub struct Doc {
    pub nodes: Vec<Node>,
    pub links: Vec<Link>,
    /// The file is `null`.
    pub null_root: bool,
    pub null_node: bool,
    /// How many nodes stand before the first `null` one.
    pub nodes_before_null: usize,
    pub null_link: bool,
    /// The links came from `edges`: the call index does not look there.
    pub from_edges: bool,
}

pub fn null_property(name: &str) -> String {
    format!("Cannot read properties of null (reading '{name}')")
}

impl Doc {
    /// The nodes, as a loop that reads `n.id` over them sees them.
    pub fn nodes(&self) -> Result<&[Node], String> {
        if self.null_root {
            return Err(null_property("nodes"));
        }
        if self.null_node {
            return Err(null_property("id"));
        }
        Ok(&self.nodes)
    }
    pub fn links(&self) -> Result<&[Link], String> {
        if self.null_root {
            return Err(null_property("nodes"));
        }
        if self.null_link {
            return Err(null_property("source"));
        }
        Ok(&self.links)
    }
}

#[derive(Default)]
struct Pool(HashSet<Arc<str>>);

impl Pool {
    fn get(&mut self, s: &str) -> Arc<str> {
        if let Some(held) = self.0.get(s) {
            return held.clone();
        }
        let new: Arc<str> = Arc::from(s);
        self.0.insert(new.clone());
        new
    }
}

/// One property value: all the reader needs to know about it.
enum Field {
    Null,
    Str(Arc<str>),
    Num(f64),
    True,
    Place(Place),
    Places(Vec<Place>),
    Other,
}

impl Field {
    fn text(self) -> Text {
        match self {
            Field::Str(s) => Some(s),
            _ => None,
        }
    }
}

struct Value<'p>(&'p mut Pool);

impl<'de> DeserializeSeed<'de> for Value<'_> {
    type Value = Field;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Field, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Value<'_> {
    type Value = Field;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> Result<Field, E> {
        Ok(Field::Null)
    }
    fn visit_bool<E>(self, yes: bool) -> Result<Field, E> {
        Ok(if yes { Field::True } else { Field::Other })
    }
    fn visit_i64<E>(self, n: i64) -> Result<Field, E> {
        Ok(Field::Num(n as f64))
    }
    fn visit_u64<E>(self, n: u64) -> Result<Field, E> {
        Ok(Field::Num(n as f64))
    }
    fn visit_f64<E>(self, n: f64) -> Result<Field, E> {
        Ok(Field::Num(n))
    }
    fn visit_str<E>(self, s: &str) -> Result<Field, E> {
        Ok(Field::Str(self.0.get(s)))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Field, A::Error> {
        let mut places = Vec::new();
        while let Some(found) = seq.next_element_seed(Value(self.0))? {
            if let Field::Place(place) = found {
                places.push(place);
            }
        }
        Ok(Field::Places(places))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Field, A::Error> {
        const KEYS: &[&str] = &["source_file", "source_location"];
        let mut place = Place::default();
        while let Some(key) = map.next_key_seed(Key(KEYS))? {
            match key {
                Some("source_file") => {
                    place.source_file = map.next_value_seed(Value(self.0))?.text();
                }
                Some(_) => place.source_location = map.next_value_seed(Value(self.0))?.text(),
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(Field::Place(place))
    }
}

/// An element of `nodes` or `links`: `None` for `null`, a default for anything
/// else that is not an object.
trait Element: Default {
    fn set(&mut self, key: &str, value: Field);
    const KEYS: &'static [&'static str];
}

impl Element for Node {
    const KEYS: &'static [&'static str] = &[
        "id",
        "label",
        "community",
        "community_name",
        "file_type",
        "source_file",
        "source_location",
    ];
    fn set(&mut self, key: &str, value: Field) {
        match key {
            "id" => self.id = value.text(),
            "label" => {
                self.label = match value {
                    Field::Null => Label::Missing,
                    Field::Str(s) => Label::Str(s),
                    _ => Label::Other,
                }
            }
            "community" => {
                self.community = match value {
                    Field::Num(n) => Some(n),
                    _ => None,
                }
            }
            "community_name" => self.community_name = value.text(),
            "file_type" => {
                self.file_type = match value {
                    Field::Null => None,
                    Field::Str(s) => Some(s),
                    // Not `"code"`, which is all that is asked of it.
                    _ => Some(Arc::from("\u{0}")),
                }
            }
            "source_file" => self.source_file = value.text(),
            _ => self.source_location = value.text(),
        }
    }
}

impl Element for Link {
    const KEYS: &'static [&'static str] = &[
        "source",
        "target",
        "relation",
        "confidence",
        "source_file",
        "source_location",
        "also_seen",
        "reverse_call",
    ];
    fn set(&mut self, key: &str, value: Field) {
        match key {
            "source" => self.source = value.text(),
            "target" => self.target = value.text(),
            "relation" => self.relation = value.text(),
            "confidence" => self.confidence = value.text(),
            "source_file" => self.source_file = value.text(),
            "source_location" => self.source_location = value.text(),
            "also_seen" => {
                if let Field::Places(places) = value {
                    self.also_seen = places;
                }
            }
            _ => {
                self.reverse_call = match value {
                    Field::Place(place) => Some(place),
                    Field::True => Some(Place::default()),
                    _ => None,
                }
            }
        }
    }
}

struct Key(&'static [&'static str]);

impl<'de> DeserializeSeed<'de> for Key {
    type Value = Option<&'static str>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_str(self)
    }
}

impl Visitor<'_> for Key {
    type Value = Option<&'static str>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a key")
    }
    fn visit_str<E>(self, s: &str) -> Result<Self::Value, E> {
        Ok(self.0.iter().copied().find(|k| *k == s))
    }
}

struct One<'p, T>(&'p mut Pool, std::marker::PhantomData<T>);

impl<'de, T: Element> DeserializeSeed<'de> for One<'_, T> {
    type Value = Option<T>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

macro_rules! scalars {
    ($result:expr) => {
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok($result)
        }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
            Ok($result)
        }
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
            Ok($result)
        }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
            Ok($result)
        }
        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
            Ok($result)
        }
    };
}

impl<'de, T: Element> Visitor<'de> for One<'_, T> {
    type Value = Option<T>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an element")
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    scalars!(Some(T::default()));
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Some(T::default()))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut out = T::default();
        while let Some(key) = map.next_key_seed(Key(T::KEYS))? {
            match key {
                Some(key) => {
                    let value = map.next_value_seed(Value(self.0))?;
                    out.set(key, value);
                }
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(Some(out))
    }
}

/// `Array.isArray(x) ? x : nothing`, with the elements and whether one was `null`.
struct List<'p, T>(&'p mut Pool, std::marker::PhantomData<T>);

/// The elements, and how many stand before the first `null`.
type Elements<T> = Option<(Vec<T>, Option<usize>)>;

impl<'de, T: Element> DeserializeSeed<'de> for List<'_, T> {
    type Value = Elements<T>;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de, T: Element> Visitor<'de> for List<'_, T> {
    type Value = Elements<T>;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a list")
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
    scalars!(None);
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut out = Vec::new();
        let mut null = None;
        while let Some(element) =
            seq.next_element_seed(One(self.0, std::marker::PhantomData::<T>))?
        {
            match element {
                Some(element) => out.push(element),
                None => null = null.or(Some(out.len())),
            }
        }
        out.shrink_to_fit();
        Ok(Some((out, null)))
    }
}

struct Root<'p>(&'p mut Pool);

impl<'de> DeserializeSeed<'de> for Root<'_> {
    type Value = Doc;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Doc, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Root<'_> {
    type Value = Doc;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a graph")
    }
    fn visit_unit<E>(self) -> Result<Doc, E> {
        Ok(Doc {
            null_root: true,
            ..Doc::default()
        })
    }
    scalars!(Doc::default());
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Doc, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Doc::default())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Doc, A::Error> {
        const KEYS: &[&str] = &["nodes", "links", "edges"];
        let mut nodes: Elements<Node> = None;
        let mut links: Elements<Link> = None;
        let mut edges: Elements<Link> = None;
        while let Some(key) = map.next_key_seed(Key(KEYS))? {
            match key {
                Some("nodes") => {
                    nodes = map.next_value_seed(List(self.0, std::marker::PhantomData))?;
                }
                Some("links") => {
                    links = map.next_value_seed(List(self.0, std::marker::PhantomData))?;
                }
                Some(_) => {
                    edges = map.next_value_seed(List(self.0, std::marker::PhantomData))?;
                }
                None => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        let (nodes, null_node) = nodes.unwrap_or_default();
        let from_edges = links.is_none();
        let (links, null_link) = links.or(edges).unwrap_or_default();
        let null_link = null_link.is_some();
        Ok(Doc {
            nodes,
            links,
            null_root: false,
            null_node: null_node.is_some(),
            nodes_before_null: null_node.unwrap_or_default(),
            null_link,
            from_edges,
        })
    }
}

fn read(text: &str) -> Result<Doc, serde_json::Error> {
    let mut pool = Pool::default();
    let mut d = serde_json::Deserializer::from_str(text);
    let doc = Root(&mut pool).deserialize(&mut d)?;
    d.end()?;
    Ok(doc)
}

/// `\uD800` without its other half, which this reader cannot hold, as U+FFFD.
fn without_lone_surrogates(text: &str) -> String {
    let unit = |at: usize| {
        let rest = text.get(at..at + 6)?;
        let hex = rest.strip_prefix("\\u")?;
        u16::from_str_radix(hex, 16).ok()
    };
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let (mut from, mut at) = (0, 0);
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        match unit(at) {
            Some(0xD800..=0xDBFF) if matches!(unit(at + 6), Some(0xDC00..=0xDFFF)) => at += 12,
            Some(0xD800..=0xDFFF) => {
                out.push_str(&text[from..at]);
                out.push_str("\\ufffd");
                at += 6;
                from = at;
            }
            // Whatever is escaped, it is not the start of another escape.
            _ => at += 2,
        }
    }
    out.push_str(&text[from..]);
    out
}

/// `JSON.parse` of a graph, with its error message.
pub fn parse(text: &str) -> Result<Doc, String> {
    read(text).or_else(|error| {
        if let Some(message) = v8_json::error(text) {
            return Err(message);
        }
        read(&without_lone_surrogates(text)).map_err(|_| error.to_string())
    })
}
