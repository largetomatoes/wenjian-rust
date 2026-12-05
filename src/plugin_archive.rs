use crate::store::{Result, Store, clock_ms};
use rusqlite::{Connection, OptionalExtension, params};

pub(crate) fn migrate(db: &Connection) -> Result<()> {
    db.execute_batch(
        "BEGIN IMMEDIATE;
         ALTER TABLE cards ADD COLUMN plugin_archived_at INTEGER;
         ALTER TABLE books ADD COLUMN plugin_archived_at INTEGER;
         ALTER TABLE book_folders ADD COLUMN plugin_archived_at INTEGER;
         ALTER TABLE reading_boards ADD COLUMN plugin_archived_at INTEGER;
         ALTER TABLE marks ADD COLUMN plugin_archived_at INTEGER;
         ALTER TABLE articles ADD COLUMN plugin_archived_at INTEGER;
         PRAGMA user_version=30;
         COMMIT;",
    )?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Question,
    Card,
    Book,
    Folder,
    ReadingNote,
    Annotation,
    Article,
}

pub(crate) const KINDS: [Kind; 7] = [
    Kind::Question,
    Kind::Card,
    Kind::Book,
    Kind::Folder,
    Kind::ReadingNote,
    Kind::Annotation,
    Kind::Article,
];
pub(crate) const PAGE: usize = 80;

impl Kind {
    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Question => "问题、回答与交叉思考",
            Self::Card => "卡片集",
            Self::Book => "图书与文献",
            Self::Folder => "图书文件夹",
            Self::ReadingNote => "书内笔记",
            Self::Annotation => "高亮、摘录与过程笔记",
            Self::Article => "文稿",
        }
    }

    fn table(self) -> &'static str {
        match self {
            Self::Question => "questions",
            Self::Card => "cards",
            Self::Book => "books",
            Self::Folder => "book_folders",
            Self::ReadingNote => "reading_boards",
            Self::Annotation => "marks",
            Self::Article => "articles",
        }
    }

    fn rows(self) -> &'static str {
        match self {
            Self::Question => "SELECT q.id,v.title,COALESCE(pv.title,''),a.archived_at
                FROM questions q JOIN question_versions v ON v.question_id=q.id AND v.version=q.version
             LEFT JOIN questions p ON p.id=q.parent_id LEFT JOIN question_versions pv ON pv.question_id=p.id AND pv.version=p.version
                LEFT JOIN archived_questions a ON a.id=q.id WHERE a.id IS NULL OR a.archive_root=q.id",
            Self::Card => "SELECT c.id,COALESCE(NULLIF(trim(json_extract(COALESCE(d.data,c.data),'$.thought')),''),
                NULLIF(trim(json_extract(COALESCE(d.data,c.data),'$.quote')),''),'空卡片'),'',c.plugin_archived_at
                FROM cards c LEFT JOIN card_drafts d ON d.card_id=c.id",
            Self::Book => "SELECT b.id,b.title,COALESCE(f.name,b.author),b.plugin_archived_at
                FROM books b LEFT JOIN book_folders f ON f.id=b.folder_id",
            Self::Folder => "SELECT id,name,'',plugin_archived_at FROM book_folders",
            Self::ReadingNote => "SELECT n.id,COALESCE(NULLIF(trim(n.title),''),substr(COALESCE(n.draft,n.body),1,90)),b.title,n.plugin_archived_at
                FROM reading_boards n JOIN books b ON b.id=n.book_id",
            Self::Annotation => "SELECT m.id,COALESCE(NULLIF(p.body,''),NULLIF(z.comment,''),m.quote),b.title || ' · 第 ' || (m.page+1) || ' 处',m.plugin_archived_at
                FROM marks m JOIN books b ON b.id=m.book_id LEFT JOIN process_note_at_mark p ON p.mark_id=m.id
                LEFT JOIN zotero_annotations z ON z.mark_id=m.id
                WHERE NOT EXISTS(SELECT 1 FROM mark_segments s WHERE s.mark_id=m.id)
                  AND (p.note_id IS NULL OR p.note_id=m.id)",
            Self::Article => "SELECT id,COALESCE(NULLIF(trim(title),''),'未命名文稿'),'',plugin_archived_at FROM articles",
        }
    }
}

#[derive(Debug)]
pub(crate) struct Row {
    pub key: String,
    pub title: String,
    pub parent: String,
}

