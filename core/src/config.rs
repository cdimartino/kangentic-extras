//! Decode private inputs without exposing parser diagnostics or silently replacing keys.
use crate::{Error, Result};
use serde::{
    Deserialize, Deserializer,
    de::{self, DeserializeOwned, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs,
    os::unix::fs::MetadataExt,
    path::Path,
};

struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(Json)
    }
}
struct Json;
impl<'de> Visitor<'de> for Json {
    type Value = Unique;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut m: M) -> std::result::Result<Unique, M::Error> {
        let mut out = serde_json::Map::new();
        while let Some((k, Unique(v))) = m.next_entry::<String, Unique>()? {
            if out.insert(k, v).is_some() {
                return Err(de::Error::custom("duplicate key"));
            }
        }
        Ok(Unique(Value::Object(out)))
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut s: S) -> std::result::Result<Unique, S::Error> {
        let mut out = vec![];
        while let Some(Unique(v)) = s.next_element()? {
            out.push(v)
        }
        Ok(Unique(Value::Array(out)))
    }
    fn visit_bool<E>(self, v: bool) -> std::result::Result<Unique, E> {
        Ok(Unique(json!(v)))
    }
    fn visit_str<E>(self, v: &str) -> std::result::Result<Unique, E> {
        Ok(Unique(json!(v)))
    }
    fn visit_unit<E>(self) -> std::result::Result<Unique, E> {
        Ok(Unique(Value::Null))
    }
    fn visit_i64<E>(self, v: i64) -> std::result::Result<Unique, E> {
        Ok(Unique(json!(v)))
    }
    fn visit_u64<E>(self, v: u64) -> std::result::Result<Unique, E> {
        Ok(Unique(json!(v)))
    }
    fn visit_f64<E>(self, v: f64) -> std::result::Result<Unique, E> {
        Ok(Unique(json!(v)))
    }
}

pub fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let Unique(v) = serde_json::from_slice(bytes).map_err(|e| {
        if e.to_string().starts_with("duplicate key") {
            Error::Duplicate
        } else {
            Error::Invalid
        }
    })?;
    if !v.is_object() {
        return Err(Error::Invalid);
    }
    serde_json::from_value(v).map_err(|_| Error::Invalid)
}

pub fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let stamp = || {
        let m = fs::symlink_metadata(path).map_err(|_| Error::Invalid)?;
        if !m.is_file() || m.nlink() != 1 || m.len() > 8 * 1024 * 1024 {
            return Err(Error::Invalid);
        }
        Ok((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
    };
    let before = stamp()?;
    let bytes = fs::read(path).map_err(|_| Error::Invalid)?;
    if before != stamp()? {
        return Err(Error::Snapshot);
    }
    parse(&bytes)
}

pub(crate) fn optional(path: &Path) -> Result<Value> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        _ => read(path),
    }
}

// Derived struct deserializers also accept positional arrays. Private
// configuration requires named objects and distinguishes omission from null.
fn objects<'de, D: Deserializer<'de>, T: DeserializeOwned>(
    d: D,
) -> std::result::Result<BTreeMap<String, T>, D::Error> {
    BTreeMap::<String, serde_json::Map<String, Value>>::deserialize(d)?
        .into_iter()
        .map(|(name, fields)| {
            serde_json::from_value(Value::Object(fields))
                .map(|item| (name, item))
                .map_err(de::Error::custom)
        })
        .collect()
}

fn profile<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

fn inventory<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<Inventory>, D::Error> {
    let fields = serde_json::Map::deserialize(d)?;
    serde_json::from_value(Value::Object(fields))
        .map(Some)
        .map_err(de::Error::custom)
}

