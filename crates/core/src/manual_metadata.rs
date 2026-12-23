//! Hand corrections (`inventory_works.manual_json`) laid over what scans and providers found
//! (`editorial_json`).
//!
//! A correction only holds what a person decided. A field left empty in the editor because nothing
//! was known is **not stored**, so what is found later shows up. A field emptied although something
//! was known is stored empty and named in `cleared_fields`, so it stays empty.

use crate::database::{query, query_as};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

const CLEARED: &str = "cleared_fields";

/// Nothing to show: `null`, blank text, empty list or object.
fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

/// Whether the editor's padlock on a field, or on its group, covers `field`.
pub(crate) fn field_locked(locked_fields: &[String], field: &str) -> bool {
    let group = match field {
        "title" | "original_title" | "sort_title" => "title",
        "plot" | "outline" | "tagline" => "plot",
        "directors" | "writers" | "actors" | "crewCredits" => "people",
        other => other,
    };
    locked_fields
        .iter()
        .any(|locked| locked.eq_ignore_ascii_case(field) || locked.eq_ignore_ascii_case(group))
}

fn names(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// Replaces in `metadata` the fields corrected by hand.
pub(crate) fn overlay(metadata: &mut Value, manual: &Value) {
    let (Some(target), Some(fields)) = (metadata.as_object_mut(), manual.as_object()) else {
        return;
    };
    let cleared = names(fields.get(CLEARED));
    for (key, value) in fields {
        if key == CLEARED {
            continue;
        }
        if cleared.contains(key) {
            // Callers know a missing text or object as `null`.
            let shown = if value.is_array() {
                json!([])
            } else {
                Value::Null
            };
            target.insert(key.clone(), shown);
        } else if !value.is_null() {
            target.insert(key.clone(), value.clone());
        }
    }
}

/// [`overlay`] from the stored text of a correction, absent or unreadable included.
pub(crate) fn overlay_text(metadata: &mut Value, manual: Option<&str>) {
    if let Some(manual) = manual.and_then(|text| serde_json::from_str(text).ok()) {
        overlay(metadata, &manual);
    }
}

/// What to store for the fields sent by the editor, given what is known without them.
/// `untouched` fields were not part of this edit: empty, they are simply not corrected.
pub(crate) fn to_store(
    mut fields: Map<String, Value>,
    editorial: &Value,
    locked_fields: &[String],
    untouched: &[&str],
) -> Value {
    let mut cleared = BTreeSet::new();
    fields.retain(|key, value| {
        if !is_empty(value) || key == "locked_fields" {
            return true;
        }
        let known = editorial.get(key).is_some_and(|found| !is_empty(found));
        if untouched.contains(&key.as_str()) || !(known || field_locked(locked_fields, key)) {
            return false;
        }
        // SQL reads corrections with `COALESCE(manual, editorial)`: an empty value of the right
        // type counts as a correction there, `null` does not.
        if value.is_null() {
            match editorial.get(key) {
                Some(Value::Object(_)) => *value = json!({}),
                Some(Value::Array(_)) => *value = json!([]),
                Some(Value::Number(_)) => {}
                _ => *value = json!(""),
            }
        }
        cleared.insert(key.clone());
        true
    });
    fields.insert(CLEARED.into(), json!(cleared));
    Value::Object(fields)
}

/// Removes the empty fields of corrections saved before `cleared_fields` existed: whether they had
/// been emptied on purpose was not recorded, and they hid everything found since. Runs at start-up
/// and leaves alone the corrections without any empty field.
pub(crate) async fn clean_previous(conn: &mut sqlx::AnyConnection) -> Result<u64, sqlx::Error> {
    const BATCH: i64 = 250;
    let mut last = String::new();
    let mut cleaned = 0;
    loop {
        let rows: Vec<(String, String)> = query_as(
            "SELECT id,manual_json FROM inventory_works WHERE id>? AND manual_json IS NOT NULL \
             AND instr(manual_json,'\"cleared_fields\":')=0 ORDER BY id LIMIT ?",
        )
        .bind(&last)
        .bind(BATCH)
        .fetch_all(&mut *conn)
        .await?;
        let Some((id, _)) = rows.last() else { break };
        last = id.clone();
        for (id, manual) in rows {
            let Ok(Value::Object(mut fields)) = serde_json::from_str::<Value>(&manual) else {
                continue;
            };
            let locked_fields = names(fields.get("locked_fields"));
            let before = fields.len();
            let mut cleared = BTreeSet::new();
            fields.retain(|key, value| {
                if !is_empty(value) || key == "locked_fields" {
                    return true;
                }
                // The padlock was a decision: this field was meant to stay as it is.
                let kept = !value.is_null() && field_locked(&locked_fields, key);
                if kept {
                    cleared.insert(key.clone());
                }
                kept
            });
            // Nothing to clean: a correction is only rewritten when it has to be.
            if fields.len() == before && cleared.is_empty() {
                continue;
            }
            fields.insert(CLEARED.into(), json!(cleared));
            query("UPDATE inventory_works SET manual_json=? WHERE id=?")
                .bind(Value::Object(fields).to_string())
                .bind(&id)
                .execute(&mut *conn)
                .await?;
            crate::consolidation::sync_work_summary_tx(conn, &id).await?;
            cleaned += 1;
        }
    }
    if cleaned > 0 {
        crate::inventory::bump_shared_generation(conn).await?;
    }
    Ok(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(sent: Value, editorial: &Value, locked: &[&str], untouched: &[&str]) -> Value {
        let locked: Vec<String> = locked.iter().map(|s| (*s).to_owned()).collect();
        to_store(
            sent.as_object().unwrap().clone(),
            editorial,
            &locked,
            untouched,
        )
    }
    fn shown(editorial: &Value, manual: &Value) -> Value {
        let mut metadata = editorial.clone();
        overlay(&mut metadata, manual);
        metadata
    }

    #[test]
    fn what_was_unknown_when_editing_appears_once_found() {
        let sent = json!({"title":"Corrigé","plot":"","mpaa":null,"genres":[],"collection":null,"rating":null,"locked_fields":[]});
        let manual = stored(sent, &json!({}), &[], &[]);
        assert_eq!(
            manual,
            json!({"title":"Corrigé","locked_fields":[],"cleared_fields":[]})
        );
        let found = json!({"title":"X","plot":"Trouvé","mpaa":"12","genres":["Drame"],"collection":{"id":"1"},"rating":7.5});
        let result = shown(&found, &manual);
        assert_eq!(result["title"], "Corrigé");
        for key in ["plot", "mpaa", "genres", "collection", "rating"] {
            assert_eq!(result[key], found[key], "{key}");
        }
        assert!(result.get("cleared_fields").is_none());
    }

    #[test]
    fn what_was_emptied_on_purpose_stays_empty_even_after_a_second_edit() {
        let found = json!({"plot":"Trouvé","mpaa":"12","genres":["Drame"],"collection":{"id":"1"},"rating":7.5});
        let sent = json!({"plot":"","mpaa":null,"genres":[],"collection":null,"rating":null});
        let manual = stored(sent.clone(), &found, &[], &[]);
        assert_eq!(
            manual["mpaa"], "",
            "SQL must see a correction, not an absence"
        );
        assert_eq!(manual["collection"], json!({}));
        assert_eq!(
            shown(&found, &manual),
            json!({"plot":null,"mpaa":null,"genres":[],"collection":null,"rating":null})
        );
        assert_eq!(stored(sent, &found, &[], &[]), manual);
    }

    #[test]
    fn a_locked_empty_field_is_kept_and_an_untouched_one_is_not_a_correction() {
        let manual = stored(
            json!({"tags":[],"directors":[],"plot":null}),
            &json!({"plot":"Trouvé"}),
            &["tags", "people"],
            &["plot"],
        );
        assert_eq!(manual["cleared_fields"], json!(["directors", "tags"]));
        assert!(manual.get("plot").is_none());
        assert_eq!(
            shown(&json!({"tags":["a"],"plot":"Trouvé"}), &manual)["tags"],
            json!([])
        );
    }

    #[test]
    fn a_correction_written_by_an_extension_or_an_older_core_is_understood() {
        let found = json!({"plot":"Trouvé","genres":["Drame"]});
        assert_eq!(
            shown(&found, &json!({"plot":null,"genres":["Action"]})),
            json!({"plot":"Trouvé","genres":["Action"]})
        );
        let mut metadata = found.clone();
        overlay_text(&mut metadata, None);
        overlay_text(&mut metadata, Some("not json"));
        assert_eq!(metadata, found);
    }
}
