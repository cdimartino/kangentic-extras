use super::*;
use crate::preview::Change;

pub(super) fn render(
    mut local: Value,
    changes: &[Change],
    workflow: bool,
    baseline: Option<&Value>,
) -> Result<Vec<u8>> {
    for change in changes {
        let prompt = change.field == "prompts";
        let rows = local
            .as_object_mut()
            .ok_or(Error::Invalid)?
            .entry(if prompt { "prompts" } else { "columns" })
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or(Error::Invalid)?;
        let idx = rows
            .iter()
            .position(|r| r["id"] == change.target)
            .unwrap_or_else(|| {
                rows.push(json!({"id":change.target}));
                rows.len() - 1
            });
        if prompt && change.delete && baseline.is_some() {
            rows.remove(idx);
            continue;
        }
        let row = rows[idx].as_object_mut().ok_or(Error::Invalid)?;
        if prompt
            && change.proposed["id"] == change.target
            && (change.target == "kextra-board-health"
                || change.target.starts_with("kextra-local-"))
        {
            for k in ["name", "message"] {
                if let Some(v) = change.proposed.get(k) {
                    row.insert(k.into(), v.clone());
                } else {
                    row.remove(k);
                }
            }
        } else if config::setting(&change.field, &change.proposed).is_ok() && !change.delete {
            row.insert(change.field.clone(), change.proposed.clone());
        } else if change.delete
            && baseline.is_some()
            && config::setting(&change.field, &change.proposed).is_ok()
        {
            row.remove(&change.field);
        } else if workflow && !prompt {
            let old = row.get(&change.field).and_then(Value::as_str).unwrap_or("");
            let value = if crate::workflow::surface(&change.field) {
                let replacement = if change.delete {
                    ""
                } else {
                    change.proposed.as_str().ok_or(Error::Invalid)?
                };
                let next = if let Some(current) = change.current.as_str() {
                    if !old.contains(current) {
                        return Err(Error::Stale);
                    }
                    old.replacen(current, replacement, 1)
                } else {
                    format!("{old}{replacement}")
                };
                (!next.is_empty() || !change.delete).then(|| json!(next))
            } else {
                (!change.delete).then(|| change.proposed.clone())
            };
            if let Some(v) = value {
                row.insert(change.field.clone(), v);
            } else {
                row.remove(&change.field);
            }
        } else {
            return Err(Error::Blocked);
        }
    }
    if let Some(original) = baseline
        && original.get("prompts").is_none()
        && local["prompts"].as_array().is_some_and(Vec::is_empty)
    {
        local
            .as_object_mut()
            .ok_or(Error::Invalid)?
            .remove("prompts");
    }
    if let Some(original) = baseline
        && changes.iter().any(|c| c.field != "prompts")
    {
        let prior = original["columns"].as_array();
        let rows = local["columns"].as_array_mut().ok_or(Error::Invalid)?;
        // Removing the last owned field must not create an empty override.
        rows.retain_mut(|row| {
            let Some(old) = prior.and_then(|cols| cols.iter().find(|v| v["id"] == row["id"]))
            else {
                return row.as_object().is_some_and(|r| r.len() > 1);
            };
            for change in changes
                .iter()
                .filter(|c| c.delete && crate::workflow::surface(&c.field))
            {
                if row["id"] == change.target
                    && old[&change.field] == ""
                    && row.get(&change.field).is_none()
                {
                    row[&change.field] = json!("")
                }
            }
            true
        });
        if rows.is_empty() && prior.is_none() {
            local
                .as_object_mut()
                .ok_or(Error::Invalid)?
                .remove("columns");
        }
    }
    let mut bytes = serde_json::to_vec_pretty(&local).map_err(|_| Error::Invalid)?;
    bytes.push(b'\n');
    if bytes.len() as u64 > files::LIMIT {
        return Err(Error::Invalid);
    }
    Ok(bytes)
}

/// Validate each managed field independently of the serialized byte digest.
/// A rollback's authoritative postcondition is the entire original file.
pub(super) fn verify(preview: &Value, bytes: Option<&[u8]>) -> Result<()> {
    if preview.get("restore").is_some() {
        return Ok(());
    }
    let report: Preview = serde_json::from_value(preview.clone()).map_err(|_| Error::Recovery)?;
    let local: Value = bytes
        .map(config::parse)
        .transpose()?
        .unwrap_or_else(|| json!({}));
    for change in &report.changes {
        let prompt = change.field == "prompts";
        let row = local[if prompt { "prompts" } else { "columns" }]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["id"] == change.target));
        let actual = row.and_then(|r| r.get(&change.field));
        let matches = if prompt && change.delete {
            row.is_none()
        } else if prompt {
            row.is_some_and(|r| {
                ["id", "name", "message"]
                    .iter()
                    .all(|k| r.get(*k) == change.proposed.get(*k))
            })
        } else if crate::workflow::surface(&change.field) {
            let text = actual.and_then(Value::as_str).unwrap_or_default();
            let (managed, _) = crate::workflow::section(text)?;
            managed.as_ref() == (!change.delete).then_some(&change.proposed)
        } else {
            actual == (!change.delete).then_some(&change.proposed)
        };
        if !matches {
            return Err(Error::Recovery);
        }
    }
    Ok(())
}

// Compare decimal values before and after serde_json conversion. Formatting
// differences (e.g. 1.00 vs 1.0) are harmless, rounded digits are not.
fn decimal(token: &str) -> Result<(bool, String, i64)> {
    let (mantissa, exponent) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
    let power = exponent.parse::<i32>().map_err(|_| Error::Invalid)?;
    let (whole, fraction) = mantissa
        .trim_start_matches('-')
        .split_once('.')
        .unwrap_or((mantissa.trim_start_matches('-'), ""));
    let digits = format!("{whole}{fraction}");
    let significant = digits.trim_end_matches('0');
    let scale = i64::from(power) + whole.len() as i64 - significant.len() as i64;
    Ok((
        token.starts_with('-'),
        significant.trim_start_matches('0').into(),
        if significant.is_empty() { 0 } else { scale },
    ))
}

/// Scan only already validated JSON, skipping escaped contents of strings.
pub(super) fn check_numbers(bytes: &[u8]) -> Result<()> {
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'-' | b'0'..=b'9' => {
                let start = i;
                while i < bytes.len()
                    && matches!(bytes[i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    i += 1;
                }
                let token = std::str::from_utf8(&bytes[start..i]).map_err(|_| Error::Invalid)?;
                let number: serde_json::Number =
                    serde_json::from_str(token).map_err(|_| Error::Invalid)?;
                let output = number.to_string();
                if output != token && decimal(token)? != decimal(&output)? {
                    return Err(Error::Invalid);
                }
            }
            _ => i += 1,
        }
    }
    Ok(())
}
