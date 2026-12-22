mod anchors;
mod archive;

use crate::store::{BookFormat, Result, Store};
use objc2::MainThreadMarker;
use objc2_foundation::{NSISO8601DateFormatOptions, NSISO8601DateFormatter};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::BufReader;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

type Ids = HashMap<String, i64>;
type Books = HashMap<String, (String, BookFormat)>;
type Counts = BTreeMap<&'static str, usize>;
type Originals<'a> = &'a [Value];

fn items(value: &Value) -> Originals<'_> {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn first<'a>(a: &'a str, b: &'a str) -> &'a str {
    if a.trim().is_empty() { b } else { a }
}
fn id(value: &Value) -> &str {
    text(&value["id"])
}
fn date_text(value: &Value) -> &str {
    first(
        text(&value["modifiedAt"]),
        first(text(&value["at"]), text(&value["addedAt"])),
    )
}

struct Times {
    iso: objc2::rc::Retained<NSISO8601DateFormatter>,
    fractional: objc2::rc::Retained<NSISO8601DateFormatter>,
}
impl Times {
    fn new() -> Self {
        let iso = NSISO8601DateFormatter::new();
        let fractional = NSISO8601DateFormatter::new();
        fractional.setFormatOptions(
            NSISO8601DateFormatOptions::WithInternetDateTime
                | NSISO8601DateFormatOptions::WithFractionalSeconds,
        );
        Self { iso, fractional }
    }
    fn ms(&self, value: &str) -> i64 {
        let v = crate::app::ns(value);
        self.fractional
            .dateFromString(&v)
            .or_else(|| self.iso.dateFromString(&v))
            .map_or(0, |d| (d.timeIntervalSince1970() * 1000.0).round() as i64)
    }
}

pub fn migrate(m: MainThreadMarker, source: &Path, output: &Path) -> Result<()> {
    let source = source.canonicalize()?;
    let parent = output
        .parent()
        .ok_or("新资料库需要父目录。")?
        .canonicalize()?;
    if parent.starts_with(&source) {
        return Err("请选择原版副本之外的目录。".into());
    }
    let input: Value =
        serde_json::from_reader(BufReader::new(File::open(source.join("transfer.json"))?))?;
    if items(&input["data"]["notes"]).is_empty() || !input["drafts"].is_object() {
        return Err("缺少已验证的原版资料与草稿快照。".into());
    }
    fs::DirBuilder::new().mode(0o700).create(output)?;
    let result = run(m, &source, output, &input);
    if result.is_err() {
        // This directory was created by this command and contains only staged copies.
        fs::remove_dir_all(output)?;
    }
    let counts = result?;
    println!("{}", serde_json::to_string_pretty(&counts)?);
    Ok(())
}

pub fn migrate_backup(m: MainThreadMarker, source: &Path, output: &Path) -> Result<()> {
    let parent = output.parent().ok_or("新资料库需要父目录。")?.canonicalize()?;
    let name = output.file_name().ok_or("请选择一个新的资料库名称。")?;
    let output = parent.join(name);
    if output.symlink_metadata().is_ok() {
        return Err("请选择一个尚未存在的资料库目录。".into());
    }
    let stage = parent.join(format!(".wenjian-legacy-{}", uuid::Uuid::new_v4().simple()));
    crate::portable_fs::private_dir(&stage, false)?;
    let outcome = (|| -> Result<Counts> {
        let input = archive::unpack(source, &stage)?;
        let result = stage.join("converted");
        crate::portable_fs::private_dir(&result, false)?;
        let counts = run(m, &stage, &result, &input)?;
        crate::backup::db_book_files(&result.join(crate::store::DATABASE))?;
        crate::portable_fs::publish_new(&result, &output)?;
        Ok(counts)
    })();
    // The stage has a per-operation random name under the selected parent.
    let _ = fs::remove_dir_all(&stage);
    println!("{}", serde_json::to_string(&outcome?)?);
    Ok(())
}

