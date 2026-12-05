use crate::store::{Result, Store};
use rusqlite::Connection;

pub fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
      CREATE TABLE local_interface_flags (key TEXT PRIMARY KEY, value INTEGER NOT NULL);
      PRAGMA user_version=19;
      COMMIT;",
    )?;
    Ok(())
}

pub fn read_letter(store: &Store) -> Result<bool> {
    Ok(store
        .db
        .prepare_cached("SELECT 1 FROM local_interface_flags WHERE key='author-letter:2026-10'")?
        .exists([])?)
}

pub fn acknowledge_letter(store: &Store) -> Result<()> {
    store.db.execute(
        "INSERT OR IGNORE INTO local_interface_flags VALUES('author-letter:2026-10',1)",
        [],
    )?;
    Ok(())
}