pub(crate) fn find(
    store: &Store,
    kind: Kind,
    archived: bool,
    query: &str,
    offset: usize,
) -> Result<Vec<Row>> {
    let sql = format!(
        "WITH items(key,title,context,archived) AS ({})
         SELECT CAST(key AS TEXT),substr(title,1,130),substr(context,1,130) FROM items
         WHERE (archived IS NOT NULL)=?1 AND instr(lower(title || ' ' || context),lower(?2))>0
         ORDER BY context COLLATE NOCASE,title COLLATE NOCASE,key LIMIT ?3 OFFSET ?4",
        kind.rows()
    );
    let mut statement = store.db.prepare(&sql)?;
    let rows = statement.query_map(params![archived, query.trim(), PAGE + 1, offset], |row| {
        Ok(Row {
            key: row.get(0)?,
            title: row.get(1)?,
            parent: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn change(store: &Store, kind: Kind, key: &str, archive: bool) -> Result<()> {
    if kind == Kind::Question {
        return if archive {
            store.archive_for_plugin(key.parse()?).map(|_| ())
        } else {
            store.restore_question_branch(key.parse()?)
        };
    }
    let timestamp = archive.then(clock_ms);
    let table = kind.table();
    let sql = if kind == Kind::Annotation {
        "WITH target(id) AS (SELECT COALESCE((SELECT root_id FROM mark_segments WHERE mark_id=?1),
                                             (SELECT note_id FROM process_note_at_mark WHERE mark_id=?1), ?1))
         UPDATE marks SET plugin_archived_at=?2 WHERE (id=(SELECT id FROM target)
         OR id IN (SELECT mark_id FROM process_note_at_mark WHERE note_id=(SELECT id FROM target))
         OR id IN (SELECT mark_id FROM mark_segments WHERE root_id=(SELECT id FROM target)))
         AND (plugin_archived_at IS NULL)=(?2 IS NOT NULL)"
            .into()
    } else {
        format!(
            "UPDATE {table} SET plugin_archived_at=?2 WHERE id=?1 AND (plugin_archived_at IS NULL)=(?2 IS NOT NULL)"
        )
    };
    if store.db.execute(&sql, params![key, timestamp])? == 0 {
        return Err("这条记录已找不到，请重新选择。".into());
    }
    Ok(())
}

pub(crate) fn archive_board(store: &Store, book: &str, board: Option<i64>) -> Result<()> {
    if let Some(id) = board {
        if store.db.execute("UPDATE reading_boards SET plugin_archived_at=?3 WHERE id=?2 AND book_id=?1 AND plugin_archived_at IS NULL",
            params![book,id,clock_ms()])? != 1 { return Err("这篇笔记已经移除或不属于当前书籍。".into()); }
        return Ok(());
    }
    let tx = store.db.unchecked_transaction()?;
    // Preserve the old default note as a recoverable record and leave an empty slot for writing.
    let archived: i64 = tx.query_row(
        "INSERT INTO reading_boards(book_id,title,body,draft,updated_at,plugin_archived_at)
         SELECT b.id,COALESCE(NULLIF(b.reading_note_title,''),'随读笔记'),COALESCE(n.body,''),d.body,
                COALESCE(d.updated_at,n.saved_at,?2),?2
         FROM books b LEFT JOIN boards n ON n.book_id=b.id LEFT JOIN drafts d ON d.book_id=b.id
         WHERE b.id=?1 AND (b.reading_note_title<>'' OR coalesce(n.body,'')<>'' OR coalesce(d.body,'')<>''
            OR EXISTS(SELECT 1 FROM board_versions WHERE book_id=?1)
            OR EXISTS(SELECT 1 FROM reading_note_questions WHERE book_id=?1 AND board_id=0)
            OR EXISTS(SELECT 1 FROM reading_note_topics WHERE book_id=?1 AND board_id=0)) RETURNING id",
        params![book,clock_ms()], |row| row.get(0),
    ).optional()?.ok_or("当前笔记为空。")?;
    tx.execute("INSERT INTO reading_board_history(board_id,body,saved_at) SELECT ?2,body,saved_at FROM board_versions WHERE book_id=?1 ORDER BY id", params![book,archived])?;
    tx.execute(
        "UPDATE reading_note_topics SET board_id=?2 WHERE book_id=?1 AND board_id=0",
        params![book, archived],
    )?;
    tx.execute(
        "UPDATE reading_note_questions SET board_id=?2 WHERE book_id=?1 AND board_id=0",
        params![book, archived],
    )?;
    for table in ["board_versions", "drafts", "boards"] {
        tx.execute(&format!("DELETE FROM {table} WHERE book_id=?1"), [book])?;
    }
    tx.execute("UPDATE books SET reading_note_title='' WHERE id=?1", [book])?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Anchor, BookFormat};

    #[test]
    fn native_archive_keeps_records_files_and_links_for_restoration() -> Result<()> {
        use std::{fs, path::Path};
        let root = std::env::temp_dir().join(format!(
            "wenjian-plugin-test-{}-{}",
            std::process::id(),
            clock_ms()
        ));
        let outcome = (|| -> Result<()> {
            let mut store = Store::open(&root)?;
            let folder = store.create_book_folder("考证")?;
            let book =
                store.import_book_in(Path::new("tests/fixtures/reading.pdf"), Some(folder))?;
            let board = store.blank_reading_board(&book)?;
            let page = store.create_question(None, "根问题")?;
            let child = store.create_question(Some(page), "分支")?;
            store.link_reading_note(&book, Some(board), child)?;
            let anchor = Anchor {
                page: 0,
                start: 0,
                len: 6,
                quote: "Page 1".into(),
                rects: Vec::new(),
            };
            let marks = store.add_highlight_segments(
                &book,
                anchor.clone(),
                vec![Anchor {
                    page: 1,
                    ..anchor.clone()
                }],
            )?;
            let note = store.create_process_note(&book, anchor, "保留自己的批注")?;
            let card = store.create_card(&crate::cards::Content {
                thought: "一个想法".into(),
                ..Default::default()
            })?;
            let article = store.new_article()?;
            let ids = [
                (Kind::Question, child.to_string()),
                (Kind::Card, card.to_string()),
                (Kind::Book, book.clone()),
                (Kind::Folder, folder.to_string()),
                (Kind::ReadingNote, board.to_string()),
                (Kind::Annotation, marks[0].id.to_string()),
                (Kind::Article, article.to_string()),
            ];
            for (kind, key) in &ids {
                assert!(
                    find(&store, *kind, false, "", 0)?
                        .iter()
                        .any(|row| &row.key == key)
                );
                change(&store, *kind, key, true)?;
                assert!(
                    find(&store, *kind, true, "", 0)?
                        .iter()
                        .any(|row| &row.key == key)
                );
            }
            assert!(store.books()?.is_empty());
            assert!(store.book_folders()?.is_empty());
            assert_eq!(store.card_count()?, 0);
            assert!(store.article_headings()?.is_empty());
            assert!(store.marks(&book, 0)?.is_empty());
            assert!(store.marks(&book, 1)?.is_empty());
            assert!(
                store
                    .page_highlights(&book, 0)?
                    .iter()
                    .any(|mark| mark.id == note.id)
            );
            assert!(store.book_path(&book, BookFormat::Pdf)?.is_file());
            assert!(store.reading_mark(marks[0].id)?.is_some());
            for (kind, key) in &ids {
                change(&store, *kind, key, false)?;
            }
            assert_eq!(store.books()?[0].folder, Some(folder));
            assert_eq!(store.linked_reading_notes(child)?[0].id, Some(board));
            assert_eq!(store.marks(&book, 1)?[0].id, marks[1].id);
            assert_eq!(store.card_count()?, 1);
            assert_eq!(store.article_headings()?[0].id, article);

            // Old notes occupied an unnamed slot. Recovering one must not overwrite
            // the new draft written to that slot after deletion.
            store.save_board(&book, "旧版本")?;
            store.save_board(&book, "已保存正文")?;
            store.draft(&book, "旧草稿")?;
            store.add_reading_note_topic(&book, None, "原主题")?;
            store.link_reading_note(&book, None, page)?;
            archive_board(&store, &book, None)?;
            assert!(store.default_board(&book)?.body.is_empty());
            assert!(store.linked_reading_notes(page)?.is_empty());
            store.draft(&book, "新笔记草稿")?;
            let rows = find(&store, Kind::ReadingNote, true, "", 0)?;
            let key = &rows.first().ok_or("missing archived default note")?.key;
            let restored = key.parse()?;
            change(&store, Kind::ReadingNote, key, false)?;
            let (_, _, old) = crate::reading_boards::read(&store.db, restored)?;
            assert_eq!(old.body, "旧草稿");
            assert!(old.is_draft);
            let history: String = store.db.query_row(
                "SELECT body FROM reading_board_history WHERE board_id=?1",
                [restored],
                |row| row.get(0),
            )?;
            assert_eq!(history, "旧版本");
            assert_eq!(store.default_board(&book)?.body, "新笔记草稿");
            assert_eq!(
                store.reading_note_topics(&book, Some(restored))?,
                ["原主题"]
            );
            assert_eq!(store.linked_reading_notes(page)?[0].id, Some(restored));
            store.set_active_question_page(page)?;
            let next = store
                .archive_for_plugin(page)?
                .ok_or("missing replacement page")?;
            assert_ne!(next, page);
            assert_eq!(store.active_question_page()?, Some(next));
            assert!(store.is_question_archived(child)?);
            change(&store, Kind::Question, &page.to_string(), false)?;
            assert!(!store.is_question_archived(child)?);
            assert_eq!(store.question_root(child)?, page);
            Ok(())
        })();
        let _ = fs::remove_dir_all(root);
        outcome
    }
}