fn run(m: MainThreadMarker, source: &Path, output: &Path, input: &Value) -> Result<Counts> {
    let data = &input["data"];
    let drafts = &input["drafts"];
    let mut counts = Counts::new();
    let times = Times::new();
    let mut store = Store::open(output)?;
    let books = import_books(&store, &source.join("library"), data, &mut counts)?;
    let files = store
        .books()?
        .into_iter()
        .map(|book| {
            let path = store.book_path(&book.id, book.format)?;
            Ok((book.id, (path, book.format)))
        })
        .collect::<Result<HashMap<_, _>>>()?;
    let mut resolver = anchors::Resolver::new(m, files, &source.join("ocr-pages.jsonl"))?;
    let tx = store.db.transaction()?;
    tx.execute_batch(
        "CREATE TABLE legacy_migration_records (
        collection TEXT NOT NULL, legacy_id TEXT NOT NULL, native_id TEXT, original TEXT NOT NULL,
        PRIMARY KEY (collection,legacy_id)
    ) WITHOUT ROWID;
    CREATE TABLE legacy_migration_anchors (
        mark_id INTEGER PRIMARY KEY REFERENCES marks(id), quality TEXT NOT NULL
    );",
    )?;
    let questions = import_questions(&tx, data, &times, &mut counts)?;
    let reading = import_marks(
        &tx,
        data,
        &books,
        &questions,
        &mut resolver,
        &times,
        &mut counts,
    )?;
    let boards = import_boards(
        &tx,
        data,
        drafts,
        &books,
        &questions,
        &reading,
        &mut resolver,
        &times,
        &mut counts,
    )?;
    import_other(&tx, data, drafts, &questions, &boards, &times, &mut counts)?;
    for (k, v) in data.as_object().ok_or("原版笔记格式不正确。")? {
        if let Some(values) = v.as_array() {
            for (rank, value) in values.iter().enumerate() {
                let key = if id(value).is_empty() {
                    rank.to_string()
                } else {
                    id(value).to_owned()
                };
                let native = match k.as_str() {
                    "notes" | "crossThoughts" => questions.get(&key).map(ToString::to_string),
                    "libraryBooks" => books.get(&key).map(|(native, _)| native.to_owned()),
                    "questionPages" => questions
                        .get(text(&value["rootId"]))
                        .map(ToString::to_string),
                    "libraryHighlights" | "readingNotes" => {
                        reading.get(&key).map(ToString::to_string)
                    }
                    "bookThoughts" => boards.get(&key).map(ToString::to_string),
                    _ => None,
                };
                archive_row(&tx, k, &key, native.as_deref(), value)?;
            }
        } else {
            archive_row(&tx, "notebook_metadata", k, None, v)?;
        }
    }
    for (key, v) in drafts.as_object().ok_or("原版草稿格式不正确。")? {
        archive_row(&tx, "drafts", key, None, v)?;
    }
    counts.insert("draft_buckets_preserved", drafts.as_object().unwrap().len());
    if tx.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err("迁移结果存在无效链接。".into());
    }
    tx.commit()?;
    let check: String = store
        .db
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err("迁移资料的完整性核对失败。".into());
    }
    store.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    Ok(counts)
}

fn archive_row(
    db: &Connection,
    group: &str,
    id: &str,
    native_id: Option<&str>,
    value: &Value,
) -> Result<()> {
    db.execute(
        "INSERT INTO legacy_migration_records VALUES(?1,?2,?3,?4)",
        params![group, id, native_id, serde_json::to_string(value)?],
    )?;
    Ok(())
}

fn import_books(store: &Store, source: &Path, data: &Value, counts: &mut Counts) -> Result<Books> {
    let mut folders = Ids::new();
    for folder in items(&data["libraryFolders"]) {
        let native = store.create_book_folder(text(&folder["name"]))?;
        folders.insert(id(folder).to_owned(), native);
    }
    counts.insert("folders", folders.len());
    let mut mapped = Books::new();
    for old in items(&data["libraryBooks"]) {
        let Some(format) = BookFormat::parse(text(&old["format"])) else {
            *counts.entry("catalog_only").or_default() += 1;
            continue;
        };
        let name = text(&old["storedFile"]);
        let local = Path::new(name);
        if name.is_empty()
            || local.file_name().and_then(|part| part.to_str()) != Some(name)
            || BookFormat::from_path(local) != Some(format)
        {
            return Err("原版书籍的保存路径不正确。".into());
        }
        let book = source.join(local);
        if !book.symlink_metadata()?.is_file() {
            return Err("原版副本缺少普通书籍文件。".into());
        }
        let title = first(text(&old["display"]["title"]), text(&old["title"]));
        let author = first(text(&old["display"]["author"]), text(&old["author"]));
        let folder = folders.get(text(&old["folderId"])).copied();
        let native = store.import_with_metadata(&book, folder, Some((title, author)))?;
        if crate::store::digest_file(&book)? != native
            || crate::store::digest_file(&store.book_path(&native, format)?)? != native
        {
            return Err("书籍原件与副本校验不一致。".into());
        }
        if mapped.values().any(|(file, _)| file == &native) {
            *counts.entry("identical_books").or_default() += 1;
        } else {
            store.set_book_finished(
                &native,
                old["readingCompletion"]["finished"]
                    .as_bool()
                    .unwrap_or(false),
            )?;
            if format == BookFormat::Pdf {
                let progress = &old["progress"];
                let page = progress["page"].as_u64().unwrap_or(1).saturating_sub(1);
                store.position(&native, page as usize, 0)?;
                for chapter in items(&old["pdfChapters"]) {
                    if let Some(start) =
                        chapter["startPage"].as_u64().and_then(|v| v.checked_sub(1))
                    {
                        store.save_pdf_chapter(
                            &native,
                            None,
                            start as usize,
                            text(&chapter["title"]),
                        )?;
                        *counts.entry("pdf_chapters").or_default() += 1;
                    }
                }
            } else {
                let mut epub = crate::epub::Publication::open(&book)?;
                let saved = epub
                    .section_from_cfi(text(&old["progress"]["cfi"]))
                    .unwrap_or(0);
                let opening = (saved..epub.chapters.len())
                    .chain((0..saved).rev())
                    .find(|&chapter| epub.chapter_text(chapter).is_ok());
                if let Some(chapter) = opening {
                    store.position(&native, chapter, 0)?;
                    if saved != chapter {
                        *counts.entry("epub_progress_skipped_blank").or_default() += 1;
                    }
                }
            }
        }
        let zotero = &old["zotero"];
        let (item, attachment) = (text(&zotero["itemKey"]), text(&zotero["attachmentKey"]));
        if !item.is_empty() && !attachment.is_empty() {
            store.db.execute(
                "INSERT OR IGNORE INTO zotero_book_sources VALUES(?1,?2,?3)",
                params![native, item, attachment],
            )?;
            *counts.entry("zotero_files").or_default() += 1;
        }
        mapped.insert(id(old).to_owned(), (native, format));
    }
    counts.insert("book_files_verified", mapped.len());
    Ok(mapped)
}

