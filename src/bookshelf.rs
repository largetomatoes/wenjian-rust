use crate::store::{Result, Store};
use rusqlite::{Connection, params};

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE book_folders (
             id INTEGER PRIMARY KEY,
             name TEXT NOT NULL COLLATE NOCASE UNIQUE
         );
         ALTER TABLE books ADD COLUMN author TEXT NOT NULL DEFAULT '';
         ALTER TABLE books ADD COLUMN folder_id INTEGER REFERENCES book_folders(id);
         ALTER TABLE books ADD COLUMN finished INTEGER NOT NULL DEFAULT 0 CHECK (finished IN (0,1));
         PRAGMA user_version=9;
         COMMIT;",
    )?;
    Ok(())
}

#[derive(Clone)]
pub struct Folder {
    pub id: i64,
    pub name: String,
}

impl Store {
    pub fn book_folders(&self) -> Result<Vec<Folder>> {
        let mut sql = self
            .db
            .prepare_cached("SELECT id,name FROM book_folders WHERE plugin_archived_at IS NULL ORDER BY name COLLATE NOCASE,id")?;
        let rows = sql.query_map([], |row| {
            Ok(Folder {
                id: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_book_folder(&self, name: &str) -> Result<i64> {
        let name = checked(name, "文件夹名称", 80, false)?;
        let changed = self.db.execute(
            "INSERT INTO book_folders(name) VALUES (?1) ON CONFLICT(name) DO NOTHING",
            [name],
        )?;
        if changed == 0 {
            return Err("已有同名文件夹。".into());
        }
        Ok(self.db.last_insert_rowid())
    }

    pub fn rename_book_folder(&self, id: i64, name: &str) -> Result<()> {
        let name = checked(name, "文件夹名称", 80, false)?;
        if self.db.execute(
            "UPDATE book_folders SET name=?2 WHERE id=?1 AND NOT EXISTS
             (SELECT 1 FROM book_folders WHERE id!=?1 AND name=?2)",
            params![id, name],
        )? == 0
        {
            return Err("文件夹已不存在，或已有同名文件夹。".into());
        }
        Ok(())
    }

    pub fn edit_book(
        &self,
        id: &str,
        title: &str,
        author: &str,
        folder: Option<i64>,
    ) -> Result<()> {
        let title = checked(title, "书名", 300, false)?;
        let author = checked(author, "作者", 300, true)?;
        if self.db.execute(
            "UPDATE books SET title=?2,author=?3,folder_id=?4 WHERE id=?1",
            params![id, title, author, folder],
        )? == 0
        {
            return Err("未找到这本书。".into());
        }
        Ok(())
    }

    pub fn set_book_finished(&self, id: &str, finished: bool) -> Result<()> {
        if self.db.execute(
            "UPDATE books SET finished=?2 WHERE id=?1",
            params![id, finished],
        )? == 0
        {
            return Err("未找到这本书。".into());
        }
        Ok(())
    }

    pub fn move_book_to_folder(&self, id: &str, folder: Option<i64>) -> Result<()> {
        if self.db.execute(
            "UPDATE books SET folder_id=?2 WHERE id=?1",
            params![id, folder],
        )? == 0
        {
            return Err("未找到这本书。".into());
        }
        Ok(())
    }

    pub fn remove_book_folder(&self, id: i64) -> Result<()> {
        let transaction = self.db.unchecked_transaction()?;
        transaction.execute("UPDATE books SET folder_id=NULL WHERE folder_id=?1", [id])?;
        transaction.execute("DELETE FROM book_folders WHERE id=?1", [id])?;
        transaction.commit()?;
        Ok(())
    }
}

fn checked<'a>(value: &'a str, label: &str, max: usize, empty: bool) -> Result<&'a str> {
    let value = value.trim();
    if (!empty && value.is_empty())
        || value.chars().count() > max
        || value.chars().any(char::is_control)
    {
        return Err(format!("请填写有效的{label}（最多 {max} 字）。").into());
    }
    Ok(value)
}
