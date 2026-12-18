use crate::{Error, Result, config, preview::Plan};
use serde_json::{Value, json};
use std::{fs, path::Path};

const ID: &str = "kextra-board-health";
fn fields(text: &str) -> Result<Value> {
    let (heading, message) = text.split_once('\n').ok_or(Error::Invalid)?;
    let title = heading.strip_prefix("# ").unwrap_or(heading).trim();
    let body = message.trim();
    if title.is_empty()
        || title.chars().count() > 80
        || body.is_empty()
        || body.encode_utf16().count() > 20000
        || body.bytes().any(|b| matches!(b,0..=8|11..=31|127))
    {
        return Err(Error::Invalid);
    }
    Ok(json!({"id":ID,"name":title,"message":body}))
}
pub fn health(plan: &mut Plan, dir: &Path, local: &Value) -> Result<()> {
    let desired = fields(include_str!("../../prompts/board-health.md"))?;
    sync(plan, dir, local, desired, "board-health")
}
pub fn sync(
    plan: &mut Plan,
    dir: &Path,
    local: &Value,
    desired: Value,
    source: &str,
) -> Result<()> {
    let id = desired["id"].as_str().ok_or(Error::Invalid)?.to_owned();
    let mut owned = None;
    if let Some(entries) = local.get("prompts") {
        for p in entries.as_array().ok_or(Error::Invalid)? {
            if !p.is_object()
                || ["id", "name", "message"]
                    .iter()
                    .any(|k| p.get(k).is_some_and(|v| !v.is_string()))
            {
                return Err(Error::Invalid);
            }
            if p["id"] == id {
                if owned.replace(p).is_some() {
                    return Err(Error::Ambiguous);
                }
            } else if p["name"] == desired["name"] {
                return Err(Error::Conflict);
            }
        }
    } else {
        let parent = dir.join(".kangentic");
        match fs::symlink_metadata(&parent) {
            Ok(m) if m.is_dir() => {
                if config::optional(&parent.join("config.json"))?
                    .get("boardPrompts")
                    .is_some()
                {
                    return Err(Error::Legacy);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(Error::Invalid),
        }
    }
    let current = owned.map(|p| {
        let mut v = json!({"id":id});
        for key in ["name", "message"] {
            if let Some(s) = p.get(key) {
                v[key] = s.clone();
            }
        }
        v
    });
    if owned.is_some_and(|p| id != ID || p.get("starter").is_some())
        && current.as_ref() != Some(&desired)
    {
        return Err(Error::Conflict);
    }
    plan.propose(&id, "prompts", current.as_ref(), desired, source);
    Ok(())
}

#[test]
fn limits() {
    for body in [String::new(), "a\x01b".into(), "😀".repeat(10001)] {
        assert!(fields(&format!("# Test\n{body}")).is_err());
    }
    assert!(fields(&format!("# Test\n{}", "😀".repeat(10000))).is_ok());
}