fn import_questions(
    db: &Connection,
    data: &Value,
    times: &Times,
    counts: &mut Counts,
) -> Result<Ids> {
    let pages = items(&data["questionPages"]);
    let notes = items(&data["notes"]);
    let crosses = items(&data["crossThoughts"]);
    let page_roots: HashMap<&str, &str> =
        pages.iter().map(|p| (id(p), text(&p["rootId"]))).collect();
    let root = pages.first().map_or("", |p| text(&p["rootId"]));
    let mut mapping = Ids::new();
    let mut thought_map = Ids::new();
    let mut thought_parents = Ids::new();
    let mut records: Vec<_> = notes
        .iter()
        .map(|n| (n, false))
        .chain(crosses.iter().map(|n| (n, true)))
        .collect();
    records.sort_by_key(|(n, cross)| (*cross, n["order"].as_i64().unwrap_or(0)));
    for (n, _) in &records {
        mapping.insert(id(n).to_owned(), mapping.len() as i64 + 1);
    }
    db.execute_batch("PRAGMA defer_foreign_keys=ON;")?;
    let mut ordinals = HashMap::new();
    let root_ranks: HashMap<_, _> = pages
        .iter()
        .enumerate()
        .map(|(n, p)| (text(&p["rootId"]), n as i64 + 1))
        .collect();
    let mut cross_ordinals = HashMap::new();
    for (n, cross) in &records {
        let native = mapping[id(n)];
        let parent = if *cross {
            let old_page = page_roots.get(text(&n["pageId"])).copied().unwrap_or(root);
            mapping.get(old_page).copied()
        } else {
            n["parent"].as_str().and_then(|o| mapping.get(o).copied())
        };
        let ordinal = ordinals.entry(parent).or_insert(if parent.is_none() {
            root_ranks.len() as i64
        } else {
            0
        });
        let rank = if parent.is_none()
            && let Some(&r) = root_ranks.get(id(n))
        {
            r
        } else {
            *ordinal += 1;
            *ordinal
        };
        let revisions = items(&n["revisions"]);
        let link_revs = items(&n["anchorRevisions"]);
        let final_version = revisions.len() + link_revs.len() + 1;
        let title = first(
            text(&n["title"]),
            if *cross {
                "交叉思考"
            } else {
                "未命名问题"
            },
        );
        let body = if *cross {
            text(&n["text"])
        } else {
            text(&n["body"])
        };
        db.execute("INSERT INTO questions(id,parent_id,ordinal,version,created_at,kind,origin,source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![native,parent,rank,final_version,times.ms(text(&n["at"])),if text(&n["kind"])=="answer"{"answer"}else{"question"},first(text(&n["origin"]),"自己的思考"),text(&n["source"])])?;
        for (i, v) in revisions.iter().chain(link_revs).enumerate() {
            let prior_body = first(text(&v["body"]), text(&v["text"]));
            db.execute(
                "INSERT INTO question_versions VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    native,
                    i + 1,
                    first(text(&v["title"]), title),
                    if i < revisions.len() {
                        prior_body
                    } else {
                        body
                    },
                    first(text(&v["reason"]), "原版未填写原因"),
                    times.ms(text(&v["at"]))
                ],
            )?;
        }
        let reason = revisions
            .last()
            .or_else(|| link_revs.last())
            .map_or("从原版迁入", |v| {
                first(text(&v["reason"]), "原版未填写原因")
            });
        db.execute(
            "INSERT INTO question_versions VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                native,
                final_version,
                title,
                body,
                reason,
                times.ms(date_text(n))
            ],
        )?;
        for thought in items(&n["thoughts"]) {
            let tid: i64=db.query_row("INSERT INTO question_thoughts(question_id,body,origin,reason,created_at) VALUES(?1,?2,?3,?4,?5) RETURNING id",
                params![native,text(&thought["text"]),first(text(&thought["origin"]),"自己的思考"),text(&thought["reason"]),times.ms(date_text(thought))],|r|r.get(0))?;
            thought_map.insert(id(thought).into(), tid);
            thought_parents.insert(id(thought).into(), native);
        }
        *counts.entry("question_history").or_default() += revisions.len() + link_revs.len();
    }
    for (i, n) in crosses.iter().enumerate() {
        let native = mapping[id(n)];
        let parent: i64 = db.query_row(
            "SELECT parent_id FROM questions WHERE id=?1",
            [native],
            |r| r.get(0),
        )?;
        let count = cross_ordinals.entry(parent).or_insert(0);
        *count += 1;
        db.execute(
            "INSERT INTO cross_questions(question_id,ordinal,page_ordinal) VALUES(?1,?2,?3)",
            params![native, i + 1, *count],
        )?;
        let get = |input: &Value| -> Vec<i64> {
            let mut ids = Vec::new();
            for v in items(input) {
                if let Some(&q) = mapping
                    .get(text(v))
                    .or_else(|| thought_parents.get(text(v)))
                    && q != native
                    && !ids.contains(&q)
                {
                    ids.push(q);
                }
            }
            ids
        };
        let current = get(&n["anchorIds"]);
        for (rank, source) in current.iter().enumerate() {
            db.execute(
                "INSERT INTO cross_sources VALUES(?1,?2,?3)",
                params![native, source, rank],
            )?;
        }
        let n_revs = items(&n["revisions"]).len();
        for (idx, revision) in items(&n["anchorRevisions"]).iter().enumerate() {
            db.execute(
                "INSERT INTO cross_source_versions VALUES(?1,?2,?3)",
                params![
                    native,
                    n_revs + idx + 1,
                    serde_json::to_string(&get(&revision["from"]))?
                ],
            )?;
        }
        db.execute(
            "INSERT INTO cross_source_versions VALUES(?1,?2,?3)",
            params![
                native,
                n_revs + items(&n["anchorRevisions"]).len() + 1,
                serde_json::to_string(&current)?
            ],
        )?;
        *counts.entry("cross_sources").or_default() += current.len();
    }
    for reply in items(&data["thoughtReplies"]) {
        if let Some(owner) = thought_map.get(text(&reply["thoughtId"])) {
            db.execute(
                "INSERT OR IGNORE INTO question_thought_replies VALUES(?1,?2,?3)",
                params![owner, text(&reply["text"]), times.ms(date_text(reply))],
            )?;
            *counts.entry("thought_replies").or_default() += 1;
        }
    }
    for archive in items(&data["recordArchives"]) {
        if archive["archived"].as_bool() == Some(true)
            && let Some(&q) = mapping.get(text(&archive["recordId"]))
        {
            db.execute(
                "INSERT OR IGNORE INTO archived_questions VALUES(?1,?1,?2)",
                params![q, times.ms(date_text(archive))],
            )?;
        }
    }
    for page in pages {
        let Some(&root) = mapping.get(text(&page["rootId"])) else {
            continue;
        };
        if text(&page["kind"]) == "collection" {
            loc_collection(db, page, root, &mapping, &page_roots)?;
        }
    }
    counts.insert("question_pages", pages.len());
    counts.insert("questions", notes.len());
    counts.insert("cross_topics", crosses.len());
    counts.insert("later_thoughts", thought_map.len());
    let chosen = data["viewPageId"]
        .as_str()
        .and_then(|page| page_roots.get(page).copied())
        .unwrap_or(root);
    if let Some(q) = mapping.get(chosen) {
        db.execute("INSERT INTO question_page_selection VALUES(1,?1)", [q])?;
    }
    Ok(mapping)
}

