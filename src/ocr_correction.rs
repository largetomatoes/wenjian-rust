//! Reader-authored OCR corrections belong to the library, not the expendable
//! page cache. The original scan and previously quoted passages remain intact.
use crate::ocr_data::{Glyph, Line, OcrPage};
use crate::store::{Result, Store};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Prior {
    at: i64,
    line: usize,
    original: Line,
}

impl Store {
    pub fn has_corrections(&self, book: &str, page: usize) -> Result<bool> {
        if !self.db.table_exists(None, "ocr_corrections")? {
            return Ok(false);
        }
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM ocr_corrections WHERE book_id=?1 AND page=?2")?
            .exists(params![book, page])?)
    }

    pub fn corrected_page(&self, book: &str, page: usize) -> Result<Option<OcrPage>> {
        if !self.db.table_exists(None, "ocr_corrections")? {
            return Ok(None);
        }
        let data: Option<String> = self
            .db
            .query_row(
                "SELECT content FROM ocr_corrections WHERE book_id=?1 AND page=?2",
                params![book, page],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.as_deref().map(serde_json::from_str).transpose()?)
    }

    fn history(&self, book: &str, page: usize) -> Result<Vec<Prior>> {
        let data: Option<String> = self
            .db
            .query_row(
                "SELECT history FROM ocr_corrections WHERE book_id=?1 AND page=?2",
                params![book, page],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default())
    }

    fn record(&self, book: &str, page: usize, result: &OcrPage, history: &[Prior]) -> Result<()> {
        let content = serde_json::to_string(result)?;
        let history = serde_json::to_string(history)?;
        if content.len() > 4 * 1024 * 1024 || history.len() > 16 * 1024 * 1024 {
            return Err("本页校正记录超过容量，原记录已保留。".into());
        }
        self.db.execute("INSERT INTO ocr_corrections(book_id,page,content,history) VALUES (?1,?2,?3,?4)
          ON CONFLICT(book_id,page) DO UPDATE SET content=excluded.content,history=excluded.history",params![book,page,content,history])?;
        Ok(())
    }

    pub fn correct_ocr(
        &self,
        book: &str,
        page: usize,
        range: (usize, usize, usize),
        quoted: &str,
        replacement: &str,
    ) -> Result<OcrPage> {
        let tx = self.db.unchecked_transaction()?;
        let mut result = self.cached_ocr(book, page)?.ok_or("请先识别这一页。")?;
        let (line, start, end) = range;
        let current = result
            .lines
            .get_mut(line)
            .ok_or("选文已改变，请重新选择。")?;
        let corrected = replace(current, start, end, quoted, replacement)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS ocr_corrections(
            book_id TEXT NOT NULL REFERENCES books(id) ON DELETE CASCADE,
            page INTEGER NOT NULL CHECK(page>=0), content TEXT NOT NULL, history TEXT NOT NULL,
            PRIMARY KEY(book_id,page)) WITHOUT ROWID;",
        )?;
        let mut history = self.history(book, page)?;
        history.push(Prior {
            at: crate::store::clock_ms(),
            line,
            original: std::mem::replace(current, corrected),
        });
        self.record(book, page, &result, &history)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn undo_correction(&self, book: &str, page: usize) -> Result<OcrPage> {
        let tx = self.db.unchecked_transaction()?;
        let mut result = self
            .corrected_page(book, page)?
            .ok_or("本页没有可撤销的校正。")?;
        let mut history = self.history(book, page)?;
        let prior = history.pop().ok_or("找不到上一次校正。")?;
        *result
            .lines
            .get_mut(prior.line)
            .ok_or("校正记录位置无效。")? = prior.original;
        if history.is_empty() {
            // When restoring a backup there may be no device cache yet.
            self.cache_ocr(book, page, &result)?;
            tx.execute(
                "DELETE FROM ocr_corrections WHERE book_id=?1 AND page=?2",
                params![book, page],
            )?;
        } else {
            self.record(book, page, &result, &history)?;
        }
        tx.commit()?;
        Ok(result)
    }
}

