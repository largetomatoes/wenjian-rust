use crate::store::{Result, Store, clock_ms};
use rusqlite::{OptionalExtension, Row, params};

#[derive(Default)]
pub struct Excerpt {
    pub book: String,
    pub author: String,
    pub chapter: String,
    pub locator: String,
    pub quote: String,
    pub interpretation: String,
}

impl Excerpt {
    pub fn validate(&self) -> Result<()> {
        if [&self.book, &self.quote, &self.interpretation]
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err("请填写书名、原文和你的理解。".into());
        }
        Ok(())
    }
}

impl Store {
    pub fn create_question_excerpt(&self, question: i64, excerpt: &Excerpt) -> Result<i64> {
        excerpt.validate()?;
        Ok(self.db.query_row(
            "INSERT INTO question_excerpts(question_id,book,author,chapter,locator,quote,interpretation,created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8) RETURNING id",
            params![question,excerpt.book.trim(),excerpt.author.trim(),excerpt.chapter.trim(),
                excerpt.locator.trim(),excerpt.quote.trim(),excerpt.interpretation.trim(),clock_ms()],
            |row| row.get(0),
        )?)
    }

    pub fn question_excerpts(&self, question: i64) -> Result<Vec<(i64, Excerpt)>> {
        let mut query = self.db.prepare_cached(
            "SELECT id,book,author,chapter,locator,substr(quote,1,150),''
             FROM question_excerpts WHERE question_id=?1 ORDER BY id",
        )?;
        let rows = query.query_map([question], |row| Ok((row.get(0)?, read(row)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn question_excerpt(&self, question: i64, id: i64) -> Result<(Excerpt, i64)> {
        self.db
            .query_row(
                "SELECT id,book,author,chapter,locator,quote,interpretation,created_at
             FROM question_excerpts WHERE question_id=?1 AND id=?2",
                params![question, id],
                |row| Ok((read(row)?, row.get(7)?)),
            )
            .optional()?
            .ok_or_else(|| "找不到这段摘录。".into())
    }
}

fn read(row: &Row<'_>) -> rusqlite::Result<Excerpt> {
    Ok(Excerpt {
        book: row.get(1)?,
        author: row.get(2)?,
        chapter: row.get(3)?,
        locator: row.get(4)?,
        quote: row.get(5)?,
        interpretation: row.get(6)?,
    })
}