fn loc_collection(
    db: &Connection,
    page: &Value,
    root: i64,
    mapping: &Ids,
    page_roots: &HashMap<&str, &str>,
) -> Result<()> {
    db.execute("INSERT INTO question_collections VALUES(?1)", [root])?;
    for (rank, p) in items(&page["members"]).iter().enumerate() {
        if let Some(id) = mapping.get(page_roots.get(text(p)).copied().unwrap_or(text(p))) {
            db.execute(
                "INSERT OR IGNORE INTO question_collection_sources VALUES(?1,?2,?3)",
                params![root, id, rank],
            )?;
        }
    }
    let positions = items(&page["placements"]);
    for p in positions {
        if let Some(&q) = mapping.get(text(&p["recordId"]))
            && q != root
        {
            let parent = mapping.get(text(&p["parentId"]));
            if parent != Some(&q) {
                db.execute("INSERT OR IGNORE INTO question_collection_positions(page,question,parent) VALUES(?1,?2,?3)",params![root,q,parent])?;
            }
        }
    }
    Ok(())
}

fn color(s: &str) -> usize {
    match s {
        "green" => 1,
        "blue" => 2,
        "purple" => 3,
        "orange" => 4,
        "pink" => 5,
        _ => 0,
    }
}

fn resolved_sources(
    resolver: &mut anchors::Resolver,
    book: &str,
    source: &Value,
    fallback: &Value,
) -> Vec<anchors::Resolved> {
    let segments = source["pdfSegments"]
        .as_array()
        .or_else(|| fallback["pdfSegments"].as_array());
    if let Some(segments) = segments.filter(|parts| parts.len() > 1) {
        let mut resolved = segments
            .iter()
            .filter_map(|part| {
                let page = part["page"].as_u64().filter(|p| *p > 0)?;
                let quote = text(&part["quote"]);
                if quote.trim().is_empty() {
                    return None;
                }
                let segment = json!({
                    "sourceLocation":format!("pdf:{page}"),
                    "quote":quote,
                    "rawQuote":first(text(&part["rawQuote"]),quote),
                    "rects":part["rects"],
                });
                resolver.resolve(book, &segment, &Value::Null)
            })
            .collect::<Vec<_>>();
        resolved.sort_by_key(|source| source.anchor.page);
        if !resolved.is_empty() {
            return resolved;
        }
    }
    resolver
        .resolve(book, source, fallback)
        .into_iter()
        .collect()
}

