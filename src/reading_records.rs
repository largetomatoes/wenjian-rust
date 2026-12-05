use crate::store::{DATABASE, Result, is_book_id};
use rusqlite::{Connection, OpenFlags, params_from_iter, types::Value};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

pub const PAGE_SIZE: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Highlight = 0,
    Excerpt = 1,
    Note = 2,
    Zotero = 3,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Note, Self::Excerpt, Self::Highlight, Self::Zotero];

    pub fn label(self) -> &'static str {
        match self {
            Self::Highlight => "高亮",
            Self::Excerpt => "摘录",
            Self::Note => "过程笔记",
            Self::Zotero => "Zotero 批注",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor(pub usize, pub i64);

#[derive(Clone)]
pub struct Filter {
    pub book: String,
    pub kind: Option<Kind>,
    pub location: Option<RangeInclusive<usize>>,
    pub query: String,
}

pub struct Row {
    pub cursor: Cursor,
    pub kind: Kind,
    pub quote: String,
    pub comment: String,
    pub created_at: i64,
}

pub struct Page {
    pub rows: Vec<Row>,
    pub next: Option<Cursor>,
}

pub struct Job(Receiver<Result<Page>>);

impl Job {
    pub fn start(root: PathBuf, filter: Filter, cursor: Option<Cursor>) -> Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("wenjian-reading-records".into())
            .spawn(move || {
                let _ = sender.send(find(&root, &filter, cursor));
            })?;
        Ok(Self(receiver))
    }

    pub fn poll(&self) -> Option<Result<Page>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("阅读记录查找中断，请重试。".into())),
        }
    }
}

const ROW_KIND: &str =
    "CASE WHEN z.mark_id IS NOT NULL THEN 3 WHEN p.mark_id IS NOT NULL THEN 2 ELSE m.kind END";
const COMMENT: &str = "COALESCE(p.body,z.comment,'')";

pub fn find(root: &Path, filter: &Filter, cursor: Option<Cursor>) -> Result<Page> {
    if !is_book_id(&filter.book) || filter.query.chars().count() > 160 {
        return Err("请选择书籍，并将查找词缩短到 160 字以内。".into());
    }
    let db = Connection::open_with_flags(root.join(DATABASE), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_millis(600))?;
    let mut sql = format!(
        "SELECT m.page,m.id,{ROW_KIND},substr(m.quote,1,140),substr({COMMENT},1,180),m.created_at
         FROM marks m LEFT JOIN process_note_at_mark p ON p.mark_id=m.id
         LEFT JOIN zotero_annotations z ON z.mark_id=m.id WHERE m.book_id=? AND m.plugin_archived_at IS NULL"
    );
    let mut args = vec![Value::Text(filter.book.clone())];
    if let Some(kind) = filter.kind {
        sql.push_str(&format!(" AND ({ROW_KIND})=?"));
        args.push(Value::Integer(kind as i64));
    }
    if let Some(range) = &filter.location {
        sql.push_str(" AND m.page BETWEEN ? AND ?");
        args.extend([
            i64::try_from(*range.start())?.into(),
            i64::try_from(*range.end())?.into(),
        ]);
    }
    if let Some(Cursor(page, id)) = cursor {
        sql.push_str(" AND (m.page,m.id)>(?,?)");
        args.extend([i64::try_from(page)?.into(), id.into()]);
    }
    for term in filter.query.split_whitespace() {
        sql.push_str(&format!(
            " AND (m.quote LIKE ? ESCAPE '\\' OR {COMMENT} LIKE ? ESCAPE '\\')"
        ));
        let escaped = term
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("%{escaped}%");
        args.extend([pattern.clone().into(), pattern.into()]);
    }
    sql.push_str(" ORDER BY m.page,m.id LIMIT ?");
    args.push(((PAGE_SIZE + 1) as i64).into());
    let mut statement = db.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(args), |row| {
        let kind = match row.get::<_, i64>(2)? {
            0 => Kind::Highlight,
            1 => Kind::Excerpt,
            2 => Kind::Note,
            3 => Kind::Zotero,
            _ => return Err(rusqlite::Error::InvalidQuery),
        };
        Ok(Row {
            cursor: Cursor(row.get(0)?, row.get(1)?),
            kind,
            quote: row.get(3)?,
            comment: row.get(4)?,
            created_at: row.get(5)?,
        })
    })?;
    let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let next = if rows.len() > PAGE_SIZE {
        rows.pop();
        rows.last().map(|row| row.cursor)
    } else {
        None
    };
    Ok(Page { rows, next })
}

pub fn pdf_pages(value: &str) -> Result<Option<RangeInclusive<usize>>> {
    let normalized: String = value
        .chars()
        .filter_map(|ch| match ch {
            '０'..='９' => char::from_u32(ch as u32 - '０' as u32 + '0' as u32),
            '\u{2013}' | '\u{2014}' | '\u{ff0d}' | '\u{81f3}' => Some('-'),
            ch if ch.is_whitespace() => None,
            ch => Some(ch),
        })
        .collect();
    if normalized.is_empty() {
        return Ok(None);
    }
    let (first, last) = normalized
        .split_once('-')
        .unwrap_or((&normalized, &normalized));
    let parse = |text: &str| {
        text.parse::<usize>()
            .ok()
            .and_then(|number| number.checked_sub(1))
    };
    match (parse(first), parse(last)) {
        (Some(first), Some(last)) if first <= last && last <= i64::MAX as usize => {
            Ok(Some(first..=last))
        }
        _ => Err("请输入页码，例如 12 或 12–24。".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_display_page_ranges_and_rejects_invalid_input() -> Result<()> {
        assert_eq!(pdf_pages("")?, None);
        assert_eq!(pdf_pages("１２ 至 １４")?, Some(11..=13));
        assert_eq!(pdf_pages("3")?, Some(2..=2));
        assert!(pdf_pages("0-4").is_err());
        assert!(pdf_pages("4-3").is_err());
        assert!(pdf_pages("4-9-12").is_err());
        Ok(())
    }
}
