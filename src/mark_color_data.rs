use crate::store::Result;
use rusqlite::{Connection, OptionalExtension, params};

pub const READER_OPACITY: f64 = 0.48;

pub const SWATCHES: [(&str, u32); 6] = [
    ("淡黄", 0xecd37a),
    ("浅绿", 0x9ccba5),
    ("浅蓝", 0x91bddb),
    ("浅紫", 0xbba4d4),
    ("浅橙", 0xe7b482),
    ("浅粉", 0xdda9bb),
];

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE marks ADD COLUMN color INTEGER NOT NULL DEFAULT 0 CHECK(color BETWEEN 0 AND 5);
         CREATE TABLE mark_color_preferences (
             process INTEGER PRIMARY KEY CHECK(process IN(0,1)),
             color INTEGER NOT NULL CHECK(color BETWEEN 0 AND 5)
         );
         PRAGMA user_version=17;
         COMMIT;",
    )?;
    Ok(())
}

pub fn preference(db: &Connection, process: bool) -> rusqlite::Result<usize> {
    Ok(db
        .query_row(
            "SELECT color FROM mark_color_preferences WHERE process=?1",
            [process],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default())
}

pub fn set_preference(db: &Connection, process: bool, index: usize) -> Result<()> {
    if index >= SWATCHES.len() {
        return Err("找不到该标记颜色。".into());
    }
    db.execute(
        "INSERT INTO mark_color_preferences(process,color) VALUES(?1,?2)
         ON CONFLICT(process) DO UPDATE SET color=excluded.color",
        params![process, index],
    )?;
    Ok(())
}