fn import_marks(
    db: &Connection,
    data: &Value,
    books: &Books,
    questions: &Ids,
    resolver: &mut anchors::Resolver,
    times: &Times,
    counts: &mut Counts,
) -> Result<Ids> {
    let mut mapping = Ids::new();
    for (kind, list) in [(0, "libraryHighlights"), (1, "readingNotes")] {
        let mut sorted = items(&data[list]).iter().collect::<Vec<_>>();
        sorted.sort_by_key(|n| text(&n["libraryBookId"]));
        for note in sorted {
            let saved = books.get(text(&note["libraryBookId"]));
            let source = items(&note["sources"])
                .iter()
                .find(|s| id(s) == text(&note["sourceId"]))
                .or_else(|| items(&note["sources"]).first())
                .unwrap_or(note);
            let book = books.get(text(&source["libraryBookId"])).or(saved);
            let mut resolved = book
                .into_iter()
                .flat_map(|(book, _)| resolved_sources(resolver, book, source, note))
                .peekable();
            if let Some((book, _)) = book
                && let Some(found) = resolved.next()
            {
                let tint = color(text(&note["color"]));
                let time = times.ms(text(&note["at"]));
                let mid = write_mark(db, book, kind, &found, tint, time)?;
                let body = text(&note["interpretation"]);
                let process = kind == 1 && !body.trim().is_empty();
                if process {
                    db.execute(
                        "INSERT INTO process_notes VALUES(?1,?2,?3)",
                        params![mid, body, times.ms(date_text(note))],
                    )?;
                }
                for fragment in resolved {
                    let id = write_mark(db, book, kind, &fragment, tint, time)?;
                    db.execute("INSERT INTO mark_segments VALUES(?1,?2)", params![id, mid])?;
                    if process {
                        db.execute(
                            "INSERT INTO process_note_sources VALUES(?1,?2)",
                            params![mid, id],
                        )?;
                    }
                    *counts.entry("additional_pdf_segments").or_default() += 1;
                }
                if process {
                    for placement in items(&note["sources"])
                        .iter()
                        .filter(|placement| !std::ptr::eq(*placement, source))
                    {
                        let Some((destination, _)) = books.get(text(&placement["libraryBookId"]))
                        else {
                            *counts.entry("process_sources_archive_only").or_default() += 1;
                            continue;
                        };
                        let placements =
                            resolved_sources(resolver, destination, placement, placement);
                        if placements.is_empty() {
                            *counts.entry("process_sources_archive_only").or_default() += 1;
                        }
                        for placement in placements {
                            let id = write_mark(db, destination, kind, &placement, tint, time)?;
                            db.execute(
                                "INSERT INTO process_note_sources VALUES(?1,?2)",
                                params![mid, id],
                            )?;
                            *counts.entry("process_sources_reopened").or_default() += 1;
                        }
                    }
                }
                if kind == 1 {
                    for q in items(&note["questionIds"])
                        .iter()
                        .filter_map(|q| questions.get(text(q)))
                    {
                        db.execute(
                            "INSERT OR IGNORE INTO question_reading_links VALUES(?1,?2,?3)",
                            params![q, mid, times.ms(text(&note["at"]))],
                        )?;
                    }
                }
                mapping.insert(id(note).into(), mid);
                *counts
                    .entry(if kind == 0 {
                        "highlights"
                    } else {
                        "process_notes_in_book"
                    })
                    .or_default() += 1;
                *counts.entry(found.quality).or_default() += 1;
            } else if kind == 1 {
                let mut count = 0;
                for q in items(&note["questionIds"])
                    .iter()
                    .filter_map(|q| questions.get(text(q)))
                {
                    db.execute("INSERT INTO question_excerpts(question_id,book,author,chapter,locator,quote,interpretation,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                        params![q,text(&note["book"]),text(&note["author"]),text(&note["chapter"]),text(&note["locator"]),text(&note["quote"]),text(&note["interpretation"]),times.ms(text(&note["at"]))])?;
                    count += 1;
                }
                *counts
                    .entry(if count > 0 {
                        "process_notes_as_question_excerpt"
                    } else {
                        "process_notes_archive_only"
                    })
                    .or_default() += 1;
            } else {
                *counts.entry("highlights_archive_only").or_default() += 1;
            }
        }
    }
    for old in items(&data["libraryBooks"]) {
        let zotero = &old["zotero"];
        let Some((book, BookFormat::Pdf)) = books.get(id(old)) else {
            *counts.entry("zotero_annotations_archive_only").or_default() +=
                items(&zotero["annotations"]).len();
            continue;
        };
        let source = format!(
            "{}:{}",
            text(&zotero["serverId"]),
            text(&zotero["attachmentKey"])
        );
        for note in items(&zotero["annotations"]) {
            if items(&old["hiddenZoteroAnnotations"])
                .iter()
                .any(|v| text(v) == text(&note["key"]))
            {
                continue;
            }
            let pos: Value = serde_json::from_str(text(&note["position"])).unwrap_or(Value::Null);
            let Some(page) = pos["pageIndex"].as_u64().or_else(|| note["page"].as_u64()) else {
                *counts.entry("zotero_annotations_archive_only").or_default() += 1;
                continue;
            };
            let kind = text(&note["type"]);
            let rects = items(&pos["rects"])
                .iter()
                .filter_map(|r| {
                    let (x0, y0, x1, y1) = (
                        r[0].as_f64()?,
                        r[1].as_f64()?,
                        r[2].as_f64()?,
                        r[3].as_f64()?,
                    );
                    let rect = crate::ocr::PageRect::from_rect(objc2_core_foundation::CGRect::new(
                        objc2_core_foundation::CGPoint::new(x0.min(x1), y0.min(y1)),
                        objc2_core_foundation::CGSize::new((x1 - x0).abs(), (y1 - y0).abs()),
                    ));
                    rect.valid().then_some(rect)
                })
                .collect::<Vec<_>>();
            let quote = text(&note["text"]);
            let found = anchors::Resolved {
                quality: if rects.is_empty() {
                    "page_only"
                } else {
                    "zotero_saved_geometry"
                },
                anchor: crate::store::Anchor {
                    page: page as usize,
                    start: 0,
                    len: quote.encode_utf16().count().max(1),
                    quote: quote.into(),
                    rects,
                },
            };
            let mid = write_mark(
                db,
                book,
                if kind == "highlight" || kind == "underline" {
                    0
                } else {
                    1
                },
                &found,
                0,
                times.ms(text(&note["at"])),
            )?;
            db.execute("INSERT INTO zotero_annotations(mark_id,book_id,source,source_key,kind,comment,color) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![mid,book,source,text(&note["key"]),kind,text(&note["comment"]),text(&note["color"])])?;
            *counts.entry("zotero_annotations").or_default() += 1;
        }
    }
    Ok(mapping)
}

fn write_mark(
    db: &Connection,
    book: &str,
    kind: u8,
    found: &anchors::Resolved,
    tint: usize,
    time: i64,
) -> Result<i64> {
    let a = &found.anchor;
    let rects = (!a.rects.is_empty())
        .then(|| serde_json::to_string(&a.rects))
        .transpose()?;
    let start = if matches!(found.quality, "page_only" | "chapter_only") {
        i32::MAX as usize
    } else {
        a.start
    };
    let id=db.query_row("INSERT INTO marks(book_id,kind,page,start,length,quote,created_at,rectangles,color) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) RETURNING id",
        params![book,kind,a.page,start,a.len,a.quote,time,rects,tint],|r|r.get(0))?;
    db.execute(
        "INSERT INTO legacy_migration_anchors VALUES(?1,?2)",
        params![id, found.quality],
    )?;
    Ok(id)
}

fn board_body(note: &Value) -> String {
    let composition = &note["composition"];
    if let Some(body) = composition["paper"]["body"].as_str() {
        return body.to_owned();
    }
    let paragraphs = items(&composition["paragraphs"]);
    if paragraphs.is_empty() {
        text(&note["text"]).to_owned()
    } else {
        paragraphs
            .iter()
            .map(|p| text(&p["text"]))
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

/// Read the archived snapshot only for the exact historical row originally imported.
pub(crate) fn archived_board_revision(
    db: &Connection,
    board: i64,
    row: i64,
    body: &str,
    saved_at: i64,
) -> Result<Option<Value>> {
    if !db
        .prepare_cached(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='legacy_migration_records'",
        )?
        .exists([])?
    {
        return Ok(None);
    }
    let original: Option<String> = db
        .query_row(
            "SELECT original FROM legacy_migration_records
         WHERE collection='bookThoughts' AND native_id=?1",
            [board.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(original) = original else {
        return Ok(None);
    };
    let original: Value = serde_json::from_str(&original)?;
    let index: usize = db.query_row(
        "SELECT count(*) FROM reading_board_history WHERE board_id=?1 AND id<?2",
        params![board, row],
        |r| r.get(0),
    )?;
    Ok(items(&original["revisions"])
        .get(index)
        .filter(|revision| {
            board_body(revision) == body && Times::new().ms(date_text(revision)) == saved_at
        })
        .cloned())
}

pub(crate) fn historical_sources(snapshot: &Value) -> Vec<(String, String)> {
    let sources = items(&snapshot["sources"]);
    let citations = items(&snapshot["composition"]["paper"]["citations"]);
    let mut results = Vec::with_capacity(citations.len());
    for citation in citations {
        let Some(source) = sources
            .iter()
            .find(|source| id(source) == text(&citation["sourceId"]))
        else {
            continue;
        };
        let title = first(text(&citation["displayText"]), text(&source["locator"]));
        let details = [
            text(&source["bookTitle"]),
            text(&source["chapter"]),
            text(&source["locator"]),
        ]
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let quote = first(text(&source["quote"]), text(&source["rawQuote"]));
        if !quote.is_empty() {
            results.push((first(title, "原文").into(), format!("{details}\n\n{quote}")));
        }
    }
    results
}

fn import_boards(
    db: &Connection,
    data: &Value,
    drafts: &Value,
    books: &Books,
    questions: &Ids,
    reading: &Ids,
    resolver: &mut anchors::Resolver,
    times: &Times,
    counts: &mut Counts,
) -> Result<Ids> {
    let mut mapping = Ids::new();
    let mut base_bodies = HashMap::new();
    for note in items(&data["bookThoughts"]) {
        let source = first(
            text(&note["composition"]["homeBookId"]),
            text(&note["libraryBookId"]),
        );
        let Some((book, _)) = books.get(source) else {
            for q in items(&note["questionIds"])
                .iter()
                .filter_map(|v| questions.get(text(v)))
            {
                db.execute("INSERT INTO question_thoughts(question_id,body,origin,reason,created_at) VALUES(?1,?2,'自己的思考','',?3)",
                    params![q,board_body(note),times.ms(text(&note["at"]))])?;
            }
            *counts.entry("detached_book_thoughts").or_default() += 1;
            continue;
        };
        let old_title = text(&note["composition"]["title"]);
        let (title, body) = if old_title.trim().is_empty() && note["composition"].is_null() {
            ("阅读笔记", board_body(note))
        } else {
            (old_title, board_body(note))
        };
        let formatted =
            convert_citations(db, note, &body, books, reading, resolver, times, counts)?;
        let t = times.ms(date_text(note));
        let id_new:i64=db.query_row("INSERT INTO reading_boards(book_id,title,body,updated_at) VALUES(?1,?2,?3,?4) RETURNING id",
            params![book,title,formatted,t],|r|r.get(0))?;
        for rev in items(&note["revisions"]) {
            db.execute(
                "INSERT INTO reading_board_history(board_id,body,saved_at) VALUES(?1,?2,?3)",
                params![id_new, board_body(rev), times.ms(date_text(rev))],
            )?;
            *counts.entry("board_versions").or_default() += 1;
        }
        for topic in items(&note["tags"])
            .iter()
            .map(text)
            .filter(|tag| !tag.trim().is_empty())
        {
            db.execute(
                "INSERT OR IGNORE INTO reading_note_topics VALUES(?1,?2,?3)",
                params![book, id_new, topic],
            )?;
        }
        for q in items(&note["questionIds"])
            .iter()
            .filter_map(|v| questions.get(text(v)))
        {
            db.execute(
                "INSERT OR IGNORE INTO reading_note_questions VALUES(?1,?2,?3)",
                params![book, id_new, q],
            )?;
        }
        mapping.insert(id(note).to_owned(), id_new);
        base_bodies.insert(id(note), body);
    }
    for (key, draft) in drafts.as_object().ok_or("草稿无法读取。")? {
        if !key.starts_with("reading-composition:") {
            continue;
        }
        let note = &draft["note"];
        let old_id = id(note);
        let body = board_body(note);
        let base = base_bodies.get(old_id);
        if draft["dirty"].as_bool() != Some(true)
            && (base.is_none_or(|text| text == &body) || body.trim().is_empty())
        {
            continue;
        }
        let source = first(
            text(&note["composition"]["homeBookId"]),
            text(&note["libraryBookId"]),
        );
        let Some((book, _)) = books.get(source) else {
            continue;
        };
        let formatted =
            convert_citations(db, note, &body, books, reading, resolver, times, counts)?;
        if let Some(id) = mapping.get(old_id) {
            db.execute(
                "UPDATE reading_boards SET draft=?2 WHERE id=?1",
                params![id, formatted],
            )?;
        } else {
            let id_new:i64=db.query_row("INSERT INTO reading_boards(book_id,title,body,draft,updated_at) VALUES(?1,?2,'',?3,?4) RETURNING id",
                params![book,text(&note["composition"]["title"]),formatted,times.ms(date_text(note))],|r|r.get(0))?;
            mapping.insert(old_id.into(), id_new);
        }
        *counts.entry("reading_drafts_native").or_default() += 1;
    }
    counts.insert("reading_boards", mapping.len());
    Ok(mapping)
}

fn convert_citations(
    db: &Connection,
    note: &Value,
    body: &str,
    books: &Books,
    reading: &Ids,
    resolver: &mut anchors::Resolver,
    times: &Times,
    counts: &mut Counts,
) -> Result<String> {
    let mut spans = Vec::new();
    for citation in items(&note["composition"]["paper"]["citations"]) {
        let Ok(start) = usize::try_from(citation["start"].as_u64().unwrap_or(u64::MAX)) else {
            continue;
        };
        let Ok(end) = usize::try_from(citation["end"].as_u64().unwrap_or(u64::MAX)) else {
            continue;
        };
        if end <= start || end > body.encode_utf16().count() {
            continue;
        }
        let old_source = text(&citation["sourceId"]);
        let Some(source) = items(&note["sources"]).iter().find(|v| id(v) == old_source) else {
            continue;
        };
        let reference = first(
            text(&source["origin"]["highlightId"]),
            first(
                text(&source["origin"]["readingNoteId"]),
                text(&source["readingNoteId"]),
            ),
        );
        let mark = if let Some(mark) = reading.get(reference) {
            *mark
        } else {
            let Some((book, _)) = books.get(text(&source["libraryBookId"])) else {
                continue;
            };
            let Some(found) = resolver.resolve(book, source, source) else {
                continue;
            };
            write_mark(db, book, 1, &found, 0, times.ms(date_text(source)))?
        };
        let original = String::from_utf16(&body.encode_utf16().collect::<Vec<_>>()[start..end]);
        let label = first(text(&citation["displayText"]), text(&source["quote"]));
        let label = if !label.trim().is_empty() {
            label.to_owned()
        } else {
            original.unwrap_or_else(|_| "原文".into())
        };
        spans.push((start, end, crate::board::Citation::reading(mark, label)));
    }
    spans.sort_by_key(|s| s.0);
    let rendered = crate::board::import_citations(body, &spans);
    if rendered.is_ok() {
        *counts.entry("inline_citations").or_default() += spans.len();
    }
    Ok(rendered.unwrap_or_else(|_| body.to_owned()))
}

fn import_other(
    db: &Connection,
    data: &Value,
    drafts: &Value,
    questions: &Ids,
    boards: &Ids,
    times: &Times,
    counts: &mut Counts,
) -> Result<()> {
    let mut card_count = 0;
    for card in items(&data["cards"]) {
        let payload = |value: &Value| {
            json!({"kind":if text(&value["kind"])=="question"{"question"}else{"idea"},
            "quote":"","thought":text(&value["text"]),"source":text(&value["source"]),"tags":items(&value["tags"])})
        };
        let n: i64 = db.query_row(
            "INSERT INTO cards(data,created_at,updated_at) VALUES(?1,?2,?3) RETURNING id",
            params![
                payload(card).to_string(),
                times.ms(text(&card["at"])),
                times.ms(date_text(card))
            ],
            |r| r.get(0),
        )?;
        for rev in items(&card["revisions"]) {
            db.execute(
                "INSERT INTO card_history(card_id,data,reason,saved_at) VALUES(?1,?2,?3,?4)",
                params![
                    n,
                    payload(rev).to_string(),
                    first(text(&rev["reason"]), "原版未填写原因"),
                    times.ms(text(&rev["at"]))
                ],
            )?;
            *counts.entry("card_versions").or_default() += 1;
        }
        let associated = std::iter::once(text(&card["questionId"])).chain(
            items(&card["adoptions"])
                .iter()
                .map(|a| text(&a["questionId"])),
        );
        for q in associated.filter_map(|q| questions.get(q)) {
            db.execute(
                "INSERT OR IGNORE INTO question_card_links VALUES(?1,?2,?3)",
                params![n, q, times.ms(date_text(card))],
            )?;
        }
        archive_row(
            db,
            "native_card_mapping",
            id(card),
            Some(&n.to_string()),
            card,
        )?;
        card_count += 1;
    }
    counts.insert("cards", card_count);
    for article in items(&data["manuscripts"]) {
        let article_id:i64=db.query_row("INSERT INTO articles(title,body,created_at,updated_at) VALUES(?1,?2,?3,?4) RETURNING id",
            params![text(&article["title"]),text(&article["body"]),times.ms(text(&article["at"])),times.ms(text(&article["updatedAt"]))],|r|r.get(0))?;
        archive_row(
            db,
            "native_article_mapping",
            id(article),
            Some(&article_id.to_string()),
            article,
        )?;
        *counts.entry("articles").or_default() += 1;
    }
    if let Some(values) = drafts["home"]["drafts"].as_object() {
        for (key, d) in values {
            let note = text(&d["text"]);
            if note.trim().is_empty() {
                continue;
            }
            let Some(&q) = questions.get(key) else {
                continue;
            };
            db.execute(
                "INSERT INTO question_thought_drafts VALUES(?1,?2,?3,?4,?5)",
                params![
                    q,
                    note,
                    first(text(&d["origin"]), "自己的思考"),
                    d["changed"].as_bool().unwrap_or(false),
                    text(&d["reason"])
                ],
            )?;
            *counts.entry("question_drafts_native").or_default() += 1;
        }
    }
    let selected = text(&drafts["writing-workspace:position"]["noteId"]);
    if let Some(&id) = boards.get(selected) {
        db.execute("INSERT OR REPLACE INTO active_reading_boards(book_id,board_id) SELECT book_id,id FROM reading_boards WHERE id=?1",[id])?;
    }
    for (name, proc) in [("ordinary", false), ("process", true)] {
        let v = text(&drafts["mark-defaults"][name]);
        if !v.is_empty() {
            db.execute(
                "INSERT INTO mark_color_preferences VALUES(?1,?2)",
                params![proc, color(v)],
            )?;
        }
    }
    if data["setupCompleted"].as_bool() == Some(true)
        || drafts.get("author-letter:2026-10").is_some()
    {
        db.execute(
            "INSERT OR IGNORE INTO local_interface_flags VALUES('author-letter:2026-10',1)",
            [],
        )?;
    }
    Ok(())
}