fn replace(line: &Line, start: usize, end: usize, quoted: &str, replacement: &str) -> Result<Line> {
    if replacement.trim().is_empty()
        || replacement.chars().count() > 2048
        || replacement.chars().any(char::is_control)
    {
        return Err("请填写一行有效文字，最多 2048 字。".into());
    }
    let slice = line.glyphs.get(start..=end).ok_or("选字位置已失效。")?;
    let lo = slice.first().ok_or("找不到选区。")?.start;
    let hi = slice.last().ok_or("找不到选区。")?.end;
    if line.text.get(lo..hi) != Some(quoted) {
        return Err("识别结果已变化，请重新选字。".into());
    }
    let mut next = line.clone();
    next.text.replace_range(lo..hi, replacement);
    let letters: Vec<_> = replacement
        .char_indices()
        .filter(|(_, ch)| !ch.is_whitespace())
        .collect();
    let mut glyphs = Vec::new();
    for (i, &(offset, ch)) in letters.iter().enumerate() {
        // Preserve the exact glyph geometry for substitutions. When the user
        // adds or removes letters, interpolate only within the selected span.
        let count = letters.len();
        let mut bounds = slice[i * slice.len() / count].bounds;
        if count != slice.len() {
            let first = slice[0].bounds;
            let last = slice[slice.len() - 1].bounds;
            let dx = last.x - first.x;
            let dy = last.y - first.y;
            let mut area = first.union(last);
            if dy.abs() > dx.abs() {
                area.height /= count as f64;
                area.y += area.height * (if dy < 0. { count - 1 - i } else { i }) as f64;
            } else {
                area.width /= count as f64;
                area.x += area.width * (if dx < 0. { count - 1 - i } else { i }) as f64;
            }
            bounds = area;
        }
        glyphs.push(Glyph {
            start: lo + offset,
            end: lo + offset + ch.len_utf8(),
            bounds,
        });
    }
    let diff = replacement.len() as isize - (hi - lo) as isize;
    for glyph in &mut next.glyphs[end + 1..] {
        glyph.start = glyph
            .start
            .checked_add_signed(diff)
            .ok_or("校正位置无效。")?;
        glyph.end = glyph.end.checked_add_signed(diff).ok_or("校正位置无效。")?;
    }
    next.glyphs.splice(start..=end, glyphs);
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr_data::{CACHE_REVISION, PageRect};
    #[test]
    fn edits_survive_restore_without_cache_and_undo_preserves_geometry() -> Result<()> {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir)?;
        let root = dir.join("source");
        let s = Store::open(&root)?;
        let id = s.import_book(std::path::Path::new("tests/fixtures/reading.pdf"))?;
        let page = OcrPage {
            revision: CACHE_REVISION,
            lines: vec![Line {
                text: "想去读书".into(),
                bounds: PageRect::new(2., 4., 40., 10.),
                horizontal: [0., 1.],
                glyphs: (0..4)
                    .map(|i| Glyph {
                        start: i * 3,
                        end: i * 3 + 3,
                        bounds: PageRect::new(2. + 10. * i as f64, 4., 10., 10.),
                    })
                    .collect(),
            }],
        };
        s.cache_ocr(&id, 0, &page)?;
        let a = s.correct_ocr(&id, 0, (0, 1, 1), "去", "要再")?;
        assert_eq!(a.lines[0].text, "想要再读书");
        assert!(s.correct_ocr(&id, 0, (0, 1, 1), "去", "看").is_err());
        s.correct_ocr(&id, 0, (0, 3, 3), "读", "看")?;
        s.cache_ocr(&id, 0, &page)?;
        crate::backup::export(&root, &dir.join("archive"))?;
        crate::backup::restore_new(&dir.join("archive"), &dir.join("restored"))?;
        let new = Store::open(&dir.join("restored"))?;
        assert_eq!(new.cached_ocr(&id, 0)?.unwrap().lines[0].text, "想要再看书");
        assert_eq!(new.undo_correction(&id, 0)?.lines[0].text, "想要再读书");
        new.undo_correction(&id, 0)?;
        assert!(!new.has_corrections(&id, 0)?);
        assert_eq!(
            serde_json::to_string(&new.cached_ocr(&id, 0)?.unwrap())?,
            serde_json::to_string(&page)?
        );
        assert_eq!(s.cached_ocr(&id, 0)?.unwrap().lines[0].text, "想要再看书");
        drop((s, new));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
