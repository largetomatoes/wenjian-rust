use crate::store::Result;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct Citation {
    pub id: i64,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<crate::library_search::Target>,
}

impl Citation {
    pub fn reading(id: i64, label: String) -> Self {
        Self {
            id,
            label,
            instance: Some(uuid::Uuid::new_v4().to_string()),
            selected_text: None,
            target: None,
        }
    }

    pub fn connection(id: i64, label: String) -> Self {
        Self {
            id,
            label,
            instance: None,
            selected_text: None,
            target: Some(crate::library_search::Target::Connection(id)),
        }
    }
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum Part {
    Text(String),
    Citation(Citation),
}

pub(crate) const FORMAT: &str = "\u{001e}wenjian-board-v1\n";

pub(crate) fn import_citations(body: &str, spans: &[(usize, usize, Citation)]) -> Result<String> {
    if spans.is_empty() {
        return Ok(body.to_owned());
    }
    let units: Vec<u16> = body.encode_utf16().collect();
    let mut parts = Vec::new();
    let mut last = 0;
    for (start, end, citation) in spans {
        if *start < last || *end <= *start || *end > units.len() {
            return Err("笔记引用的原位置无法可靠转换。".into());
        }
        let text = String::from_utf16(&units[last..*start])?;
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        parts.push(Part::Citation(citation.clone()));
        last = *end;
    }
    if last < units.len() {
        parts.push(Part::Text(String::from_utf16(&units[last..])?));
    }
    Ok(format!("{FORMAT}{}", serde_json::to_string(&parts)?))
}

pub(crate) fn stored_reading_citations(body: &str) -> Vec<Citation> {
    body.strip_prefix(FORMAT)
        .and_then(|body| serde_json::from_str::<Vec<Part>>(body).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|part| match part {
            Part::Citation(citation) if citation.target.is_none() => Some(citation),
            _ => None,
        })
        .collect()
}

pub(crate) fn searchable_text(body: &str) -> std::borrow::Cow<'_, str> {
    let Some(body) = body.strip_prefix(FORMAT) else {
        return body.into();
    };
    let Ok(parts) = serde_json::from_str::<Vec<Part>>(body) else {
        return "".into();
    };
    let mut text = String::new();
    for part in parts {
        match part {
            Part::Text(amount) => text.push_str(&amount),
            Part::Citation(citation) => text.push_str(&citation.label),
        }
    }
    text.into()
}

pub fn footnotes(
    body: &str,
    mut source: impl FnMut(&crate::library_search::Target) -> Result<String>,
) -> Result<String> {
    use crate::library_search::Target;
    let Some(payload) = body.strip_prefix(FORMAT) else {
        return Ok(body.to_owned());
    };
    let parts: Vec<Part> = serde_json::from_str(payload)?;
    let mut text = String::new();
    let mut ids = std::collections::HashMap::new();
    let mut references = Vec::new();
    for part in parts {
        match part {
            Part::Text(original) => text.push_str(&original),
            Part::Citation(cite) => {
                let target = cite.target.unwrap_or(Target::Reading(cite.id));
                let number = if let Some(number) = ids.get(&target) {
                    *number
                } else {
                    let number = references.len() + 1;
                    let description = source(&target)?;
                    ids.insert(target, number);
                    references.push(description);
                    number
                };
                text.push_str(&format!("[^wj-{number}]"));
            }
        }
    }
    if !references.is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
        for (index, note) in references.into_iter().enumerate() {
            let definition = note.split_whitespace().collect::<Vec<_>>().join(" ");
            text.push_str(&format!("[^wj-{}]: {definition}\n", index + 1));
        }
    }
    Ok(text)
}

