#[path = "articles.rs"]
mod articles;
#[path="backlinks.rs"]
mod backlinks;
use board as board_format;
#[cfg(target_os="macos")]
use ocr as ocr_data;
#[cfg(target_os="macos")]
#[path="ocr_correction.rs"]
mod ocr_correction;
#[path = "backup.rs"]
mod backup;
#[path = "board_format.rs"]
mod board;
#[path = "bookshelf.rs"]
mod bookshelf;
#[path = "cards.rs"]
mod cards;
#[path = "connections.rs"]
mod connections;
#[path = "cross.rs"]
mod cross;
#[path = "epub.rs"]
mod epub;
#[path = "epub_pages.rs"]
mod epub_pages;
#[path = "first_run_data.rs"]
mod first_run;
#[path = "last_reading.rs"]
mod last_reading;
#[path = "library_search.rs"]
mod library_search;
#[path = "mark_color_data.rs"]
mod mark_colors;
#[cfg(any(windows, target_os="ios", target_os="android"))]
#[path = "native_sync.rs"]
mod native_sync;
#[cfg(any(target_os="ios", target_os="android"))]
#[path = "mobile_cloud.rs"]
mod mobile_cloud;
#[path = "ocr_data.rs"]
mod ocr;
#[path = "pdf_chapters.rs"]
mod pdf_chapters;
#[path = "plugin_archive.rs"]
mod plugin_archive;
#[path = "portable_fs.rs"]
mod portable_fs;
#[path = "question_collections.rs"]
mod question_collections;
#[path = "question_organization.rs"]
mod question_organization;
#[path = "question_thoughts.rs"]
mod question_thoughts;
#[path = "questions.rs"]
mod questions;
#[path = "reading_boards.rs"]
mod reading_boards;
#[path = "reading_note_metadata.rs"]
mod reading_note_metadata;
#[path = "reading_notes.rs"]
mod reading_notes;
#[path = "store.rs"]
mod store;
#[path = "zotero.rs"]
mod zotero;

#[path = "../windows/backend.rs"]
mod backend;
#[cfg(windows)]
#[path="laptop_update.rs"]
mod laptop_update;
#[cfg(windows)]
#[path = "../windows/desktop.rs"]
mod desktop;
#[cfg(windows)]
#[path = "../windows/scanned_pdf.rs"]
mod scanned_pdf;
#[path = "../windows/server.rs"]
mod server;