pub type Fields = BTreeMap<String, Value>;
pub type Rules = BTreeMap<String, Fields>;
pub type Groups = BTreeMap<String, BTreeMap<String, String>>;
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub parents: Vec<String>,
    pub columns: Rules,
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Destination {
    #[serde(deserialize_with = "profile")]
    pub profile: Option<String>,
    pub exceptions: Rules,
    pub aliases: BTreeMap<String, Vec<String>>,
    #[serde(deserialize_with = "inventory")]
    pub inventory: Option<Inventory>,
}
/// External adapter evidence, never inferred from the existence of a prompt.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub board_id: String,
    pub capabilities: BTreeSet<String>,
    pub locked: bool,
    pub columns: Rules,
    pub account: String,
    pub repository: String,
    pub branch: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    #[serde(default, deserialize_with = "objects")]
    pub profiles: BTreeMap<String, Profile>,
    #[serde(default, deserialize_with = "objects")]
    pub boards: BTreeMap<String, Destination>,
    #[serde(default)]
    pub groups: Groups,
    #[serde(default)]
    pub policy: Rules,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            profiles: BTreeMap::new(),
            boards: BTreeMap::new(),
            groups: Groups::new(),
            policy: Rules::new(),
        }
    }
}

pub(crate) fn setting(key: &str, value: &Value) -> Result<()> {
    match key {
        "maxAgents"
            if value.is_null() || value.as_u64().is_some_and(|n| (1..=999999).contains(&n)) =>
        {
            Ok(())
        }
        "handoffContext" | "autoSpawn" if value.is_boolean() => Ok(()),
        _ => Err(Error::Invalid),
    }
}
pub fn settings(args: &[String]) -> Result<Fields> {
    let mut fields = Fields::new();
    for arg in args {
        let (k, v) = arg.split_once('=').ok_or(Error::Usage)?;
        let value = match v {
            "unlimited" => Value::Null,
            "true" | "false" => json!(v == "true"),
            _ if !v.starts_with('0') && v.bytes().all(|b| b.is_ascii_digit()) => {
                json!(v.parse::<u32>().map_err(|_| Error::Usage)?)
            }
            _ => return Err(Error::Usage),
        };
        setting(k, &value)?;
        if fields.insert(k.into(), value).is_some() {
            return Err(Error::Conflict);
        }
    }
    Ok(fields)
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.version != 1 {
            return Err(Error::Schema);
        }
        if self
            .groups
            .values()
            .flat_map(|g| g.values())
            .any(String::is_empty)
        {
            return Err(Error::Invalid);
        }
        for name in self.profiles.keys() {
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            {
                return Err(Error::Invalid);
            }
        }
        for name in self.profiles.keys() {
            self.order(name)?;
        }
        for dest in self.boards.values() {
            if dest.aliases.values().flatten().any(String::is_empty)
                || dest.inventory.as_ref().is_some_and(|i| {
                    [&i.board_id, &i.account, &i.repository, &i.branch]
                        .into_iter()
                        .chain(&i.capabilities)
                        .any(String::is_empty)
                })
            {
                return Err(Error::Invalid);
            }
            if let Some(name) = &dest.profile {
                self.order(name)?;
            }
        }
        for rules in self
            .profiles
            .values()
            .map(|p| &p.columns)
            .chain(self.boards.values().map(|b| &b.exceptions))
            .chain([&self.policy])
        {
            for (name, fields) in rules {
                if name.is_empty() || fields.is_empty() {
                    return Err(Error::Invalid);
                }
                for (k, v) in fields {
                    setting(k, v)?;
                }
            }
        }
        Ok(())
    }

    pub fn order<'a>(&'a self, name: &'a str) -> Result<Vec<&'a str>> {
        fn visit<'a>(
            config: &'a Config,
            name: &'a str,
            path: &mut Vec<&'a str>,
            out: &mut Vec<&'a str>,
        ) -> Result<()> {
            if path.contains(&name) {
                path.push(name);
                return Err(Error::Cycle(path.join(" -> ")));
            }
            if path.len() >= 64 {
                return Err(Error::Invalid);
            }
            let profile = config.profiles.get(name).ok_or(Error::Parent)?;
            path.push(name);
            let mut seen = BTreeSet::new();
            for parent in &profile.parents {
                if !seen.insert(parent) {
                    return Err(Error::Conflict);
                }
                if !out.contains(&parent.as_str()) {
                    visit(config, parent, path, out)?;
                }
            }
            path.pop();
            out.push(name);
            Ok(())
        }
        let mut order = vec![];
        visit(self, name, &mut vec![], &mut order)?;
        Ok(order)
    }
}
