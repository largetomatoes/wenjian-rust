mod navigation;
mod focus;
mod shelf_lookup;
mod typesetting;
use crate::article_view::{Articles, Insertion};
use crate::autosave::Autosave;
use crate::board::{self, BoardView, Citation};
use crate::book_scan;
use crate::bookshelf_view::{self, Shelf};
use crate::card_view::Cards;
use crate::comparison::Comparison;
use crate::connection_view::{self, View as ConnectionView};
use crate::connections::Draft as ConnectionDraft;
use crate::drag::{self, Quote, ReaderWindow};
use crate::epub::{Chapter, Publication};
use crate::epub_pages::{self, Location as EpubLocation};
use crate::epub_view;
use crate::library_search::Target as FoundMaterial;
use crate::library_search_view::Finder;
use crate::pdf_chapters_view::{self, Action as PdfChapterAction, Menu as PdfChapterMenu};
use crate::process_editor::ProcessEditor;
use crate::question_view::{Material, Questions, timestamp};
use crate::reading_notes::NoteDraft;
use crate::reading_records_view;
use crate::recovery_view::{self, Recovery};
use crate::scan_reader::ScanReader;
use crate::store::{Anchor, Book, BookFormat, Mark, MarkKind, Result, Store};
use crate::writing_notes;
use crate::zotero_view;
use crate::{appearance, backup, pdf, search};
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_pdf_kit::{
    PDFDisplayMode, PDFDocument, PDFView, PDFViewPageChangedNotification,
    PDFViewSelectionChangedNotification,
};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

pub struct Smoke {
    pub pdf: PathBuf,
    pub result: PathBuf,
    pub mode: SmokeMode,
}

pub enum SmokeMode {
    Pdf,
    ReopenPdf,
    Scan,
    ScanFallback,
    BookScan,
    Zotero,
    ReadingRecords,
    ReadingBoards,
    PdfChapters,
    ReopenPdfChapters,
    Connections,
    ReopenConnections,
    Epub,
    EpubCover,
    ReopenEpub,
    EpubPages,
    ReopenEpubPages,
    Compare,
    ReopenCompare,
    CompareScan,
    Questions,
    ReopenQuestions,
    Cards,
    ReopenCards,
    Cross,
    ReopenCross,
    QuestionPages,
    Interface,
    ReaderPolish,
    MigratedLibrary,
    FindMaterials,
    ReopenMaterials,
    Articles,
    ReopenArticles,
    Recovery,
    ReopenRecovery,
    Shelf,
    ReopenShelf,
    CrashArm,
    ReopenCrash,
    BackupArm,
    Scale,
}

pub struct State {
    store: Store,
    root: PathBuf,
    window: Retained<ReaderWindow>,
    reader_workspace: Retained<NSView>,
    focus_shelf: Option<bool>,
    focus_page: Retained<NSTextField>,
    reader_header: Retained<crate::reader_header::Header>,
    shelf_empty_title: Retained<NSTextField>,
    shelf_empty_caption: Retained<NSTextField>,
    shelf_empty_import: Retained<NSBox>,
    reader_overlay: Option<Retained<crate::workspace_overlay::Overlay>>,
    zotero_overlay: Option<Retained<crate::workspace_overlay::Overlay>>,
    workspace_split: Retained<NSSplitView>,
    reading_shelf: crate::reading_shelf_rail::Rail,
    shelf_lookup: Option<shelf_lookup::Job>,
    reading_folders: Option<ReadingFolders>,
    board_panel: Retained<NSView>,
    board_button: Retained<NSButton>,
    board_delete: Retained<NSButton>,
    board_width: f64,
    reading_split: Retained<NSSplitView>,
    primary_pane: Retained<NSView>,
    compare: Comparison,
    compare_button: Retained<NSButton>,
    compare_active: bool,
    single_divider: Option<f64>,
    reader: Retained<PDFView>,
    palette_swatch: Retained<NSBox>,
    selection_actions: Retained<NSBox>,
    selection_delete: Retained<NSButton>,
    shown_quote: Option<Quote>,
    selected_saved: Option<(Quote, i64)>,
    margin: crate::process_margin::Rail,
    compare_margin: crate::process_margin::Rail,
    margin_hover: crate::process_margin::Hover,
    pinned_notes: Option<PinnedProcessNotes>,
    follow_process_notes: bool,
    follow_process_secondary: bool,
    process_note_button: Retained<NSButton>,
    process_note_face: Retained<NSBox>,
    empty_reader_header: Retained<NSBox>,
    trail: navigation::Trail,
    pdf_zoom_mode: PdfZoomMode,
    pdf_zoom_menu: Retained<NSPopUpButton>,
    editor: Retained<BoardView>,
    board_menu: Retained<NSPopUpButton>,
    board_title: Retained<NSTextField>,
    board_topics: Retained<NSButton>,
    board_questions: Retained<NSButton>,
    board_relation: Retained<NSButton>,
    relation_picks: Option<Vec<crate::connections::Occurrence>>,
    books_menu: Retained<NSPopUpButton>,
    records_button: Retained<NSButton>,
    ocr_button: Retained<NSButton>,
    search_button: Retained<NSButton>,
    display_mode: crate::reader_header::PdfLayouts,
    pdf_layout_choice: Option<crate::reader_header::PdfLayout>,
    facing_scan_pair: Option<usize>,
    facing_scan_next: Option<usize>,
    pdf_chapters: PdfChapterMenu,
    pdf_zoom: Retained<NSView>,
    epub_toc_button: Retained<NSButton>,
    epub_toc: Option<crate::epub_toc::Drawer>,
    epub_toc_folded: HashSet<usize>,
    epub_page_field: Retained<NSTextField>,
    epub_page_kind: Retained<NSTextField>,
    epub_view: epub_view::Reader,
    epub: Option<EpubSession>,
    recent_epub: Option<(String, EpubSession)>,
    scan: ScanReader,
    status: Retained<NSTextField>,
    board_book: Retained<NSTextField>,
    page_field: Retained<NSTextField>,
    pdf_page_total: Retained<NSTextField>,
    empty: Retained<NSBox>,
    books: Vec<Book>,
    current: Option<Book>,
    document: Option<Retained<PDFDocument>>,
    overlays: HashMap<usize, pdf::PageHighlights>,
    draft_due: Autosave,
    page_due: Option<Instant>,
    compare_due: Option<Instant>,
    import_job: Option<Receiver<Result<String>>>,
    backup_job: Option<Receiver<Result<usize>>>,
    cloud_sync_job: Option<crate::native_sync::Job>,
    cloud_sync_status: String,
    sync_schedule: crate::sync_schedule::Schedule,
    sync_generation: Option<crate::sync_schedule::Generation>,
    sync_in_background: bool,
    update_job: Option<crate::laptop_update::Job>,
    oss_backup_job: Option<crate::oss_backup::Job>,
    plugin_market_job: Option<crate::plugins::MarketJob>,
    pdf_export_job: Option<Receiver<Result<usize>>>,
    recovery: Option<Recovery>,
    shelf: Option<Shelf>,
    zotero: Option<zotero_view::View>,
    reading_records: Option<reading_records_view::View>,
    board_lookup: Option<crate::board_lookup::View>,
    historical_sources: Vec<(String, String)>,
    process_editor: Option<ProcessEditor>,
    paired_placements: Vec<crate::reading_notes::Placement>,
    connection_editor: Option<ConnectionView>,
    preview: Option<CitationPreview>,
    search_panel: Option<SearchPanel>,
    book_scan: Option<book_scan::Job>,
    scan_notice: Option<(String, String)>,
    questions: Option<Questions>,
    cards: Option<Cards>,
    finder: Option<Finder>,
    articles: Option<Articles>,
    article_insertion: Option<Insertion>,
}

enum OpenedBook {
    Pdf(Retained<PDFDocument>),
    Epub(Box<EpubSession>, Chapter, Vec<Mark>),
}

struct EpubSession {
    book: Publication,
    chapter: usize,
    fragments: HashMap<String, usize>,
    pages: EpubPagination,
}

enum EpubPagination {
    Indexing(epub_pages::Job),
    Ready(epub_pages::PageMap),
    Unavailable(String),
}

enum EpubTarget<'a> {
    Fragment(Option<&'a str>),
    Offset(usize),
}

impl EpubTarget<'_> {
    fn offset(self, fragments: &HashMap<String, usize>) -> Result<usize> {
        match self {
            Self::Fragment(Some(id)) => fragments.get(id).copied()
                .ok_or_else(|| "原书的目录链接缺少定位点，可以从上一项目继续阅读。".into()),
            Self::Fragment(None) => Ok(0),
            Self::Offset(offset) => Ok(offset),
        }
    }
}

struct PinnedProcessNotes {
    book: String,
    secondary: bool,
    pages: Vec<usize>,
    text_bounds: Option<(usize, usize)>,
    view: Retained<NSBox>,
    column: Option<crate::process_margin::MarginColumn>,
}

impl PinnedProcessNotes {
    fn remove(&self) {
        if let Some(column) = &self.column {
            column.remove();
        } else {
            self.view.removeFromSuperview();
        }
    }
}

struct ReadingFolders {
    view: Retained<NSBox>,
    ideal_height: f64,
}

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
enum PdfZoomMode {
    Width,
    Page,
    Custom,
}

struct CitationPreview {
    popover: Retained<NSPopover>,
    edit: Option<(Retained<NSTextField>, NSRange)>,
    passage: Retained<NSTextView>,
    links: Retained<NSPopUpButton>,
    link_ids: Vec<i64>,
    other_places: Vec<i64>,
    id: i64,
}

struct SearchPanel {
    popover: Retained<NSPopover>,
    query: Retained<NSTextField>,
    status: Retained<NSTextField>,
    results: Retained<NSScrollView>,
    job: Option<search::Job>,
    hits: Vec<search::Hit>,
    book: Book,
    submitted: Option<String>,
    refresh_pending: bool,
    scan_controls: Option<(Retained<NSTextField>, Retained<NSButton>)>,
}

#[derive(Default)]
pub struct ControllerState {
    state: OnceCell<RefCell<State>>,
    text_changed: Cell<bool>,
    page_changed: Cell<bool>,
    reader_resized: Cell<bool>,
    epub_resize_pending: Cell<bool>,
    reader_selection_changed: Cell<bool>,
    compare_changed: Cell<bool>,
    question_changed: Cell<bool>,
    card_changed: Cell<bool>,
    article_changed: Cell<bool>,
    writing_note_changed: Cell<bool>,
    process_changed: Cell<bool>,
    connection_changed: Cell<bool>,
    smoke: RefCell<Option<Smoke>>,
    navigation: RefCell<Option<Retained<NSPopover>>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ControllerState]
    pub(crate) struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSTextViewDelegate for Controller {}

    unsafe impl NSTextDelegate for Controller {
        #[unsafe(method(textDidChange:))]
        fn text_did_change(&self, _notification: &NSNotification) {
            self.ivars().text_changed.set(true);
        }
    }

    unsafe impl NSWindowDelegate for Controller {
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, window: &NSWindow) -> bool {
            self.prepare_window_close(window)
        }
    }

    unsafe impl NSSplitViewDelegate for Controller {
        #[unsafe(method(splitView:constrainMinCoordinate:ofSubviewAt:))]
        fn min_reader_width(&self, split: &NSSplitView, minimum: f64, _divider: isize) -> f64 {
            let is_reader = split.identifier().is_some_and(|id| id.to_string() == "reader-workspace-layout");
            let width=split.bounds().size.width;
            let limit=if is_reader {crate::reader_header::reader_split_limits(width).0} else { 272.0_f64.min(width*0.45) };
            minimum.max(limit)
        }

        #[unsafe(method(splitView:constrainMaxCoordinate:ofSubviewAt:))]
        fn max_reader_width(&self, split: &NSSplitView, maximum: f64, _divider: isize) -> f64 {
            let width=split.bounds().size.width;
            let is_reader=split.identifier().is_some_and(|id| id.to_string()=="reader-workspace-layout");
            maximum.min(if is_reader {crate::reader_header::reader_split_limits(width).1} else { width-272.0_f64.min(width*0.45) })
        }

        #[unsafe(method(splitView:resizeSubviewsWithOldSize:))]
        fn adjust_reader_panes(&self, split: &NSSplitView, _previous: NSSize) {
            split.adjustSubviews();
            if !split.identifier().is_some_and(|id| id.to_string() == "reader-workspace-layout") {return;}
            let panes=split.arrangedSubviews();
            let (Some(reader),Some(board))=(panes.firstObject(),panes.lastObject()) else {return;};
            if panes.count()!=2 || board.isHidden() {return;}
            let size=split.bounds().size;
            let (lo,hi)=crate::reader_header::reader_split_limits(size.width);
            let width=reader.frame().size.width;
            let divider=width.clamp(lo,hi);
            if (divider-width).abs()<1.0 {return;}
            let edge=divider+split.dividerThickness();
            reader.setFrame(rect(0.0,0.0,divider,size.height));
            board.setFrame(rect(edge,0.0,(size.width-edge).max(0.0),size.height));
        }
    }

    unsafe impl NSApplicationDelegate for Controller {
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn terminate_on_last_close(&self, _app: &NSApplication) -> bool { true }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> NSApplicationTerminateReply {
            if self.finish() { NSApplicationTerminateReply::TerminateNow }
            else { NSApplicationTerminateReply::TerminateCancel }
        }
    }

    impl Controller {
        #[unsafe(method(questionTextChanged:))]
        fn question_text_changed(&self, _notification: &NSNotification) {
            self.ivars().question_changed.set(true);
        }

        #[unsafe(method(openQuestions:))]
        fn open_questions(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.flush_cards(self)?;
                if s.reader_visible() {
                    return s.finish_reading(self);
                }
                s.questions.get_or_insert_with(|| Questions::new(self)).show(self, &s.store)
            });
        }

        #[unsafe(method(openCardsFromQuestion:))]
        fn open_cards_from_question(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.show_cards_from_editor(self, store));
        }

        #[unsafe(method(openCards:))]
        fn open_cards(&self, _sender: &AnyObject) {
            self.with_state(|s| s.show_cards(self, None));
        }

        #[unsafe(method(toggleCardDrawer:))]
        fn toggle_card_drawer(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.toggle_cards(self, store));
        }

        #[unsafe(method(toggleCardCapture:))]
        fn toggle_card_capture(&self, _sender: &AnyObject) {
            self.with_questions(|view, _| { view.toggle_card_capture(); Ok(()) });
        }

        #[unsafe(method(cardDrawerKind:))]
        fn card_drawer_kind(&self, _sender: &AnyObject) {
            self.with_questions(|view, _| { view.card_kind(); Ok(()) });
        }

        #[unsafe(method(filterCardDrawer:))]
        fn filter_card_drawer(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.filter_cards(self, store, false));
        }

        #[unsafe(method(moreDrawerCards:))]
        fn more_drawer_cards(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.filter_cards(self, store, true));
        }

        #[unsafe(method(captureDrawerCard:))]
        fn capture_drawer_card(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.capture_card(self, store));
        }

        #[unsafe(method(openDrawerCard:))]
        fn open_drawer_card(&self, sender: &NSButton) {
            self.with_state(|state| state.show_cards(self, Some(sender.tag() as i64)));
        }

        #[unsafe(method(openLinkedCard:))]
        fn open_linked_card(&self, sender: &NSButton) {
            self.with_state(|s| {
                match s.questions.as_ref().and_then(|view| view.linked_material_at(sender.tag())) {
                    Some(Material::Card(id)) => s.show_cards(self, Some(id))?,
                    Some(Material::Reading(id)) => s.open_reading_record(self, id)?,
                    Some(Material::Connection(id)) => s.show_connection(self, Some(id))?,
                    None => {},
                }
                Ok(())
            });
        }

        #[unsafe(method(openLibrarySearch:))]
        fn open_library_search(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.article_insertion = None;
                let finder = s.finder.get_or_insert_with(|| Finder::new(self));
                finder.set_picking(false);
                finder.show();
                Ok(())
            });
        }

        #[unsafe(method(submitLibrarySearch:))]
        fn submit_library_search(&self, _sender: &AnyObject) {
            self.run_library_lookup();
        }

        #[unsafe(method(toggleLibraryFilters:))]
        fn toggle_library_filters(&self, _sender: &NSButton) {
            self.with_state(|s| { if let Some(f)=&s.finder {f.toggle_filters();} Ok(()) });
        }

        #[unsafe(method(resetLibraryFilters:))]
        fn reset_library_filters(&self, _sender: &NSButton) {
            self.with_state(|s| { if let Some(f)=&s.finder {f.reset_filters();} Ok(()) });
            self.run_library_lookup();
        }

        #[unsafe(method(filterLibraryResults:))]
        fn filter_library_results(&self, _sender:&NSPopUpButton) {
            let mut refs=false;
            self.with_state(|s| {
                if let Some(f)=&mut s.finder && f.references() {refs=true;f.display(self,0);}
                Ok(())
            });
            if !refs {self.run_library_lookup();}
        }

        #[unsafe(method(pageLibraryResults:))]
        fn page_library_results(&self, sender:&NSButton) {
            self.with_state(|state|{if let Some(view)=&mut state.finder {view.display(self,sender.tag());}Ok(())});
        }

        #[unsafe(method(openLibraryHit:))]
        fn open_library_hit(&self, sender: &NSButton) {
            self.with_state(|s| {
                if let Some((target, query)) = s.finder.as_ref().and_then(|view| view.target(sender.tag())) {
                    let references = s.finder.as_ref().is_some_and(|f| f.references());
                    if references { s.close_preview(); }
                    let result = if let Some(request) = s.article_insertion {
                        s.accept_article_material(request, target)
                    } else if let (FoundMaterial::Question(q), Some(part)) = (&target, s.finder.as_ref().and_then(|v| v.section(sender.tag()))) {
                        s.show_card_question(self, *q)?;
                        if let Some(view) = &mut s.questions {
                            view.focus_section(&s.store, part)?;
                        }
                        Ok(())
                    } else {
                        s.open_found_material(self, target, &query)
                    };
                    if references && result.is_ok() && let Some(finder) = &s.finder {
                        finder.window.orderOut(None);
                    }
                    if let Err(error) = result
                        && let Some(finder) = &s.finder {
                        finder.message(&error.to_string());
                    }
                }
                Ok(())
            });
        }

        #[unsafe(method(openArticles:))]
        fn open_articles(&self, _sender: &AnyObject) {
            self.with_state(|s| s.show_articles(self, None));
        }

        #[unsafe(method(changeWritingMode:))]
        fn change_writing_mode(&self, sender: &NSSegmentedControl) {
            self.with_writing_notes(|view, store| {
                view.flush(store)?;
                view.notes.flush(store)?;
                view.set_view_mode(sender.selectedSegment() == 1);
                if sender.selectedSegment() == 0 {
                    view.notes.reload(self, store)?;
                } else {
                    view.ready_for_writing(store)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(changeWritingTopic:))]
        fn change_writing_topic(&self, _sender:&AnyObject) {
            self.with_state(|state| {
                if let Some(view)=&mut state.articles {
                    view.notes.change_topic(self,&mut state.store)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(moreWritingNotes:))]
        fn more_writing_notes(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if let Some(articles) = &mut state.articles {
                    articles.notes.load_more(self, &mut state.store)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(filterWritingNotes:))]
        fn filter_writing_notes(&self, _sender: &AnyObject) {
            self.with_writing_notes(|view, store| view.notes.reload(self, store));
        }

        #[unsafe(method(toggleWritingMarks:))]
        fn toggle_writing_marks(&self, _sender: &AnyObject) {
            self.with_writing_notes(|view, store| view.notes.toggle_marks(self, store));
        }

        #[unsafe(method(writingNoteChanged:))]
        fn writing_note_changed(&self, _notification: &NSNotification) {
            self.ivars().writing_note_changed.set(true);
        }

        #[unsafe(method(openWritingNote:))]
        fn open_writing_note(&self, sender: &NSButton) {
            self.with_writing_notes(|view, store| view.notes.select(store, sender.tag().max(0) as usize));
        }

        #[unsafe(method(deleteWritingNote:))]
        fn delete_writing_note(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if !crate::plugins::enabled(&state.root) { return Ok(()); }
                state.collect_flags(self);
                let Some(view) = &mut state.articles else { return Ok(()); };
                view.notes.flush(&mut state.store)?;
                match view.notes.source() {
                    Some(writing_notes::Target::Note(book, id)) => {
                        if crate::plugins::confirm_delete(self.mtm(), &view.notes.selected_title(), "这篇笔记的内容、修改记录和关联均可恢复。") {
                            state.archive_board_note(self, &book, id)?;
                        }
                    }
                    Some(writing_notes::Target::Mark(id)) => state.delete_annotation(self, id)?,
                    None => {}
                }
                Ok(())
            });
        }

        #[unsafe(method(openWritingSource:))]
        fn open_writing_source(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                let target = state.articles.as_ref().and_then(|view| view.notes.source());
                if let Some(target) = target {
                    state.close_articles(self)?;
                    match target {
                        crate::writing_notes::Target::Note(book, id) => {
                            state.open_library_book(self, &book)?;
                            state.set_board_visible(true)?;
                            state.switch_reading_board(self.mtm(), id)?;
                        }
                        crate::writing_notes::Target::Mark(id) => state.open_reading_record(self, id)?,
                    }
                }
                Ok(())
            });
        }

        #[unsafe(method(closeWritingWorkspace:))]
        fn close_writing_workspace(&self, _sender: &AnyObject) {
            self.with_state(|state| state.close_articles(self));
        }

        #[unsafe(method(newArticle:))]
        fn new_article(&self, _sender: &AnyObject) {
            self.with_articles(|view, store| view.create(store));
        }

        #[unsafe(method(chooseArticle:))]
        fn choose_article(&self, sender: &NSButton) {
            self.with_articles(|view, store| view.choose(store, sender.tag() as i64));
        }

        #[unsafe(method(openArticleActions:))]
        fn open_article_actions(&self, sender: &NSButton) {
            self.show_navigation(sender, &[
                ("插入资料", "text.badge.plus", sel!(pickArticleMaterial:)),
                ("链接选文", "link", sel!(pickArticleLink:)),
                ("上移段落", "arrow.up", sel!(moveArticleParagraphUp:)),
                ("下移段落", "arrow.down", sel!(moveArticleParagraphDown:)),
                ("导出文稿…", "square.and.arrow.up", sel!(exportArticle:)),
            ]);
        }

        #[unsafe(method(deleteCurrentArticle:))]
        fn delete_current_article(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.collect_flags(self);
                if let Some(view) = &mut state.articles {
                    view.delete_current(&state.store)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(articleTextChanged:))]
        fn article_text_changed(&self, _notice: &NSNotification) {
            self.ivars().article_changed.set(true);
        }

        #[unsafe(method(pickArticleMaterial:))]
        fn pick_article_material(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.pick_article_source(true);
        }

        #[unsafe(method(pickArticleLink:))]
        fn pick_article_link(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.pick_article_source(false);
        }

        #[unsafe(method(moveArticleParagraphUp:))]
        fn move_article_up(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_articles(|view, store| view.move_paragraph(store, false));
        }

        #[unsafe(method(moveArticleParagraphDown:))]
        fn move_article_down(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_articles(|view, store| view.move_paragraph(store, true));
        }

        #[unsafe(method(exportArticle:))]
        fn export_article(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_articles(|view, store| view.export(store));
        }

        #[unsafe(method(openArticleSource:))]
        fn open_article_source(&self, _sender: &AnyObject) {
            if let Some(Some(target)) = self.with_articles(|view, store| {
                view.flush(store)?;
                Ok(view.source_target())
            }) {
                self.with_state(|s| s.open_found_material(self, target, ""));
            }
        }

        #[unsafe(method(newCard:))]
        fn new_card(&self, _sender: &AnyObject) {
            self.with_cards(|view, store| view.new_card(self, store));
        }

        #[unsafe(method(selectCard:))]
        fn select_card(&self, sender: &NSButton) {
            self.with_cards(|view, store| view.select(self, store, sender.tag() as i64));
        }

        #[unsafe(method(cardTextChanged:))]
        fn card_text_changed(&self, _notice: &NSNotification) {
            self.ivars().card_changed.set(true);
        }

        #[unsafe(method(cardKindChanged:))]
        fn card_kind_changed(&self, _sender: &AnyObject) {
            self.with_cards(|view, _| { view.changed(); Ok(()) });
        }

        #[unsafe(method(filterCards:))]
        fn filter_cards(&self, _sender: &AnyObject) {
            self.with_cards(|view, store| view.filter(self, store));
        }

        #[unsafe(method(moreCards:))]
        fn more_cards(&self, _sender: &AnyObject) {
            self.with_cards(|view, store| view.list_cards(self, store, true));
        }

        #[unsafe(method(saveCard:))]
        fn save_card(&self, _sender: &AnyObject) {
            self.with_cards(|view, store| view.save(self, store));
        }

        #[unsafe(method(attachCard:))]
        fn attach_card(&self, _sender: &AnyObject) {
            if self.with_cards(|view, store| view.attach_selected(self, store)) == Some(true) {
                self.with_questions(|view, store| view.update_links(store));
            }
        }

        #[unsafe(method(promoteCard:))]
        fn promote_card(&self, _sender: &AnyObject) {
            if let Some(Some(id)) = self.with_cards(|view, store| view.promote_selected(self, store)) {
                self.with_state(|s| s.show_card_question(self, id));
            }
        }

        #[unsafe(method(openCardQuestion:))]
        fn open_card_question(&self, _sender: &AnyObject) {
            if let Some(Some(id)) = self.with_cards(|view, _| Ok(view.linked_question())) {
                self.with_state(|s| s.show_card_question(self, id));
            }
        }

        #[unsafe(method(reviewCardVersion:))]
        fn review_card_version(&self, _sender: &AnyObject) {
            self.with_cards(|view, store| view.review(self.mtm(), store));
        }

        #[unsafe(method(openReadingWindow:))]
        fn open_reading_window(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.flush_question_draft()?;
                s.flush_cards(self)?;
                s.resume_reader(self)
            });
        }

        #[unsafe(method(exitReading:))]
        fn exit_reading(&self, _sender: &AnyObject) {
            self.with_state(|s| s.finish_reading(self));
        }

        #[unsafe(method(createQuestion:))]
        fn add_question(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.prompt_record(self, store, false));
        }

        #[unsafe(method(createAnswer:))]
        fn add_answer(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.prompt_record(self, store, true));
        }

        #[unsafe(method(selectQuestion:))]
        fn select_question(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.open_canvas_question(store, sender.tag() as i64));
        }

        #[unsafe(method(addTopLevelQuestion:))]
        fn add_top_level_question(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.create_top_level(self, store));
        }

        #[unsafe(method(selectQuestionPage:))]
        fn select_question_page(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.switch_page(self, store, sender.tag() as i64));
        }

        #[unsafe(method(createQuestionPage:))]
        fn create_question_page(&self, sender: &NSButton) {
            self.show_navigation(sender, &[
                ("新建问题页", "plus", sel!(createStandaloneQuestionPage:)),
                ("新建汇总问题页", "square.stack", sel!(createQuestionCollection:)),
            ]);
        }

        #[unsafe(method(createQuestionCollection:))]
        fn create_question_collection(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_questions(|view, store| view.prompt_collection(self, store));
        }

        #[unsafe(method(createStandaloneQuestionPage:))]
        fn create_standalone_question_page(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_questions(|view, store| {
                if let Some(title) = view.prompt_page(self.mtm()) { view.create_page(self, store, &title)?; }
                Ok(())
            });
        }

        #[unsafe(method(closeQuestionEditor:))]
        fn close_question_editor(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.close_editor(store));
        }

        #[unsafe(method(openParentQuestion:))]
        fn open_parent_question(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.open_parent(self, store));
        }

        #[unsafe(method(openDetailChild:))]
        fn open_detail_child(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.show_question(self, store, sender.tag() as i64));
        }

        #[unsafe(method(toggleQuestionReading:))]
        fn toggle_question_reading(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.toggle_reading(store));
        }

        #[unsafe(method(addQuestionExcerpt:))]
        fn add_question_excerpt(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.add_excerpt(store));
        }

        #[unsafe(method(openQuestionExcerpt:))]
        fn open_question_excerpt(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.open_excerpt(store, sender.tag() as i64));
        }

        #[unsafe(method(openQuestionReading:))]
        fn open_question_reading(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.open_question_reading(store, sender.tag() as i64));
        }

        #[unsafe(method(closeQuestionExcerpt:))]
        fn close_question_excerpt(&self, _sender: &AnyObject) {
            self.with_questions(|view, _| { view.close_excerpt(); Ok(()) });
        }

        #[unsafe(method(openReadingBoardFromQuestion:))]
        fn open_reading_board_from_question(&self, sender: &NSButton) {
            self.with_state(|state| {
                let target = state.questions.as_ref().and_then(|view| view.linked_board_at(sender.tag().max(0) as usize));
                if let Some((book, note)) = target {
                    state.open_library_book(self, &book)?;
                    state.set_board_visible(true)?;
                    state.switch_reading_board(self.mtm(), note)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(openQuestionExcerptSource:))]
        fn open_question_excerpt_source(&self, sender: &NSButton) {
            self.with_state(|state| {
                if let Some(view) = &mut state.questions {
                    view.close_editor(&state.store)?;
                }
                state.open_reading_record(self, sender.tag() as i64)
            });
        }

        #[unsafe(method(questionThoughtOptions:))]
        fn question_thought_options(&self, _sender: &AnyObject) {
            self.with_questions(|view, _| { view.thought_options_changed(); Ok(()) });
        }

        #[unsafe(method(saveQuestionThought:))]
        fn save_question_thought(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.save_thought(store));
        }

        #[unsafe(method(replyQuestionThought:))]
        fn reply_question_thought(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.reply_to_thought(store, sender.tag() as i64));
        }

        #[unsafe(method(beginQuestionRevision:))]
        fn begin_question_revision(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| {
                view.begin_revision();
                view.update_links(store)
            });
        }

        #[unsafe(method(zoomQuestionMap:))]
        fn zoom_question_map(&self, sender: &NSButton) {
            self.with_questions(|view, _| { view.zoom(sender.tag()); Ok(()) });
        }

        #[unsafe(method(showWorkspaceHistory:))]
        fn show_workspace_history(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| state.show_workspace_history(self));
        }

        #[unsafe(method(showHistoricalSource:))]
        fn show_historical_source(&self, menu: &NSPopUpButton) {
            self.with_state(|state| {
                let Some(index) = menu.indexOfSelectedItem().checked_sub(1).filter(|index| *index >= 0) else { return Ok(()) };
                if let Some((title, quote)) = state.historical_sources.get(index as usize) {
                    crate::question_view::review_text(self.mtm(), title, "这个版本记录的原文", quote);
                }
                menu.selectItemAtIndex(0);
                Ok(())
            });
        }

        #[unsafe(method(closeWorkspaceHistory:))]
        fn close_workspace_history(&self, _sender: &AnyObject) {
            self.with_questions(|questions, _| { questions.close_history(); Ok(()) });
        }

        #[unsafe(method(openWorkspaceHistoryEntry:))]
        fn open_workspace_history_entry(&self, sender: &NSButton) {
            self.with_state(|state| state.open_workspace_history_entry(self, sender.tag() as usize));
        }

        #[unsafe(method(returnToQuestionMap:))]
        fn return_to_question_map(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_questions(|questions, store| questions.close_editor(store));
        }

        #[unsafe(method(openWorkspaceSync:))]
        fn open_workspace_sync(&self, sender: &NSButton) {
            if self.ivars().navigation.borrow().as_ref().is_some_and(|pane| pane.isShown()) {
                self.close_navigation();
                return;
            }
            let status = self.ivars().state.get().and_then(|state| {
                state.try_borrow().ok().map(|state| {
                    if state.cloud_sync_job.is_none() && let Some(hint) = state.sync_schedule.pause_hint() {
                        return hint;
                    }
                    state.cloud_sync_status.clone()
                })
            }).unwrap_or_else(|| "资料保存在本机".into());
            let info = self.ivars().state.get().and_then(|cell|cell.try_borrow().ok().map(|s| {
                let recent = crate::workspace_settings::sync_info(&s.store,s.sync_schedule.minutes);
                let pending = s.sync_generation.is_none() && s.sync_schedule.has_upload() &&
                    crate::sync_schedule::Generation::read(&s.store).is_ok_and(|g| s.sync_schedule.changed(g));
                (recent,pending)
            })).unwrap_or_default();
            let menu = crate::workspace_settings::sync_menu(self, &status, &info.0, info.1);
            self.show_tool_popover(sender, &menu);
        }

        #[unsafe(method(openNativeDataSync:))]
        fn open_native_data_sync(&self, sender: &NSButton) {
            let Some(operation) = crate::native_sync::Operation::from_tag(sender.tag()) else {return;};
            self.close_navigation();
            let Some((status,busy))=self.ivars().state.get().and_then(|state| {
                state.try_borrow().ok().map(|state| (state.cloud_sync_status.clone(), state.cloud_sync_job.is_some()))
            }) else {return;};
            if busy {
                let alert = NSAlert::new(self.mtm());
                alert.setMessageText(&ns(&status));
                alert.runModal();
                return;
            }
            let request = match crate::native_sync::prompt(self.mtm(), operation) {
                Ok(Some(request)) => request,
                Ok(None) => return,
                Err(error) => {
                    self.with_state(|state| { state.report_cloud_sync(self, Err(error.to_string())); Ok(()) });
                    return;
                }
            };
            self.with_state(|state| {
                if let Err(error) = state.start_cloud_sync(self, request) {
                    state.report_cloud_sync(self, Err(error.to_string()));
                }
                Ok(())
            });
        }

        #[unsafe(method(configureAutoSync:))]
        fn configure_auto_sync(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                use crate::sync_schedule::OPTIONS;
                let alert = NSAlert::new(self.mtm());
                alert.setMessageText(&ns("自动同步"));
                alert.setInformativeText(&ns("到达所选间隔且本机有改动时，上传到坚果云。云端有不同版本时，请先查看云端副本。"));
                let choices = NSPopUpButton::initWithFrame_pullsDown(self.mtm().alloc(),
                    rect(0.0, 0.0, 250.0, 27.0), false);
                for (index, minutes) in OPTIONS.into_iter().enumerate() {
                    let label = if minutes == 0 { "手动同步".to_string() } else { format!("每 {minutes} 分钟") };
                    choices.addItemWithTitle(&ns(&label));
                    if minutes == state.sync_schedule.minutes {
                        choices.selectItemAtIndex(index as isize);
                    }
                }
                alert.setAccessoryView(Some(&choices));
                alert.addButtonWithTitle(&ns("保存"));
                alert.addButtonWithTitle(&ns("取消"));
                if alert.runModal() != NSAlertFirstButtonReturn { return Ok(()); }
                let Some(minutes) = OPTIONS.get(choices.indexOfSelectedItem() as usize) else { return Ok(()); };
                state.sync_schedule.set(&state.root, *minutes)?;
                state.cloud_sync_status = choices.titleOfSelectedItem().map_or_else(
                    || "自动同步设置已保存".into(), |title| format!("自动同步设置 · {title}"));
                Ok(())
            });
        }

        #[unsafe(method(openNativeOss:))]
        fn open_native_oss(&self, sender: &NSButton) {
            use crate::oss_backup::{self, Action};
            self.close_navigation();
            self.with_state(|state| {
                if state.oss_backup_job.is_some() {
                    state.update_alert(self, "OSS 正在处理备份", "处理完成后会显示结果。");
                    return Ok(());
                }
                let action = match sender.tag() {
                    0 => {
                        let Some(config) = state.oss_connection_form(self)? else { return Ok(()); };
                        Action::Check(config)
                    }
                    1 => {
                        let alert = NSAlert::new(self.mtm());
                        alert.setMessageText(&ns("备份到阿里云 OSS？"));
                        alert.setInformativeText(&ns("上传当前笔记、批注、草稿和书籍到设置的 Bucket，创建一份带时间的备份。"));
                        alert.addButtonWithTitle(&ns("备份"));
                        alert.addButtonWithTitle(&ns("取消"));
                        if alert.runModal() != NSAlertFirstButtonReturn { return Ok(()); }
                        state.collect_flags(self);
                        state.flush_library(self)?;
                        Action::Save
                    }
                    2 => Action::List,
                    3 => {
                        let alert = NSAlert::new(self.mtm());
                        alert.setMessageText(&ns("清除本机保存的 OSS 连接？"));
                        alert.setInformativeText(&ns("之后可以重新连接同一个 Bucket 查找已有备份。"));
                        alert.addButtonWithTitle(&ns("取消"));
                        alert.addButtonWithTitle(&ns("清除连接"));
                        if alert.runModal() == NSAlertSecondButtonReturn { oss_backup::forget()?; }
                        return Ok(());
                    }
                    _ => return Ok(()),
                };
                state.start_oss_backup(self, action);
                Ok(())
            });
        }

        #[unsafe(method(checkNativeUpdate:))]
        fn check_native_update(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if state.update_job.is_some() {
                    state.update_alert(self, "更新任务正在进行", "检查或下载完成后会显示结果。");
                } else {
                    match crate::laptop_update::check(crate::laptop_update::CURRENT.into()) {
                        Ok(job) => state.update_job = Some(job),
                        Err(error) => state.update_alert(self, "无法检查更新", &error.to_string()),
                    }
                }
                Ok(())
            });
        }

        #[unsafe(method(openReleasePage:))]
        fn open_release_page(&self, _sender: &AnyObject) {
            if let Some(url) = NSURL::URLWithString(&ns(&crate::laptop_update::release_page())) {
                NSWorkspace::sharedWorkspace().openURL(&url);
            }
        }

        #[unsafe(method(openAuthorLetter:))]
        fn open_author_letter(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_questions(|questions, _| questions.author_letter(self));
        }

        #[unsafe(method(acknowledgeAuthorLetter:))]
        fn acknowledge_author_letter(&self, _sender: &AnyObject) {
            self.with_questions(|questions, store| questions.finish_author_letter(store));
        }

        #[unsafe(method(startFirstQuestion:))]
        fn start_first_question(&self, _sender: &AnyObject) {
            self.with_questions(|questions, store| questions.start_first_question(self, store));
        }

        #[unsafe(method(openWorkspaceSettings:))]
        fn open_workspace_settings(&self, _sender: &AnyObject) {
            self.with_questions(|questions, _| questions.show_settings(self));
        }

        #[unsafe(method(closeWorkspaceSettings:))]
        fn close_workspace_settings(&self, _sender: &AnyObject) {
            self.with_questions(|questions, _| { questions.close_settings(); Ok(()) });
        }

        #[unsafe(method(openWorkspacePreference:))]
        fn open_workspace_preference(&self, sender: &NSButton) {
            self.close_navigation();
            let preference = crate::workspace_settings::Preference::from_tag(sender.tag());
            self.with_questions(|questions, store| questions.show_preference(self, store, preference));
        }

        #[unsafe(method(closeWorkspacePreference:))]
        fn close_workspace_preference(&self, _sender: &AnyObject) {
            self.with_questions(|questions, _| { questions.close_preference(); Ok(()) });
        }

        #[unsafe(method(openPluginMarket:))]
        fn open_plugin_market(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if state.plugin_market_job.is_some() {
                    state.update_alert(self, "正在读取插件市场", "读取完成后会显示结果。");
                } else {
                    state.plugin_market_job = Some(crate::plugins::browse_market(None)?);
                }
                Ok(())
            });
        }

        #[unsafe(method(openNativePlugins:))]
        fn open_native_plugins(&self, sender: &NSButton) {
            self.with_state(|state| {
                let action = sender.tag();
                if action == crate::plugins::MANAGE_BUILTIN {
                    state.collect_flags(self);
                    state.flush_library(self)?;
                }
                if crate::plugins::manage(self.mtm(), &state.store, &state.root, action)? {
                    state.refresh_archived_material(self)?;
                }
                state.reload_board_menu()?;
                state.selection_actions.setHidden(true);
                if let Some(view) = &state.cards { view.update_delete(&state.store); }
                if let Some(view) = &state.reading_records { view.update_delete(&state.root); }
                if let Some(view) = &state.articles {
                    view.update_delete(&state.store);
                    view.notes.update_delete(&state.store);
                }
                if let Some(questions) = &mut state.questions {
                    questions.update_delete(&state.store);
                    questions.show_preference(self, &state.store, crate::workspace_settings::Preference::Plugins)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(showNativeGuide:))]
        fn show_native_guide(&self, _sender: &AnyObject) {
            let m = self.mtm();
            let guide =
                "问题图\n点击一个问题进入记录。修订时写明原因，旧版本保留在问题窗口。归档后，可以在设置中恢复分支。\n\n读书\n选中文字后，可高亮或做过程笔记。打开右侧笔记板时，也可以将选文直接拖入笔记。每本书可以写多篇笔记。\n\n文稿\n从读书或 Zotero 查回自己的笔记，由你决定引用哪些资料，原文和你的理解分别保留。\n\n资料\n从设置导出完整本地备份。恢复时选择独立目录，可以先核对书籍、笔记和草稿。";
            let (scroll, text) = reading_text(m, rect(0.0, 0.0, 493.0, 384.0), guide, false);
            text.setFont(Some(&NSFont::systemFontOfSize(15.0)));
            let alert = NSAlert::new(m);
            alert.setMessageText(&ns("使用说明"));
            alert.setAccessoryView(Some(&scroll));
            alert.addButtonWithTitle(&ns("关闭"));
            alert.runModal();
        }

        #[unsafe(method(newCrossQuestion:))]
        fn new_cross_question(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.prompt_cross(self, store));
        }

        #[unsafe(method(adjustCrossSources:))]
        fn edit_cross_sources(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.choose_new_sources(self, store));
        }

        #[unsafe(method(toggleCrossBranch:))]
        fn toggle_cross_branch(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.toggle_branch(self, store, sender.tag() as i64));
        }

        #[unsafe(method(openCrossSource:))]
        fn open_cross_source(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.open_cross_source(self, store));
        }

        #[unsafe(method(saveQuestionVersion:))]
        fn save_question_version(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.commit(self, store));
        }

        #[unsafe(method(reviewQuestionVersion:))]
        fn review_question_version(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.review(self.mtm(), store, sender.tag() as i64));
        }

        #[unsafe(method(openQuestionMore:))]
        fn open_question_more(&self, sender: &NSButton) {
            let in_summary = self.ivars().state.get().and_then(|state| state.try_borrow().ok())
                .and_then(|state| state.questions.as_ref().map(Questions::in_collection)).unwrap_or(false);
            let mut menu = Vec::new();
            if in_summary {
                menu.push(("调整本页位置…", "arrow.up.and.down.and.arrow.left.and.right", sel!(rearrangeCollectionQuestion:)));
                menu.push(("仅移出本页及其分支", "rectangle.portrait.and.arrow.right", sel!(removeCollectionQuestion:)));
            }
            menu.push(("归档原问题…", "archivebox", sel!(archiveActiveQuestion:)));
            self.show_navigation(sender, &menu);
        }

        #[unsafe(method(rearrangeCollectionQuestion:))]
        fn rearrange_collection_question(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_questions(|view, store| view.rearrange_projection(self, store));
        }

        #[unsafe(method(removeCollectionQuestion:))]
        fn remove_collection_question(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_questions(|view, store| view.remove_from_projection(self, store));
        }

        #[unsafe(method(archiveActiveQuestion:))]
        fn archive_active_question(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_questions(|view, store| view.archive_active(self, store));
        }

        #[unsafe(method(deleteActiveQuestion:))]
        fn delete_active_question(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.delete_active(self, store));
        }

        #[unsafe(method(deleteCurrentCard:))]
        fn delete_current_card(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.collect_flags(self);
                if let Some(view) = &mut state.cards
                    && view.delete_selected(self, &mut state.store)?
                    && let Some(questions) = &mut state.questions {
                    questions.filter_cards(self, &state.store, false)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(recoverArchivedQuestions:))]
        fn recover_archived_questions(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_questions(|view, store| view.recover_archives(self, store));
        }

        #[unsafe(method(toggleQuestionConnections:))]
        fn toggle_question_connections(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.toggle_connections(store));
        }

        #[unsafe(method(addQuestionConnection:))]
        fn add_question_connection(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.add_manual_connection(store));
        }

        #[unsafe(method(removeQuestionConnection:))]
        fn remove_question_connection(&self, sender: &NSButton) {
            self.with_questions(|view, store| view.remove_manual_connection(store, sender.tag() as i64));
        }

        #[unsafe(method(toggleQuestionHistory:))]
        fn toggle_question_history(&self, _sender: &AnyObject) {
            self.with_questions(|view, store| view.toggle_history(store));
        }

        #[unsafe(method(saveCurrentWriting:))]
        fn save_current_writing(&self, _sender: &AnyObject) {
            let (in_articles, in_cards, in_questions, in_process, in_connection) = self.ivars().state.get().and_then(|state| {
                let state = state.try_borrow().ok()?;
                Some((state.articles.as_ref().is_some_and(|articles| articles.window.isKeyWindow()),
                      state.cards.as_ref().is_some_and(|cards| cards.window.isKeyWindow()),
                      state.questions.as_ref().is_some_and(Questions::editing),
                      state.process_editor.as_ref().is_some_and(|editor| editor.window.isKeyWindow()),
                      state.connection_editor.as_ref().is_some_and(|editor| editor.window.isKeyWindow())))
            }).unwrap_or_default();
            if in_connection {
                self.commit_open_connection();
            } else if in_process {
                self.commit_open_process_draft();
            } else if in_articles {
                self.with_state(|state| {
                    if let Some(articles)=&mut state.articles {
                        if articles.notes.view.isHidden() { articles.save_version(&state.store)?; }
                        else { articles.notes.flush(&mut state.store)?; }
                    }
                    Ok(())
                });
            } else if in_cards {
                self.with_cards(|view, store| view.save(self, store));
            } else if in_questions {
                self.with_questions(|view, store| view.commit(self, store));
            } else {
                self.with_state(|s| {
                    s.collect_flags(self);
                    s.save_board()
                });
            }
        }

        #[unsafe(method(readingSelectionChanged:))]
        fn reading_selection_changed(&self, notification: &NSNotification) {
            self.ivars().reader_selection_changed.set(true);
            if let Some(text) = notification.object().and_then(|object| object.downcast::<NSTextView>().ok())
                && let Some(state) = self.ivars().state.get().and_then(|cell| cell.try_borrow().ok())
            {
                state.epub_view.note_selection(&text);
                state.compare.epub.note_selection(&text);
            }
        }

        #[unsafe(method(pdfViewportResized:))]
        fn pdf_viewport_resized(&self, _notification: &NSNotification) {
            self.ivars().reader_resized.set(true);
        }

        #[unsafe(method(pdfPageChanged:))]
        fn page_changed(&self, _notification: &NSNotification) {
            self.ivars().page_changed.set(true);
        }

        #[unsafe(method(compareLocationChanged:))]
        fn compare_location_changed(&self, _notification: &NSNotification) {
            self.ivars().compare_changed.set(true);
        }

        #[unsafe(method(tick:))]
        fn tick(&self, timer: &NSTimer) {
            let smoke = self.ivars().smoke.borrow_mut().take();
            if let Some(smoke) = smoke {
                let awaiting_kill = matches!(smoke.mode, SmokeMode::CrashArm | SmokeMode::BackupArm);
                let result = match smoke.mode {
                    SmokeMode::Pdf => self.smoke(&smoke.pdf),
                    SmokeMode::ReopenPdf => self.smoke_reopen(),
                    SmokeMode::Scan => self.smoke_scan(&smoke.pdf, false),
                    SmokeMode::ScanFallback => self.smoke_scan(&smoke.pdf, true),
                    SmokeMode::BookScan => self.smoke_book_scan(&smoke.pdf),
                    SmokeMode::Zotero => self.smoke_zotero(&smoke.pdf),
                    SmokeMode::ReadingRecords => self.smoke_reading_records(&smoke.pdf),
                    SmokeMode::ReadingBoards => self.smoke_reading_boards(&smoke.pdf),
                    SmokeMode::PdfChapters => self.smoke_pdf_chapters(&smoke.pdf, false),
                    SmokeMode::ReopenPdfChapters => self.smoke_pdf_chapters(&smoke.pdf, true),
                    SmokeMode::Connections => self.smoke_connections(&smoke.pdf, false),
                    SmokeMode::ReopenConnections => self.smoke_connections(&smoke.pdf, true),
                    SmokeMode::Epub => self.smoke_epub(&smoke.pdf),
                    SmokeMode::EpubCover => self.smoke_epub_cover(&smoke.pdf),
                    SmokeMode::ReopenEpub => self.smoke_epub_reopen(),
                    SmokeMode::EpubPages => self.smoke_epub_pages(&smoke.pdf, false),
                    SmokeMode::ReopenEpubPages => self.smoke_epub_pages(&smoke.pdf, true),
                    SmokeMode::Compare => self.smoke_comparison(&smoke.pdf, false),
                    SmokeMode::ReopenCompare => self.smoke_comparison(&smoke.pdf, true),
                    SmokeMode::CompareScan => self.smoke_comparison_scan(&smoke.pdf),
                    SmokeMode::Questions => self.smoke_questions(&smoke.pdf, false),
                    SmokeMode::ReopenQuestions => self.smoke_questions(&smoke.pdf, true),
                    SmokeMode::Cards => self.smoke_cards(false),
                    SmokeMode::ReopenCards => self.smoke_cards(true),
                    SmokeMode::Cross => self.smoke_cross(false),
                    SmokeMode::ReopenCross => self.smoke_cross(true),
                    SmokeMode::QuestionPages => self.smoke_question_pages(),
                    SmokeMode::Interface => self.smoke_interface(&smoke.pdf),
                    SmokeMode::ReaderPolish => self.smoke_reader_polish(&smoke.pdf),
                    SmokeMode::MigratedLibrary => self.smoke_migrated_library(),
                    SmokeMode::FindMaterials => self.smoke_materials(&smoke.pdf, false),
                    SmokeMode::ReopenMaterials => self.smoke_materials(&smoke.pdf, true),
                    SmokeMode::Articles => self.smoke_articles(&smoke.pdf, false),
                    SmokeMode::ReopenArticles => self.smoke_articles(&smoke.pdf, true),
                    SmokeMode::Recovery => self.smoke_recovery(&smoke.pdf, false),
                    SmokeMode::ReopenRecovery => self.smoke_recovery(&smoke.pdf, true),
                    SmokeMode::Shelf => self.smoke_shelf(&smoke.pdf, false),
                    SmokeMode::ReopenShelf => self.smoke_shelf(&smoke.pdf, true),
                    SmokeMode::CrashArm => self.smoke_crash_arm(&smoke.pdf),
                    SmokeMode::ReopenCrash => self.smoke_crash_reopen(&smoke.pdf),
                    SmokeMode::BackupArm => self.smoke_backup_arm(&smoke.pdf),
                    SmokeMode::Scale => self.smoke_scale(&smoke.pdf),
                };
                let details = match &result {
                    Ok(value) => serde_json::json!({ "ok": true, "checks": value }),
                    Err(error) => serde_json::json!({ "ok": false, "error": error.to_string() }),
                };
                if let Err(e) = std::fs::write(&smoke.result, details.to_string()) {
                    eprintln!("{e}");
                }
                if !awaiting_kill || result.is_err() {
                    NSApplication::sharedApplication(self.mtm()).stop(None);
                }
                return;
            }
            self.with_state(|s| {
                s.collect_flags(self);
                // Slow down maintenance when no one is interacting. Drafts and
                // network jobs keep polling; input actions still run immediately.
                let app = NSApplication::sharedApplication(self.mtm());
                let last = app.currentEvent().map(|ev| ev.timestamp()).unwrap_or_default();
                let idle = !app.isActive() || NSProcessInfo::processInfo().systemUptime() - last > 12.;
                if idle && !s.scan.pending() && !s.compare.scan.pending() && s.page_due.is_none()
                    && s.compare_due.is_none() && s.shelf_lookup.is_none() && !s.draft_due.pending()
                    && !self.ivars().reader_resized.get() && !self.ivars().reader_selection_changed.get() {
                    timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(if app.isActive(){0.28}else{0.6}));
                }
                if let Some(questions) = &mut s.questions {
                    questions.poll(&s.store);
                }
                if let Some(cards) = &mut s.cards {
                    cards.poll(self, &mut s.store);
                }
                if let Some(articles) = &mut s.articles {
                    articles.poll(&s.store);
                    articles.notes.poll(&mut s.store);
                }
                if let Some(process) = &mut s.process_editor {
                    process.poll(&s.store);
                }
                if let Some(connection) = &mut s.connection_editor {
                    connection.poll(&s.store);
                }
                s.poll_shelf_matches(self)?;
                s.poll_import(self)?;
                s.poll_zotero(self)?;
                if let Some(records) = &mut s.reading_records { records.poll(self, &s.root); }
                s.poll_backup()?;
                s.poll_cloud_sync(self);
                s.poll_sync_schedule(self);
                s.poll_update(self);
                s.poll_oss_backup(self);
                s.poll_plugin_market(self);
                s.poll_pdf_export();
                if let Some(recovery) = &mut s.recovery { recovery.poll(); }
                s.poll_book_scan();
                s.poll_search(self);
                if let Some(finder) = &mut s.finder { finder.poll(self); }
                s.poll_epub_pages();
                s.poll_pdf_scan()?;
                let reading = s.reader_visible() || s.reader_overlay.is_none();
                if let Some(message) = s.compare.poll(&s.store, reading && !s.scan.busy())? {
                    s.compare.ocr_status(&message);
                    if message.contains("失败") || message.contains("未存入") {
                        s.message(&format!("对照书 · {message}"));
                    }
                }
                if self.ivars().reader_selection_changed.get() && NSEvent::pressedMouseButtons() == 0 {
                    self.ivars().reader_selection_changed.set(false);
                    s.refresh_selection_actions();
                }
                let pointer_down = NSEvent::pressedMouseButtons() != 0;
                if self.ivars().epub_resize_pending.replace(false) {
                    s.finish_epub_resize();
                }
                if !pointer_down && self.ivars().reader_resized.replace(false) {
                    if s.epub.is_some() {
                        s.layout_epub_body();
                        s.update_epub_page_field();
                    } else if let Some(page) = s.reader_page() {
                        s.layout_pdf_view(page);
                    }
                }
                let now = Instant::now();
                s.margin_hover.poll(now);
                if s.focus_shelf.is_some() && s.reader_visible() && !pointer_down {
                    s.reveal_focus_header();
                }
                if !s.follow_process_notes { s.place_pinned_notes(); }
                s.place_reading_folders();
                s.place_epub_toc();
                if s.draft_due.ready(now) && !s.composing_reading_note() {
                    if let Err(error) = s.flush_draft() {
                        s.draft_due.retry(now);
                        return Err(error);
                    }
                }
                if reading && !pointer_down && s.page_due.is_some_and(|deadline| deadline <= now) {
                    s.page_due = None;
                    s.update_page()?;
                }
                if reading && !pointer_down && s.compare_due.is_some_and(|deadline| deadline <= now) {
                    s.compare_due = None;
                    s.compare.refresh(&s.store, !s.scan.busy())?;
                }
                if s.reader_visible() {
                    s.scan.redraw_selection();
                    s.compare.scan.redraw_selection();
                    if !pointer_down {
                        s.refresh_process_margins(self)?;
                        s.refresh_following_process_notes(self)?;
                    }
                }
                Ok(())
            });
        }

        #[unsafe(method(importBook:))]
        fn import_book(&self, _sender: &AnyObject) {
            self.choose_book_to_import(None, false);
        }

        #[unsafe(method(chooseLibrary:))]
        fn choose_library(&self, sender: &NSButton) {
            if self.ivars().navigation.borrow().as_ref().is_some_and(|pane| pane.isShown()) {
                self.close_navigation();
            } else {
                self.show_library_picker(sender);
            }
        }

        #[unsafe(method(openShelf:))]
        fn open_shelf(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| {
                state.set_board_visible(false)?;
                state.set_shelf_rail_visible(true);
                if state.reader_visible() {
                    state.refresh_shelf_rail(self)?;
                }
                state.resume_reader(self)
            });
        }

        #[unsafe(method(toggleReadingShelf:))]
        fn toggle_reading_shelf(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                let open = state.reading_shelf.view.isHidden();
                state.set_shelf_rail_visible(open);
                if open { state.refresh_shelf_rail(self)?; }
                Ok(())
            });
        }

        #[unsafe(method(backToLibraryPicker:))]
        fn back_to_library_picker(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.finish_reading(self)?;
                if let Some(questions) = &state.questions { self.show_library_picker(questions.library_picker()); }
                Ok(())
            });
        }

        #[unsafe(method(importRailBook:))]
        fn import_rail_book(&self, _sender: &AnyObject) {
            let folder = self.ivars().state.get().and_then(|state| state.try_borrow().ok())
                .and_then(|state| state.reading_shelf.folder());
            self.choose_book_to_import(folder, false);
        }

        #[unsafe(method(filterReadingShelf:))]
        fn filter_reading_shelf(&self, _sender: &AnyObject) {
            self.with_state(|state| state.refresh_shelf_rail(self));
        }

        #[unsafe(method(clearReadingShelfSearch:))]
        fn clear_reading_shelf_search(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.reading_shelf.clear_query();
                state.refresh_shelf_rail(self)
            });
        }

        #[unsafe(method(openReadingFolders:))]
        fn open_reading_folders(&self, _sender: &NSButton) {
            if let Some(popover) = self.ivars().navigation.borrow_mut().take() {
                popover.close();
            }
            self.with_state(|state| {
                state.toggle_reading_folders(self)
            });
        }

        #[unsafe(method(dismissReadingPopover:))]
        fn dismiss_reading_popover(&self, _sender: &AnyObject) {
            self.close_navigation();
        }

        #[unsafe(method(chooseReadingCollection:))]
        fn choose_reading_collection(&self, sender: &NSButton) {
            self.close_navigation();
            self.with_state(|state| {
                state.reading_shelf.select_collection(sender.tag() as i64);
                state.refresh_shelf_rail(self)
            });
        }

        #[unsafe(method(createReadingFolder:))]
        fn create_reading_folder(&self, _sender: &AnyObject) {
            self.edit_reading_folder(None);
        }

        #[unsafe(method(renameReadingFolder:))]
        fn rename_reading_folder(&self, sender: &NSButton) {
            self.edit_reading_folder(Some(sender.tag() as i64));
        }

        #[unsafe(method(removeReadingFolder:))]
        fn remove_reading_folder(&self, sender: &NSButton) {
            let id = sender.tag() as i64;
            self.close_navigation();
            let Some(folder) = self.reading_folder(id) else { return; };
            if self.ivars().state.get().and_then(|state| state.try_borrow().ok())
                .is_some_and(|state| crate::plugins::enabled(&state.root)) {
                if crate::plugins::confirm_delete(self.mtm(), &folder.name, "文件夹中的书会暂时显示在「未分类」。恢复文件夹后，原分类会重新显示。") {
                    self.with_state(|state| {
                        crate::plugin_archive::change(&state.store, crate::plugin_archive::Kind::Folder, &id.to_string(), true)?;
                        if state.reading_shelf.folder()==Some(id) { state.reading_shelf.select_collection(-1); }
                        state.reload_books()?;
                        state.refresh_shelf_rail(self)
                    });
                }
                return;
            }
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(&ns(&format!("移除「{}」？", folder.name)));
            alert.setInformativeText(&ns("其中的书籍会移到「未分类」，书籍、笔记和阅读进度都会保留。"));
            alert.addButtonWithTitle(&ns("取消"));
            alert.addButtonWithTitle(&ns("移除文件夹"));
            if alert.runModal() == NSAlertSecondButtonReturn {
                self.with_state(|state| {
                    state.store.remove_book_folder(id)?;
                    if state.reading_shelf.folder()==Some(id) { state.reading_shelf.select_collection(-1); }
                    state.reload_books()?;
                    state.refresh_shelf_rail(self)
                });
            }
        }

        #[unsafe(method(openReadingShelfBook:))]
        fn open_reading_shelf_book(&self, sender: &NSButton) {
            self.with_state(|state| {
                if let Some(id) = state.reading_shelf.book(sender.tag() as usize).map(str::to_owned)
                    && let Err(error) = state.open_library_book(self, &id)
                {
                    let alert = NSAlert::new(self.mtm());
                    alert.setMessageText(&ns("无法打开这本书"));
                    alert.setInformativeText(&ns(&error.to_string()));
                    alert.addButtonWithTitle(&ns("好"));
                    alert.runModal();
                }
                Ok(())
            });
        }

        #[unsafe(method(openReadingBookMenu:))]
        fn open_reading_book_menu(&self, sender: &NSButton) {
            let index = sender.tag();
            self.close_navigation();
            self.with_state(|state| {
                let Some(id)=state.reading_shelf.book(index as usize) else { return Ok(()); };
                let Some(book)=state.books.iter().find(|book|book.id==id) else { return Ok(()); };
                let m=self.mtm();
                let archive = crate::plugins::enabled(&state.root);
                let extra = if archive { 33.0 } else { 0.0 };
                let surface=appearance::surface(m,rect(0.0,0.0,178.0,78.0+extra),&crate::reader_header::note_paper());
                let title=if book.finished {"取消已读完标记"} else {"标记已读完"};
                let mut items = vec![(title,sel!(markReadingBookFinished:),"checkmark.circle",41.0+extra),
                    ("移动到文件夹",sel!(moveReadingBook:),"folder",8.0+extra)];
                if archive { items.push(("删除图书",sel!(archiveShelfBook:),"trash",8.0)); }
                for (title,action,icon,y) in items {
                    let item=button(self,title,action,rect(8.0,y,162.0,29.0));
                    appearance::toolbar_button(&item);
                    appearance::add_icon(&item,icon);
                    item.setAlignment(NSTextAlignment::Left);
                    item.setTag(index);
                    if action == sel!(archiveShelfBook:) { item.setIdentifier(Some(&ns(&book.id))); }
                    surface.addSubview(&item);
                }
                self.show_tool_popover(sender,&surface);
                Ok(())
            });
        }

        #[unsafe(method(archiveShelfBook:))]
        fn archive_shelf_book(&self, sender: &NSButton) {
            self.close_navigation();
            self.with_state(|state| {
                if !crate::plugins::enabled(&state.root) {return Ok(());}
                let Some(id)=sender.identifier().map(|id|id.to_string()) else {return Ok(());};
                let Some(book)=state.books.iter().find(|book|book.id==id).cloned() else {return Ok(());};
                if crate::plugins::confirm_delete(self.mtm(), &book.title, "这本书会从书架收起，书籍原件与笔记仍可恢复。") {
                    state.collect_flags(self);
                    state.flush_library(self)?;
                    crate::plugin_archive::change(&state.store,crate::plugin_archive::Kind::Book,&book.id,true)?;
                    state.refresh_archived_material(self)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(markReadingBookFinished:))]
        fn mark_reading_book_finished(&self, sender: &NSButton) {
            let index=sender.tag();
            self.close_navigation();
            self.with_state(|state| {
                let Some(id)=state.reading_shelf.book(index as usize) else { return Ok(()); };
                let Some(book)=state.books.iter().find(|book|book.id==id) else { return Ok(()); };
                state.store.set_book_finished(id,!book.finished)?;
                state.reload_books()?;
                state.refresh_shelf_rail(self)
            });
        }

        #[unsafe(method(moveReadingBook:))]
        fn move_reading_book(&self, sender: &NSButton) {
            let index=sender.tag();
            self.close_navigation();
            let Some((book,folders))=self.ivars().state.get().and_then(|cell| {
                let state=cell.try_borrow().ok()?;
                let id=state.reading_shelf.book(index as usize)?;
                let book=state.books.iter().find(|book|book.id==id)?.clone();
                Some((book,state.store.book_folders().ok()?))
            }) else { return; };
            if let Some(folder)=bookshelf_view::book_destination(self,&book,&folders) {
                self.with_state(|state| {
                    state.store.move_book_to_folder(&book.id,folder)?;
                    state.reload_books()?;
                    state.refresh_shelf_rail(self)
                });
            }
        }

        #[unsafe(method(openZotero:))]
        fn open_zotero(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| {
                let connected = state.store.db.prepare_cached("SELECT 1 FROM local_interface_flags WHERE key='zotero-local-connected'")?.exists([])?;
                if connected { return state.present_zotero(self); }
                let questions = state.questions.get_or_insert_with(|| Questions::new(self));
                questions.close_settings();
                questions.show(self, &state.store)?;
                questions.show_zotero_consent(self)
            });
        }

        #[unsafe(method(closeZoteroConsent:))]
        fn close_zotero_consent(&self, _sender: &AnyObject) {
            self.with_questions(|questions, _| { questions.close_zotero_consent(); Ok(()) });
        }

        #[unsafe(method(confirmZoteroConnection:))]
        fn confirm_zotero_connection(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.store.db.execute("INSERT OR IGNORE INTO local_interface_flags VALUES('zotero-local-connected',1)", [])?;
                state.present_zotero(self)
            });
        }

        #[unsafe(method(backFromZotero:))]
        fn back_from_zotero(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.close_zotero();
                if let Some(questions) = &state.questions { self.show_library_picker(questions.library_picker()); }
                Ok(())
            });
        }

        #[unsafe(method(exitZoteroReading:))]
        fn exit_zotero_reading(&self, _sender: &AnyObject) {
            self.with_state(|state| { state.close_zotero(); Ok(()) });
        }

        #[unsafe(method(refreshZotero:))]
        fn refresh_zotero(&self, _sender: &AnyObject) {
            self.with_zotero(|view, _| view.fetch(true, 0));
        }

        #[unsafe(method(filterZoteroReadingStatus:))]
        fn filter_zotero_reading_status(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if let Some(view) = &mut state.zotero { view.refresh_reading_status(self, &state.store)?; }
                Ok(())
            });
        }

        #[unsafe(method(filterZotero:))]
        fn filter_zotero(&self, _sender: &AnyObject) {
            self.with_zotero(|view, _| view.fetch(false, 0));
        }

        #[unsafe(method(openZoteroFolders:))]
        fn open_zotero_folders(&self, sender: &NSButton) {
            if self.ivars().navigation.borrow().as_ref().is_some_and(|p| p.isShown()) {
                self.close_navigation();
                return;
            }
            self.with_zotero(|view, _| {
                self.show_tool_popover(sender,&view.folder_drawer(self));
                Ok(())
            });
        }

        #[unsafe(method(chooseZoteroCategory:))]
        fn choose_zotero_category(&self, sender: &NSButton) {
            self.close_navigation();
            self.with_zotero(|view,_|view.choose_category(sender.tag()));
        }

        #[unsafe(method(previousZotero:))]
        fn previous_zotero(&self, _sender: &AnyObject) {
            self.with_zotero(|view, _| view.page(-1));
        }

        #[unsafe(method(nextZotero:))]
        fn next_zotero(&self, _sender: &AnyObject) {
            self.with_zotero(|view, _| view.page(1));
        }

        #[unsafe(method(openZoteroRow:))]
        fn open_zotero_row(&self, sender: &NSButton) {
            if let Ok(index) = usize::try_from(sender.tag()) {
                self.with_zotero(|view, root| view.choose(root, index));
            }
        }

        #[unsafe(method(importShelfBook:))]
        fn import_shelf_book(&self, _sender: &AnyObject) {
            let folder = self.shelf_value(Shelf::active_folder).flatten();
            self.choose_book_to_import(folder.map(|folder| folder.id), true);
        }

        #[unsafe(method(filterShelf:))]
        fn filter_shelf(&self, _sender: &AnyObject) {
            self.with_shelf(|shelf, state| { shelf.filter(&state.books); Ok(()) });
        }

        #[unsafe(method(selectShelfRow:))]
        fn select_shelf_row(&self, _sender: &AnyObject) {
            self.with_shelf(|shelf, _| { shelf.update_actions(); Ok(()) });
        }

        #[unsafe(method(openShelfBook:))]
        fn open_shelf_book(&self, _sender: &AnyObject) {
            self.with_shelf(|shelf, state| {
                let Some(book) = shelf.selected() else { return Ok(()); };
                state.collect_flags(self);
                state.open_library_book(self, &book.id)?;
                shelf.window.orderOut(None);
                Ok(())
            });
        }

        #[unsafe(method(editShelfBook:))]
        fn edit_shelf_book(&self, _sender: &AnyObject) {
            let Some((Some(book), folders)) = self.shelf_value(|shelf| (shelf.selected(), shelf.folders())) else { return; };
            let Some((title, author, folder)) = bookshelf_view::edit_book(self.mtm(), &book, &folders) else { return; };
            self.with_shelf(|shelf, state| {
                state.store.edit_book(&book.id, &title, &author, folder)?;
                state.reload_books()?;
                shelf.reload(&state.books, state.store.book_folders()?);
                Ok(())
            });
        }

        #[unsafe(method(finishShelfBook:))]
        fn finish_shelf_book(&self, _sender: &AnyObject) {
            self.with_shelf(|shelf, state| {
                let Some(book) = shelf.selected() else { return Ok(()); };
                state.store.set_book_finished(&book.id, !book.finished)?;
                state.reload_books()?;
                shelf.filter(&state.books);
                Ok(())
            });
        }

        #[unsafe(method(newShelfFolder:))]
        fn new_shelf_folder(&self, _sender: &AnyObject) {
            self.change_shelf_folder(None);
        }

        #[unsafe(method(renameShelfFolder:))]
        fn rename_shelf_folder(&self, _sender: &AnyObject) {
            if let Some(folder) = self.shelf_value(Shelf::active_folder).flatten() {
                self.change_shelf_folder(Some(folder));
            }
        }

        #[unsafe(method(selectBook:))]
        fn select_book(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                let index = s.books_menu.indexOfSelectedItem();
                if index < 1 { return Ok(()); }
                let Some(id) = s.books.get(index as usize - 1).map(|book|book.id.clone()) else { return Ok(()) };
                s.open_library_book(self,&id)
            });
        }

        #[unsafe(method(toggleComparison:))]
        fn toggle_comparison(&self, _sender: &AnyObject) {
            self.with_state(State::toggle_comparison);
        }

        #[unsafe(method(chooseCompareBook:))]
        fn choose_cmp_book(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                let chosen = s.compare.chosen_book().map(str::to_owned);
                s.compare.select_displayed();
                if let Some(id) = chosen { s.open_comparison(&id)?; }
                Ok(())
            });
        }

        #[unsafe(method(swapCompareBooks:))]
        fn swap_cmp_books(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.collect_flags(self);
                s.swap_comparison(self.mtm())
            });
        }

        #[unsafe(method(previousCompare:))]
        fn prev_cmp_page(&self, _sender: &AnyObject) {
            self.with_state(|s| s.compare.turn_by_key(-1, &s.store));
        }

        #[unsafe(method(nextCompare:))]
        fn next_cmp_page(&self, _sender: &AnyObject) {
            self.with_state(|s| s.compare.turn_by_key(1, &s.store));
        }

        #[unsafe(method(chooseCompareChapter:))]
        fn choose_cmp_chapter(&self, _sender: &AnyObject) {
            self.with_state(|s| s.compare.choose_chapter(&s.store));
        }

        #[unsafe(method(jumpComparePage:))]
        fn jump_cmp_page(&self, _sender: &AnyObject) {
            self.with_state(|s| s.compare.jump(&s.store));
        }

        #[unsafe(method(recognizeComparePage:))]
        fn recognize_cmp_page(&self, _sender: &AnyObject) {
            self.with_state(|s| s.compare.request_recognition(&s.store, true, !s.scan.busy()));
        }

        #[unsafe(method(exportBackup:))]
        fn export_backup(&self, _sender: &AnyObject) {
            self.close_navigation();
            let panel = NSSavePanel::savePanel(self.mtm());
            panel.setNameFieldStringValue(&ns("问间本地备份"));
            panel.setMessage(Some(&ns("将笔记板、草稿、摘录和书籍写入一个新文件夹。")));
            if panel.runModal() != NSModalResponseOK { return; }
            let Some(path) = panel.URL().and_then(|url| url.path()) else { return };
            self.with_state(|s| {
                s.collect_flags(self);
                s.start_backup(self, PathBuf::from(path.to_string()))
            });
        }

        #[unsafe(method(restoreDatabase:))]
        fn restore_database(&self, _sender: &AnyObject) {
            self.close_navigation();
            let busy = self.ivars().state.get().is_some_and(|state| {
                state.try_borrow().ok().and_then(|state| {
                    let view = state.recovery.as_ref().filter(|view| view.busy())?;
                    view.show();
                    Some(())
                }).is_some()
            });
            if busy { return; }
            let Some(source) = choose_folder(self.mtm(), "选择问间备份文件夹。") else { return; };
            let panel = NSSavePanel::savePanel(self.mtm());
            panel.setCanCreateDirectories(true);
            panel.setNameFieldStringValue(&ns("问间恢复资料库"));
            panel.setMessage(Some(&ns("为恢复的资料库选择一个新的文件夹名称。")));
            if panel.runModal() != NSModalResponseOK { return; }
            if let Some(path) = panel.URL().and_then(|url| url.path()) {
                self.with_state(|state| {
                    let result = state.start_recovery(self, source, PathBuf::from(path.to_string()));
                    if let Err(error) = result {
                        let view = state.recovery.get_or_insert_with(|| Recovery::new(self));
                        view.error(&error.to_string());
                        view.show();
                    }
                    Ok(())
                });
            }
        }

        #[unsafe(method(importLegacyBackup:))]
        fn import_legacy_backup(&self, _sender: &AnyObject) {
            self.close_navigation();
            let picker = NSOpenPanel::openPanel(self.mtm());
            picker.setCanChooseDirectories(false);
            picker.setAllowsMultipleSelection(false);
            picker.setMessage(Some(&ns("选择旧版问间导出的完整备份。")));
            if picker.runModal() != NSModalResponseOK { return; }
            let Some(source) = picker.URL().and_then(|url| url.path()) else { return; };
            let target = NSSavePanel::savePanel(self.mtm());
            target.setCanCreateDirectories(true);
            target.setNameFieldStringValue(&ns("问间迁移资料库"));
            target.setMessage(Some(&ns("迁移会生成一份新的 Rust 资料库。")));
            if target.runModal() != NSModalResponseOK { return; }
            let Some(destination) = target.URL().and_then(|url| url.path()) else { return; };
            self.with_state(|state| {
                let destination = PathBuf::from(destination.to_string());
                let result = (|| {
                    state.check_recovery_target(&destination)?;
                    state.recovery.get_or_insert_with(|| Recovery::new(self))
                        .start_legacy(PathBuf::from(source.to_string()), destination)
                })();
                if let Err(error) = result {
                    let view = state.recovery.get_or_insert_with(|| Recovery::new(self));
                    view.error(&error.to_string());
                    view.show();
                }
                Ok(())
            });
        }

        #[unsafe(method(openRecoveredLibrary:))]
        fn open_recovered_library(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if let Some(path) = state.recovery.as_ref().and_then(Recovery::restored).map(Path::to_owned)
                    && let Err(error) = state.open_library(self, &path)
                    && let Some(view) = &state.recovery
                {
                    view.error(&error.to_string());
                }
                Ok(())
            });
        }

        #[unsafe(method(openLocalLibrary:))]
        fn open_local_library(&self, _sender: &AnyObject) {
            self.close_navigation();
            if let Some(path) = choose_folder(self.mtm(), "选择要打开的问间 Rust 资料库。") {
                self.with_state(|state| {
                    if let Err(error) = state.open_library(self, &path) {
                        let alert = NSAlert::new(self.mtm());
                        alert.setMessageText(&ns("无法打开资料库"));
                        alert.setInformativeText(&ns(&error.to_string()));
                        alert.runModal();
                    }
                    Ok(())
                });
            }
        }

        #[unsafe(method(correctScanText:))]
        fn correct_scan_text(&self, _sender: &NSButton) {
            self.close_navigation();
            self.with_state(|s| s.edit_scan(self,false));
        }

        #[unsafe(method(undoScanText:))]
        fn undo_scan_text(&self,_sender:&NSButton) {
            self.close_navigation();
            self.with_state(|s| s.edit_scan(self,true));
        }

        #[unsafe(method(recognizePage:))]
        fn recognize_page(&self, _sender: &AnyObject) {
            self.with_state(|s| s.update_scan(true));
        }

        #[unsafe(method(openBookSearch:))]
        fn open_book_search(&self, _sender: &AnyObject) {
            self.with_state(|s| s.open_search(self));
        }

        #[unsafe(method(submitBookSearch:))]
        fn submit_book_search(&self, _sender: &AnyObject) {
            self.with_state(State::submit_search);
        }

        #[unsafe(method(toggleBookScan:))]
        fn toggle_book_scan(&self, _sender: &AnyObject) {
            self.with_state(State::toggle_book_scan);
        }

        #[unsafe(method(openSearchResult:))]
        fn open_search_result(&self, sender: &NSButton) {
            self.with_state(|s| s.open_search_result(sender.tag()));
        }

        #[unsafe(method(copyReaderSelection:))]
        fn copy_reader_selection(&self, sender: &AnyObject) {
            let copied = self.ivars().state.get().and_then(|state| {
                let state = state.try_borrow().ok()?;
                if !state.reader_host().isKeyWindow() { return None; }
                let responder = state.reader_host().firstResponder()?.downcast::<NSView>().ok()?;
                let passage = if let Some((quote, _))=&state.selected_saved
                    && responder.isDescendantOf(state.source_view(state.compare_active)) {
                    quote.text()
                } else if state.compare.attached() && responder.isDescendantOf(&state.compare.view) {
                    // Native PDF copying can use its own responder; OCR and EPUB
                    // have a canonical text representation on this side too.
                    if !responder.isDescendantOf(&state.compare.pdf) && !state.compare.epub.owns_text(&responder) { return None; }
                    Quote::from_segments(String::new(),state.compare.selected_segments().ok()?)?.text()
                } else if responder.isDescendantOf(&state.reader) {
                    state.scan.visible_anchor(&state.reader)?.quote.clone()
                } else if state.epub_view.owns_text(&responder) {
                    state.epub_view.selected(state.epub.as_ref()?.chapter).ok()?.quote
                } else {
                    return None;
                };
                let pasteboard = NSPasteboard::generalPasteboard();
                pasteboard.clearContents();
                Some(unsafe { pasteboard.setString_forType(&ns(&passage), NSPasteboardTypeString) })
            }).unwrap_or(false);
            if !copied {
                unsafe { NSApplication::sharedApplication(self.mtm()).sendAction_to_from(sel!(copy:), None, Some(sender)) };
            }
        }

        #[unsafe(method(openMarkPalette:))]
        fn open_mark_palette(&self, sender: &NSButton) {
            if self.ivars().navigation.borrow().as_ref().is_some_and(|pane| pane.isShown()) {
                self.close_navigation();
                return;
            }
            self.with_state(|state| {
                let ordinary = crate::mark_colors::preference(&state.store.db, false)?;
                let process = crate::mark_colors::preference(&state.store.db, true)?;
                let view = crate::mark_colors::palette(self, ordinary, process);
                self.show_tool_popover(sender, &view);
                Ok(())
            });
        }

        #[unsafe(method(chooseMarkColor:))]
        fn choose_mark_color(&self, sender: &NSButton) {
            let index = sender.tag().max(0) as usize;
            self.with_state(|state| {
                crate::mark_colors::set_preference(&state.store.db, index >= 6, index % 6)?;
                if index < 6 {
                    let tint = crate::mark_colors::tint(index, 1.0);
                    state.palette_swatch.setFillColor(&tint);
                    state.palette_swatch.setBorderColor(&tint);
                }
                Ok(())
            });
            if let Some(parent) = (unsafe { sender.superview() }).and_then(|view| unsafe { view.superview() })
                .and_then(|view| unsafe { view.superview() })
            {
                for swatch in parent.subviews().iter().filter_map(|view| view.downcast::<NSBox>().ok()) {
                    for control in swatch.contentView().into_iter().flat_map(|view| view.subviews().to_vec())
                        .filter_map(|view| view.downcast::<NSButton>().ok())
                    {
                        if control.tag() / 6 == sender.tag() / 6 {
                            control.setTitle(&ns(if control.tag() == sender.tag() { "✓" } else { "" }));
                        }
                    }
                }
            }
        }

        #[unsafe(method(highlight:))]
        fn highlight(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|s| s.mark(MarkKind::Highlight));
        }

        #[unsafe(method(toggleBoardPanel:))]
        fn toggle_board_panel(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.collect_flags(self);
                let result = s.set_board_visible(s.board_panel.isHidden());
                if result.is_err() { s.sync_board_button(); }
                result
            });
        }

        #[unsafe(method(zoomPdf:))]
        fn zoom_pdf(&self, sender: &NSControl) {
            self.with_state(|state| {
                if let Some(menu) = sender.downcast_ref::<NSPopUpButton>() {
                    let mode = match menu.indexOfSelectedItem() {
                        0 => PdfZoomMode::Width,
                        1 => PdfZoomMode::Page,
                        _ => PdfZoomMode::Custom,
                    };
                    state.set_pdf_zoom_mode(mode)
                } else {
                    state.zoom_pdf(sender.tag())
                }
            });
        }

        #[unsafe(method(addExcerpt:))]
        fn add_excerpt(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|s| s.mark(MarkKind::Excerpt));
        }

        #[unsafe(method(showEpubStyle:))]
        fn show_epub_style(&self,sender:&NSButton){
            self.with_state(|s| {
                if s.epub.is_some() {
                    self.show_tool_popover(sender,&typesetting::panel(self,s.epub_view.style.get()));
                }
                Ok(())
            });
        }

        #[unsafe(method(setEpubStyle:))]
        fn set_epub_style(&self,sender:&NSPopUpButton) {
            self.with_state(|s|{
                let mut style=s.epub_view.style.get();
                if let Some(choice)=style.0.get_mut(sender.tag() as usize){
                    let Some(item) = sender.selectedItem() else { return Ok(()) };
                    *choice = item.tag() as usize;
                    s.apply_type(self,style)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(resetEpubStyle:))]
        fn reset_epub_style(&self,_sender:&AnyObject) {
            self.close_navigation();
            self.with_state(|s|s.apply_type(self,Default::default()));
        }

        #[unsafe(method(compactPdfMenu:))]
        fn compact_pdf_menu(&self,_sender:&AnyObject){
            self.close_navigation();
            let Some(cell)=self.ivars().state.get() else {return};
            let Ok(state)=cell.try_borrow() else {return};
            let control=state.pdf_chapters.button.clone();
            let header=state.reader_header.clone();
            drop(state);
            if let Some(menu)=control.menu(){
                menu.popUpMenuPositioningItem_atLocation_inView(None,NSPoint::new(148.0,12.0),Some(&header));
            }
        }

        #[unsafe(method(compactPdfFit:))]
        fn compact_pdf_fit(&self,_sender:&AnyObject){
            self.close_navigation();
            self.with_state(|s|s.set_pdf_zoom_mode(if s.pdf_zoom_mode==PdfZoomMode::Page {PdfZoomMode::Width} else {PdfZoomMode::Page}));
        }

        #[unsafe(method(readBack:))]
        fn read_back(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|s| s.navigate(self,false));
        }

        #[unsafe(method(readForward:))]
        fn read_forward(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|s| s.navigate(self,true));
        }

        #[unsafe(method(showDestinations:))]
        fn show_destinations(&self,sender:&NSButton){
            self.close_navigation();
            self.with_state(|s| {
                let id=if sender.tag()>0 {Some(sender.tag() as i64)} else {s.selected_saved.as_ref().map(|(_,id)|*id)};
                if let Some(id)=id {s.show_destinations(self,id)?;}
                Ok(())
            });
        }

        #[unsafe(method(toggleFocusMode:))]
        fn toggle_focus_mode(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|s| {
                if s.reader_visible() && s.current.is_some() {
                    s.set_focus(s.focus_shelf.is_none());
                }
                Ok(())
            });
        }

        #[unsafe(method(openReadingActions:))]
        fn open_reading_actions(&self, sender: &NSButton) {
            let mut items = vec![
                ("高亮选文", "highlighter", sel!(highlight:)),
                ("摘录到笔记板", "quote.opening", sel!(addExcerpt:)),
                ("过程笔记", "square.and.pencil", sel!(writeProcessSelection:)),
                ("继续过程笔记草稿", "clock.arrow.circlepath", sel!(resumeProcessDraft:)),
                ("阅读记录", "list.bullet", sel!(openReadingRecords:)),
                ("全书过程笔记", "text.bubble", sel!(openBookProcessNotes:)),
            ];
            if let Some(cell)=self.ivars().state.get() && let Ok(state)=cell.try_borrow() {
                if state.current.is_some() {
                    items.insert(0,(if state.focus_shelf.is_some() {"退出沉浸阅读"} else {"沉浸阅读"},"viewfinder",sel!(toggleFocusMode:)));
                }
                if state.selected_saved.is_some(){items.insert(0,("引用去向","arrow.triangle.branch",sel!(showDestinations:)));}
                if !state.trail.next.is_empty(){items.insert(0,("前进到下一处","arrow.right",sel!(readForward:)));}
                if !state.trail.back.is_empty(){items.insert(0,("回到上一处","arrow.left",sel!(readBack:)));}
                if state.compare.book.is_some() {
                    items.push(("加入共同选文", "plus.circle", sel!(collectCommonExcerpt:)));
                    items.push(("写共同过程笔记", "rectangle.split.2x1", sel!(writeCommonProcess:)));
                    if !state.paired_placements.is_empty() {
                        items.push(("清空共同选文", "xmark.circle", sel!(clearCommonExcerpts:)));
                    }
                }
                if state.current.as_ref().is_some_and(|book| book.format==BookFormat::Pdf) {
                    if state.pdf_chapters.button.frame().origin.x<0.0 {
                        items.insert(0,("章节","list.bullet",sel!(compactPdfMenu:)));
                    }
                    if state.reader_header.bounds().size.width<350.0 {
                        items.insert(0,(if state.pdf_zoom_mode==PdfZoomMode::Page {"适合宽度"}else{"适合页面"},"arrow.up.left.and.arrow.down.right",sel!(compactPdfFit:)));
                    }
                    items.push(("校正选中文字…","pencil.line",sel!(correctScanText:)));
                    if let Some(book)=&state.current
                        && let Some(page)=state.scan.visible_anchor(&state.reader).map(|a|a.page).or_else(||state.reader_page())
                        && state.store.has_corrections(&book.id,page).unwrap_or(false) {
                        items.push(("撤销本页上次校正","arrow.uturn.backward",sel!(undoScanText:)));
                    }
                    items.push(("导出批注版 PDF…", "square.and.arrow.up", sel!(exportAnnotatedPdf:)));
                }
            }
            self.show_navigation(sender, &items);
        }

        #[unsafe(method(exportAnnotatedPdf:))]
        fn export_annotated_pdf(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| {
                if state.pdf_export_job.is_some() {
                    return Err("已有一份批注版 PDF 正在导出。".into());
                }
                let book = state.current.as_ref().filter(|book| book.format == BookFormat::Pdf)
                    .ok_or("请先打开要导出的 PDF。")?;
                let panel = NSSavePanel::savePanel(self.mtm());
                panel.setNameFieldStringValue(&ns(&format!("{} · 批注版.pdf",book.title)));
                #[allow(deprecated)]
                panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&[ns("pdf")])));
                if panel.runModal()!=NSModalResponseOK { return Ok(()) }
                let output = panel.URL().and_then(|url|url.path()).map(|path|PathBuf::from(path.to_string())).ok_or("没有选定保存位置。")?;
                let book=book.id.clone();
                let root=state.root.clone();
                let (send,receive)=std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let result=objc2::rc::autoreleasepool(|_| pdf::export_annotated(&root,&book,&output));
                    let _=send.send(result);
                });
                state.pdf_export_job=Some(receive);
                state.message("正在导出批注版 PDF…");
                Ok(())
            });
        }

        #[unsafe(method(openMarginNotes:))]
        fn open_margin_notes(&self, sender: &NSButton) {
            self.close_navigation();
            self.with_state(|state| state.open_margin_notes(self, sender));
        }

        #[unsafe(method(togglePageProcessNotes:))]
        fn toggle_page_process_notes(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| {
                state.close_reading_folders();
                if state.follow_process_notes {
                    state.close_pinned_notes();
                } else {
                    state.set_follow_process_notes(true);
                    if let Err(error) = state.show_pinned_notes(self, state.compare_active, &[]) {
                        state.set_follow_process_notes(false);
                        return Err(error);
                    }
                }
                state.reader_host().makeFirstResponder(None);
                Ok(())
            });
        }

        #[unsafe(method(closePinnedProcessNotes:))]
        fn close_pinned_process_notes(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.close_pinned_notes();
                state.reader_host().makeFirstResponder(None);
                Ok(())
            });
        }

        #[unsafe(method(openBookProcessNotes:))]
        fn open_book_process_notes(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| {
                let active = if state.compare_active {
                    state.compare.book.as_ref().or(state.current.as_ref())
                } else {
                    state.current.as_ref()
                };
                let Some(book) = state.pinned_notes.as_ref().map(|notes| notes.book.clone())
                    .or_else(|| active.map(|book| book.id.clone())) else {
                    return Ok(());
                };
                let view = state.reading_records.get_or_insert_with(|| reading_records_view::View::new(self));
                view.activate_process_notes(&state.books, &book, &state.store, &state.root)?;
                view.show();
                Ok(())
            });
        }

        #[unsafe(method(toggleMarginLength:))]
        fn toggle_margin_length(&self, sender:&NSButton) {
            self.with_state(|state| {
                if let Some(column) = state.pinned_notes.as_ref().and_then(|n|n.column.as_ref()) {
                    column.toggle_length(sender.tag() as i64);
                    state.place_pinned_notes();
                    column.reveal(sender.tag() as i64);
                    state.place_pinned_notes();
                }
                Ok(())
            });
        }

        #[unsafe(method(openMarginNoteDetail:))]
        fn open_margin_note_detail(&self, sender: &NSButton) {
            self.close_navigation();
            self.with_state(|state| {
                let id = sender.tag() as i64;
                if let Some(notes) = &state.pinned_notes && let Some(column)=&notes.column {
                    column.emphasize(id, |anchor| state.pane_anchor_rects(notes.secondary,anchor));
                }
                state.show_reading_preview_at(self,id,None,Some(sender))
            });
        }

        #[unsafe(method(collectCommonExcerpt:))]
        fn collect_common_excerpt(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(State::collect_common_excerpt);
        }

        #[unsafe(method(writeCommonProcess:))]
        fn write_common_process(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| state.write_common_process(self));
        }

        #[unsafe(method(clearCommonExcerpts:))]
        fn clear_common_excerpts(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| {
                state.paired_placements.clear();
                state.message("已清空共同选文");
                Ok(())
            });
        }

        #[unsafe(method(writeProcessSelection:))]
        fn write_process_selection(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|s| s.write_process_note(self));
        }

        #[unsafe(method(resumeProcessDraft:))]
        fn resume_process_draft(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| state.resume_process_note(self));
        }

        #[unsafe(method(processDraftChanged:))]
        fn process_draft_changed(&self, _notification: &NSNotification) {
            self.ivars().process_changed.set(true);
        }

        #[unsafe(method(saveProcessDraft:))]
        fn save_process_draft(&self, _sender: &AnyObject) {
            self.commit_open_process_draft();
        }

        #[unsafe(method(discardProcessDraft:))]
        fn discard_process_draft(&self, _sender: &AnyObject) {
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(&ns("放弃这份过程笔记草稿？"));
            alert.setInformativeText(&ns("已保存的笔记和原文引用会保留。"));
            alert.addButtonWithTitle(&ns("继续编辑"));
            alert.addButtonWithTitle(&ns("放弃草稿"));
            if alert.runModal() != NSAlertSecondButtonReturn { return; }
            self.with_state(|state| {
                if let Some(editor) = &state.process_editor {
                    match state.store.discard_process_draft() {
                        Ok(()) => {
                            self.ivars().process_changed.set(false);
                            if let Some(editor) = state.process_editor.take() { editor.close(self); }
                        }
                        Err(error) => editor.message(&error.to_string()),
                    }
                }
                Ok(())
            });
        }

        #[unsafe(method(openReadingRecords:))]
        fn open_reading_records(&self, _sender: &AnyObject) {
            self.close_navigation();
            self.with_state(|state| state.show_reading_records(self));
        }

        #[unsafe(method(openBoardNotesLookup:))]
        fn open_board_notes_lookup(&self, sender: &NSButton) {
            self.with_state(|state| state.show_board_lookup(self, sender, crate::board_lookup::Mode::Notes));
        }

        #[unsafe(method(openBoardExcerpts:))]
        fn open_board_excerpts(&self, sender: &NSButton) {
            self.with_state(|state| state.show_board_lookup(self, sender, crate::board_lookup::Mode::Excerpts));
        }

        #[unsafe(method(filterBoardLookup:))]
        fn filter_board_lookup(&self, _sender: &AnyObject) {
            self.with_state(|state| state.reload_board_lookup(self, false));
        }

        #[unsafe(method(moreBoardLookup:))]
        fn more_board_lookup(&self, _sender: &AnyObject) {
            self.with_state(|state| state.reload_board_lookup(self, true));
        }

        #[unsafe(method(closeBoardLookup:))]
        fn close_board_lookup(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.close_board_lookup();
                Ok(())
            });
        }

        #[unsafe(method(chooseBoardLookup:))]
        fn choose_board_lookup(&self, sender: &NSButton) {
            self.with_state(|state| state.choose_board_lookup(self, sender.tag()));
        }

        #[unsafe(method(openBoardConnection:))]
        fn open_board_connection(&self, _sender: &AnyObject) {
            self.with_state(|state| state.choose_inline_connection(self));
        }

        #[unsafe(method(editInlineConnection:))]
        fn edit_inline_connection(&self, sender: &NSButton) {
            self.close_navigation();
            self.with_state(|state| state.show_connection(self,Some(sender.tag() as i64)));
        }

        #[unsafe(method(openInlineRelationSource:))]
        fn open_inline_relation_source(&self, sender: &NSButton) {
            self.close_navigation();
            self.with_state(|state|state.open_reading_record(self,sender.tag() as i64));
        }

        #[unsafe(method(connectionTextChanged:))]
        fn connection_text_changed(&self, _notification: &NSNotification) {
            self.ivars().connection_changed.set(true);
        }

        #[unsafe(method(connectionSourceChanged:))]
        fn connection_source_changed(&self, _sender: &AnyObject) {
            self.ivars().connection_changed.set(true);
        }

        #[unsafe(method(saveConnection:))]
        fn save_connection(&self, _sender: &AnyObject) {
            self.commit_open_connection();
        }

        #[unsafe(method(chooseConnectionVersion:))]
        fn choose_connection_version(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if let Some(editor) = &mut state.connection_editor
                    && let Err(error) = editor.choose_history(&state.store)
                {
                    editor.message(&error.to_string());
                }
                Ok(())
            });
        }

        #[unsafe(method(chooseConnectionQuestion:))]
        fn choose_connection_question(&self, _sender: &AnyObject) {
            self.with_state(|state| state.choose_connection_question(self));
        }

        #[unsafe(method(revealConnectionSource:))]
        fn reveal_connection_source(&self, sender: &NSButton) {
            self.with_state(|state| state.open_reading_record(self, sender.tag() as i64));
        }

        #[unsafe(method(discardConnectionDraft:))]
        fn discard_connection_draft(&self, _sender: &AnyObject) {
            let alert = NSAlert::new(self.mtm());
            alert.setMessageText(&ns("放弃这份联系草稿？"));
            alert.setInformativeText(&ns("已经保存的版本会保留。"));
            alert.addButtonWithTitle(&ns("继续编辑"));
            alert.addButtonWithTitle(&ns("放弃草稿"));
            if alert.runModal() == NSAlertSecondButtonReturn {
                self.with_state(|state| {
                    state.store.discard_connection_draft()?;
                    if let Some(editor) = state.connection_editor.take() { editor.close(self); }
                    Ok(())
                });
            }
        }

        #[unsafe(method(chooseRecordsBook:))]
        fn choose_records_book(&self, _sender: &AnyObject) {
            self.with_reading_records(|view, state| view.choose_book(&state.store, &state.root));
        }

        #[unsafe(method(filterReadingRecords:))]
        fn filter_reading_records(&self, _sender: &AnyObject) {
            self.with_reading_records(|view, state| view.filter(&state.root));
        }

        #[unsafe(method(previousReadingRecords:))]
        fn previous_reading_records(&self, _sender: &AnyObject) {
            self.with_reading_records(|view, state| view.turn(&state.root, false));
        }

        #[unsafe(method(nextReadingRecords:))]
        fn next_reading_records(&self, _sender: &AnyObject) {
            self.with_reading_records(|view, state| view.turn(&state.root, true));
        }

        #[unsafe(method(selectReadingRecord:))]
        fn select_reading_record(&self, sender: &NSButton) {
            if let Ok(index) = usize::try_from(sender.tag()) {
                self.with_reading_records(|view, state| view.select(&state.store, index));
            }
        }

        #[unsafe(method(openReadingRecordSource:))]
        fn open_reading_record_source(&self, _sender: &AnyObject) {
            self.with_reading_records(|view, state| {
                if let Some(id) = view.selected() {
                    state.open_reading_record(self, id)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(deleteReadingRecord:))]
        fn delete_reading_record(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if let Some(id) = state.reading_records.as_ref().and_then(reading_records_view::View::selected) {
                    state.delete_annotation(self, id)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(editBoardTopics:))]
        fn edit_board_topics(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.collect_flags(self);
                state.flush_draft()?;
                let Some(book) = state.current.as_ref().map(|b| b.id.clone()) else { return Ok(()); };
                let note = crate::reading_boards::active(&state.store.db, &book)?;
                let topics = state.store.reading_note_topics(&book, note)?;
                let m = self.mtm();
                let panel = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 385.0, 85.0));
                let entry = NSTextField::initWithFrame(m.alloc(), rect(0.0, 49.0, 385.0, 28.0));
                entry.setPlaceholderString(Some(&ns("添加主题")));
                panel.addSubview(&entry);
                let existing = NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 9.0, 385.0, 27.0), false);
                existing.addItemWithTitle(&ns("选择现有主题"));
                for topic in &topics { existing.addItemWithTitle(&ns(topic)); }
                panel.addSubview(&existing);
                let alert = NSAlert::new(m);
                alert.setMessageText(&ns("笔记主题"));
                alert.setAccessoryView(Some(&panel));
                alert.addButtonWithTitle(&ns("添加"));
                alert.addButtonWithTitle(&ns("关闭"));
                if !topics.is_empty() { alert.addButtonWithTitle(&ns("移除所选主题")); }
                match alert.runModal() {
                    action if action == NSAlertFirstButtonReturn => state.store.add_reading_note_topic(&book, note, &entry.stringValue().to_string())?,
                    action if action == NSAlertThirdButtonReturn => {
                        if let Some(topic) = topics.get(existing.indexOfSelectedItem().saturating_sub(1) as usize)
                            && existing.indexOfSelectedItem() > 0 { state.store.remove_reading_note_topic(&book, note, topic)?; }
                    }
                    _ => {}
                }
                state.update_board_footer()
            });
        }

        #[unsafe(method(linkBoardQuestion:))]
        fn link_board_question(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                state.collect_flags(self);
                state.flush_draft()?;
                let Some(book) = state.current.as_ref().map(|b| b.id.clone()) else { return Ok(()); };
                let note = crate::reading_boards::active(&state.store.db, &book)?;
                let linked = state.store.reading_note_questions(&book, note)?;
                let questions = state.store.questions()?;
                let all = crate::questions::tree(&questions);
                if all.is_empty() { return Err("请先在问题图写下一个问题。".into()); }
                if let Some(selected) = crate::cross_picker::choose_links(self.mtm(), &all, &linked) {
                    let transaction = state.store.db.unchecked_transaction()?;
                    // Preserve links whose archived target is outside the current picker.
                    for id in linked.iter().filter(|id| {
                        !selected.contains(id) && all.iter().any(|node| node.question.id == **id)
                    }) {
                        state.store.unlink_reading_note(&book, note, *id)?;
                    }
                    for id in selected.into_iter().filter(|id| !linked.contains(id)) {
                        state.store.link_reading_note(&book, note, id)?;
                    }
                    transaction.commit()?;
                }
                state.update_board_footer()?;
                if let Some(view) = &mut state.questions { view.update_links(&state.store)?; }
                Ok(())
            });
        }

        #[unsafe(method(saveBoard:))]
        fn save_board(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.collect_flags(self);
                s.save_board()
            });
        }

        #[unsafe(method(chooseReadingBoard:))]
        fn choose_reading_board(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.collect_flags(self);
                if s.board_menu.indexOfSelectedItem() <= 0 { return Ok(()); }
                let selection = s.board_menu.selectedItem().map(|item| item.tag() as i64).unwrap_or(0);
                let result = s.switch_reading_board(self.mtm(), (selection > 0).then_some(selection));
                s.reload_board_menu()?;
                result
            });
        }

        #[unsafe(method(createReadingBoard:))]
        fn create_reading_board(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.collect_flags(self);
                s.flush_draft()?;
                let book = s.current.as_ref().ok_or("请先打开一本书。")?;
                let id = s.store.blank_reading_board(&book.id)?;
                s.switch_reading_board(self.mtm(), Some(id))?;
                s.window.makeFirstResponder(Some(&s.board_title));
                Ok(())
            });
        }

        #[unsafe(method(previousPage:))]
        fn previous_page(&self, _sender: &AnyObject) {
            self.with_state(|s| { s.turn_by_key(-1)?; s.refresh_following_process_notes(self) });
        }

        #[unsafe(method(nextPage:))]
        fn next_page(&self, _sender: &AnyObject) {
            self.with_state(|s| { s.turn_by_key(1)?; s.refresh_following_process_notes(self) });
        }

        #[unsafe(method(turnEpubLeaf:))]
        fn turn_epub_leaf(&self, sender: &NSButton) {
            let tag = sender.tag();
            self.with_state(|state| state.turn_visible_epub(self, tag.abs() == 2, tag.signum()));
        }

        #[unsafe(method(toggleEpubToc:))]
        fn toggle_epub_toc(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                s.toggle_epub_toc(self);
                Ok(())
            });
        }

        #[unsafe(method(filterEpubToc:))]
        fn filter_epub_toc(&self, _sender: &NSSearchField) {
            self.with_state(|s| {
                s.refresh_epub_toc(self, false);
                Ok(())
            });
        }

        #[unsafe(method(scrollEpubToc:))]
        fn scroll_epub_toc(&self, _sender: &NSNotification) {
            if let Some(s) = self.ivars().state.get().and_then(|cell| cell.try_borrow_mut().ok())
                && let (Some(drawer), Some(session)) = (&s.epub_toc, &s.epub)
            {
                drawer.render_visible(self, &session.book.toc, &s.epub_toc_folded);
            }
        }

        #[unsafe(method(foldEpubToc:))]
        fn fold_epub_toc(&self, sender: &NSButton) {
            self.with_state(|s| {
                let i = sender.tag() as usize;
                if !s.epub_toc_folded.remove(&i) {
                    s.epub_toc_folded.insert(i);
                }
                s.refresh_epub_toc(self, false);
                Ok(())
            });
        }

        #[unsafe(method(jumpEpubToc:))]
        fn jump_epub_toc(&self, sender: &NSButton) {
            self.with_state(|s| {
                if let Err(error) = s.jump_epub_toc(sender.tag() as usize) {
                    s.update_alert(self, "无法跳转到这一节", &error.to_string());
                }
                Ok(())
            });
        }

        #[unsafe(method(choosePdfChapter:))]
        fn choose_pdf_chapter(&self, _sender: &AnyObject) {
            self.apply_pdf_chapter_choice(false);
        }

        #[unsafe(method(chooseComparePdfChapter:))]
        fn choose_compare_pdf_chapter(&self, _sender: &AnyObject) {
            self.apply_pdf_chapter_choice(true);
        }

        // The viewport can shrink before the next run-loop tick. Reflow here
        // rather than waiting for mouse-up and the debounced position save.
        #[unsafe(method(epubViewportResized:))]
        fn epub_viewport_resized(&self, sender: &NSNotification) {
            let Some(view) = sender.object().and_then(|o| o.downcast::<NSBox>().ok()) else {
                return;
            };
            if view.isHidden() {
                return;
            }
            let Some(s) = self.ivars().state.get().and_then(|cell| cell.try_borrow_mut().ok()) else {
                // An app-driven split change can send a nested notification.
                self.ivars().epub_resize_pending.set(true);
                return;
            };
            if std::ptr::eq(&*view, &*s.epub_view.view) && s.epub.is_some() {
                if view.inLiveResize() {
                    s.epub_view.fit_live_spread();
                } else {
                    s.update_epub_page_field();
                }
            } else if std::ptr::eq(&*view, &*s.compare.epub.view) && s.compare.epub_chapter().is_some() {
                if view.inLiveResize() {
                    s.compare.epub.fit_live_spread();
                } else {
                    s.compare.update_controls();
                }
            }
        }

        #[unsafe(method(epubResizeEnded:))]
        fn epub_resize_ended(&self, sender: &NSNotification) {
            let Some(s) = self.ivars().state.get().and_then(|cell| cell.try_borrow_mut().ok()) else {
                self.ivars().epub_resize_pending.set(true);
                return;
            };
            if let Some(window) = sender.object().and_then(|o| o.downcast::<NSWindow>().ok())
                && s.reader_workspace.window().as_deref() == Some(&*window)
            {
                s.finish_epub_resize();
            }
        }

        #[unsafe(method(jumpPage:))]
        fn jump_page(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                let number = s.page_field.stringValue().to_string().trim().parse::<usize>()
                    .ok().and_then(|p| p.checked_sub(1)).ok_or("请输入有效页码。")?;
                s.track_jump(|s|s.go_to_page(number))
            });
        }

        #[unsafe(method(jumpEpubPage:))]
        fn jump_epub_page(&self, _sender: &AnyObject) {
            self.with_state(State::jump_epub_page);
        }

        #[unsafe(method(selectPdfLayout:))]
        fn select_pdf_layout(&self, sender: &NSButton) {
            self.with_state(|s| {
                s.pdf_layout_choice = Some(crate::reader_header::PdfLayout::from_tag(sender.tag()));
                if let Some(page) = s.reader_page() {
                    s.layout_pdf_view(page);
                }
                s.refresh_following_process_notes(self)
            });
        }

        #[unsafe(method(returnToExcerpt:))]
        fn return_to_excerpt(&self, _sender: &AnyObject) {
            self.with_state(|s| s.reveal_at_insertion_point(self));
        }

        #[unsafe(method(openCitationSource:))]
        fn open_citation_source(&self, _sender: &AnyObject) {
            self.with_state(|s| {
                let id = s.preview.as_ref().ok_or("请先打开一条引用。")?.id;
                s.close_preview();
                let mark = s.store.reading_mark(id)?.ok_or("找不到这条阅读记录。")?;
                s.reveal(&mark)
            });
        }

        #[unsafe(method(archiveReadingAnnotation:))]
        fn archive_reading_annotation(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                let Some(id) = state.preview.as_ref().map(|preview| preview.id) else {return Ok(());};
                state.delete_annotation(self, id)
            });
        }

        #[unsafe(method(deleteSelectedAnnotation:))]
        fn delete_selected_annotation(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                let Some((_, id)) = state.selected_saved.as_ref() else { return Ok(()); };
                state.delete_annotation(self, *id)
            });
        }

        #[unsafe(method(deleteMarginAnnotation:))]
        fn delete_margin_annotation(&self, sender: &NSButton) {
            self.with_state(|state| state.delete_annotation(self, sender.tag() as i64));
        }

        #[unsafe(method(deleteBoardNote:))]
        fn delete_board_note(&self, _sender: &AnyObject) {
            self.with_state(|state| {
                if !crate::plugins::enabled(&state.root) { return Ok(()); }
                state.collect_flags(self);
                state.flush_draft()?;
                let book = state.current.as_ref().ok_or("请先打开一本书。")?.id.clone();
                let id = crate::reading_boards::active(&state.store.db, &book)?;
                if crate::plugins::confirm_delete(self.mtm(), &state.board_title.stringValue().to_string(), "这篇笔记的内容、修改记录和关联均可恢复。") {
                    state.archive_board_note(self, &book, id)?;
                }
                Ok(())
            });
        }

        #[unsafe(method(useCitationKeyword:))]
        fn use_citation_keyword(&self, menu: &NSPopUpButton) {
            let selected=menu.titleOfSelectedItem().map(|item|item.to_string());
            let index=menu.indexOfSelectedItem();
            menu.selectItemAtIndex(0);
            if index<=0 {return;}
            if let Some(word)=selected {
                self.with_state(|state| {
                    let Some((field,_))=state.preview.as_ref().and_then(|preview|preview.edit.as_ref()) else {return Ok(());};
                    let old=field.stringValue().to_string();
                    let mut parts=old.split('·').map(str::trim).filter(|part| !part.is_empty()).collect::<Vec<_>>();
                    if let Some(index)=parts.iter().position(|part| *part==word) {parts.remove(index);} else {parts.push(&word);}
                    let display=parts.join("·");
                    if display.chars().count()<=30 {
                        field.setStringValue(&ns(&display));
                    }
                    Ok(())
                });
            }
        }

        #[unsafe(method(renameCitation:))]
        fn rename_citation(&self, sender: &AnyObject) {
            let from_passage = sender.downcast_ref::<NSButton>().is_some_and(|button| button.tag() == 1);
            self.with_state(|s| s.rename_preview(from_passage));
        }

        #[unsafe(method(linkReadingRecord:))]
        fn link_reading_record(&self, _sender: &AnyObject) {
            self.with_state(|s| s.choose_reading_question(self));
        }

        #[unsafe(method(openOtherProcessPlace:))]
        fn open_other_process_place(&self, sender: &NSPopUpButton) {
            let index = sender.indexOfSelectedItem() - 1;
            if index < 0 { return; }
            self.with_state(|state| {
                let Some(id)=state.preview.as_ref().and_then(|preview|preview.other_places.get(index as usize)).copied() else {return Ok(())};
                state.open_reading_record(self,id)
            });
        }

        #[unsafe(method(editProcessNote:))]
        fn edit_process_note(&self, _sender: &AnyObject) {
            self.with_state(|s| s.revise_process_note(self));
        }
    }
);

impl Controller {
    fn commit_open_connection(&self) {
        self.with_state(|state| {
            if let Err(error) = state.save_open_connection(self) {
                if let Some(editor) = &state.connection_editor {
                    editor.message(&error.to_string());
                } else {
                    state.message(&error.to_string());
                }
            }
            Ok(())
        });
    }

    fn apply_pdf_chapter_choice(&self, comparison: bool) {
        let Some(cell) = self.ivars().state.get() else {
            return;
        };
        let request = {
            let Ok(mut state) = cell.try_borrow_mut() else {
                return;
            };
            let action = if comparison {
                state.compare.pdf_chapters.action()
            } else {
                state.pdf_chapters.action()
            };
            match action {
                PdfChapterAction::Add | PdfChapterAction::Edit => {
                    state.pdf_chapter_edit(comparison, matches!(action, PdfChapterAction::Edit))
                }
                PdfChapterAction::Go(page) => {
                    match if comparison {
                        state.compare.go_to_pdf_page(page)
                    } else {
                        state.track_jump(|s|s.go_to_page(page))
                    } {
                        Ok(()) => Ok(None),
                        Err(error) => Err(error),
                    }
                }
                PdfChapterAction::None => Ok(None),
            }
        };
        match request {
            Ok(Some(info)) => {
                let Some((title, input)) = pdf_chapters_view::edit(self.mtm(), &info) else {
                    return;
                };
                self.with_state(|state| state.save_pdf_chapter(&info, &title, &input));
            }
            Ok(None) => {}
            Err(error) => self.with_state(|state| {
                state.message(&error.to_string());
                Ok(())
            }),
        }
    }

    fn with_reading_records(
        &self,
        run: impl FnOnce(&mut reading_records_view::View, &mut State) -> Result<()>,
    ) {
        self.with_state(|state| {
            if let Some(mut view) = state.reading_records.take() {
                if let Err(error) = run(&mut view, state) {
                    view.message(&error.to_string());
                }
                state.reading_records = Some(view);
            }
            Ok(())
        });
    }

    fn with_zotero(&self, use_view: impl FnOnce(&mut zotero_view::View, &Path) -> Result<()>) {
        self.with_state(|state| {
            if let Some(view) = &mut state.zotero
                && let Err(error) = use_view(view, &state.root)
            {
                view.message(&error.to_string());
            }
            Ok(())
        });
    }

    fn commit_open_process_draft(&self) {
        self.with_state(|state| {
            let Some(editor) = &state.process_editor else {
                return Ok(());
            };
            match editor.commit(&mut state.store) {
                Ok(id) => {
                    self.ivars().process_changed.set(false);
                    if let Some(editor) = state.process_editor.take() {
                        editor.close(self);
                    }
                    state.reading_records_changed();
                    for mark in state.store.process_note_places(id)? {
                        state.refresh_saved_mark(&mark)?;
                    }
                    state.open_reading_record(self, id)?;
                    state.message("过程笔记已保存");
                }
                Err(error) => editor.message(&error.to_string()),
            }
            Ok(())
        });
    }

    fn shelf_value<T>(&self, read: impl FnOnce(&Shelf) -> T) -> Option<T> {
        let state = self.ivars().state.get()?.try_borrow().ok()?;
        state.shelf.as_ref().map(read)
    }

    fn with_shelf(&self, operation: impl FnOnce(&mut Shelf, &mut State) -> Result<()>) {
        self.with_state(|state| {
            if let Some(mut shelf) = state.shelf.take() {
                if let Err(error) = operation(&mut shelf, state) {
                    shelf.message(&error.to_string());
                }
                state.shelf = Some(shelf);
            }
            Ok(())
        });
    }

    fn change_shelf_folder(&self, folder: Option<crate::bookshelf::Folder>) {
        let Some(name) = bookshelf_view::folder_name(self.mtm(), folder.as_ref()) else {
            return;
        };
        self.with_shelf(|shelf, state| {
            let id = match folder {
                Some(folder) => {
                    state.store.rename_book_folder(folder.id, &name)?;
                    folder.id
                }
                None => state.store.create_book_folder(&name)?,
            };
            shelf.reload(&state.books, state.store.book_folders()?);
            shelf.choose_folder(id, &state.books);
            Ok(())
        });
    }

    fn reading_folder(&self, id: i64) -> Option<crate::bookshelf::Folder> {
        self.ivars()
            .state
            .get()?
            .try_borrow()
            .ok()?
            .store
            .book_folders()
            .ok()?
            .into_iter()
            .find(|folder| folder.id == id)
    }

    fn edit_reading_folder(&self, id: Option<i64>) {
        self.close_navigation();
        let folder = id.and_then(|id| self.reading_folder(id));
        if id.is_some() && folder.is_none() {
            return;
        }
        let Some(name) = bookshelf_view::folder_name(self.mtm(), folder.as_ref()) else {
            return;
        };
        self.with_state(|state| {
            let collection = if let Some(folder) = folder {
                state.store.rename_book_folder(folder.id, &name)?;
                folder.id
            } else {
                state.store.create_book_folder(&name)?
            };
            state.reading_shelf.select_collection(collection);
            state.reload_books()?;
            state.refresh_shelf_rail(self)
        });
    }

    fn choose_book_to_import(&self, folder: Option<i64>, from_shelf: bool) {
        let panel = NSOpenPanel::openPanel(self.mtm());
        panel.setMessage(Some(&ns("选择一本 PDF 或 EPUB 复制到问间书库。")));
        panel.setCanChooseDirectories(false);
        panel.setAllowsMultipleSelection(false);
        #[allow(deprecated)]
        panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&[
            ns("pdf"),
            ns("epub"),
        ])));
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let Some(path) = panel
            .URL()
            .and_then(|url| url.path())
            .map(|path| PathBuf::from(path.to_string()))
        else {
            return;
        };
        self.with_state(|state| {
            let result = state.start_import(path, folder, self.mtm());
            if from_shelf
                && let Some(shelf) = &state.shelf
                && let Err(error) = &result
            {
                shelf.message(&error.to_string());
            }
            result
        });
    }

    fn prepare_window_close(&self, window: &NSWindow) -> bool {
        if let Some(cell) = self.ivars().state.get() {
            let Ok(mut state) = cell.try_borrow_mut() else {
                return false;
            };
            let main_window = state
                .questions
                .as_ref()
                .is_some_and(|questions| questions.owns_window(window));
            if main_window && state.reader_visible() {
                if let Err(error) = state.finish_reading(self) {
                    state.message(&error.to_string());
                }
                return false;
            }
            if state.articles.as_ref().is_some_and(|view| {
                std::ptr::eq(&*view.window, window) && view.window.parentWindow().is_some()
            }) {
                if let Err(error) = state.close_articles(self) {
                    state.message(&error.to_string());
                }
                return false;
            }
            if main_window && state.zotero_visible() {
                state.close_zotero();
                return false;
            }
            let State {
                questions,
                cards,
                finder,
                articles,
                article_insertion,
                shelf,
                reading_records,
                process_editor,
                connection_editor,
                store,
                ..
            } = &mut *state;
            if shelf
                .as_ref()
                .is_some_and(|shelf| std::ptr::eq(&*shelf.window, window))
            {
                return true;
            }
            if reading_records
                .as_ref()
                .is_some_and(|view| std::ptr::eq(&*view.window, window))
            {
                return true;
            }
            if let Some(editor) = process_editor
                && std::ptr::eq(&*editor.window, window)
            {
                if let Err(error) = editor.flush(store) {
                    editor.message(&error.to_string());
                    return false;
                }
                if store.process_draft().is_ok_and(|draft| draft.is_none())
                    && let Some(editor) = process_editor.take()
                {
                    editor.close(self);
                }
                return true;
            }
            if let Some(editor) = connection_editor
                && std::ptr::eq(&*editor.window, window)
            {
                if let Err(error) = editor.flush(store) {
                    editor.message(&error.to_string());
                    return false;
                }
                if let Some(editor) = connection_editor.take() {
                    editor.close(self);
                }
                return true;
            }
            if let Some(questions) = questions
                && questions.owns_window(window)
            {
                if let Err(error) = questions.flush(store) {
                    questions.message(&error.to_string());
                    return false;
                }
                questions.window_closing();
                return true;
            }
            if let Some(cards) = cards
                && std::ptr::eq(&*cards.window, window)
            {
                if let Err(error) = cards.flush(self, store) {
                    cards.message(&error.to_string());
                    return false;
                }
                return true;
            }
            if let Some(finder) = finder
                && std::ptr::eq(&*finder.window, window)
            {
                finder.cancel();
                *article_insertion = None;
                return true;
            }
            if let Some(articles) = articles
                && std::ptr::eq(&*articles.window, window)
            {
                if let Err(error) = articles.flush(store) {
                    articles.message(&error.to_string());
                    return false;
                }
                if article_insertion.take().is_some()
                    && let Some(finder) = finder
                {
                    finder.set_picking(false);
                    finder.window.orderOut(None);
                }
                return true;
            }
        }
        self.finish()
    }

    fn with_writing_notes(&self, operation: impl FnOnce(&mut Articles, &mut Store) -> Result<()>) {
        self.with_state(|state| {
            state.collect_flags(self);
            if let Some(view) = &mut state.articles {
                operation(view, &mut state.store)?;
            }
            Ok(())
        });
    }

    fn with_questions(&self, operation: impl FnOnce(&mut Questions, &mut Store) -> Result<()>) {
        let Some(cell) = self.ivars().state.get() else {
            return;
        };
        let Ok(mut state) = cell.try_borrow_mut() else {
            return;
        };
        let State {
            questions, store, ..
        } = &mut *state;
        if let Some(view) = questions
            && let Err(error) = operation(view, store)
        {
            view.message(&error.to_string());
        }
    }

    fn with_cards<T>(
        &self,
        operation: impl FnOnce(&mut Cards, &mut Store) -> Result<T>,
    ) -> Option<T> {
        let mut state = self.ivars().state.get()?.try_borrow_mut().ok()?;
        let State { cards, store, .. } = &mut *state;
        let cards = cards.as_mut()?;
        match operation(cards, store) {
            Ok(result) => Some(result),
            Err(error) => {
                cards.message(&error.to_string());
                None
            }
        }
    }

    fn with_articles<T>(
        &self,
        operation: impl FnOnce(&mut Articles, &Store) -> Result<T>,
    ) -> Option<T> {
        let mut state = self.ivars().state.get()?.try_borrow_mut().ok()?;
        let State {
            articles, store, ..
        } = &mut *state;
        let articles = articles.as_mut()?;
        match operation(articles, store) {
            Ok(value) => Some(value),
            Err(error) => {
                articles.message(&error.to_string());
                None
            }
        }
    }

    fn pick_article_source(&self, with_body: bool) {
        if let Some(request) =
            self.with_articles(|view, store| view.prepare_insert(store, with_body))
        {
            self.with_state(|s| s.prepare_article_finder(self, request));
        }
    }

    pub(crate) fn drag_source_at(
        &self,
        window_point: NSPoint,
    ) -> Option<(Retained<NSView>, Quote)> {
        let state = self.ivars().state.get()?.try_borrow().ok()?;
        if state.compare.body_contains(window_point) {
            let (view, parts) = state.compare.drag_at(window_point)?;
            let book = state.compare.book.as_ref()?.id.clone();
            return Some((view, Quote::from_segments(book, parts)?));
        }
        let book_id = state.current.as_ref()?.id.clone();
        if let Some(epub) = &state.epub {
            let (view, anchor) = state.epub_view.drag_at(window_point, epub.chapter)?;
            return Some((
                view,
                Quote {
                    book_id,
                    anchor,
                    extra: Vec::new(),
                },
            ));
        }
        let parts = state
            .document
            .as_ref()
            .and_then(|doc| state.scan.source_at(doc, &state.reader, window_point))
            .map(|anchor| vec![anchor])
            .or_else(|| drag::selection_at(&state.reader, window_point))?;
        Some((
            state.reader.clone().into_super(),
            Quote::from_segments(book_id, parts)?,
        ))
    }

    pub(crate) fn reader_quote_has_drop_target(&self) -> bool {
        self.ivars()
            .state
            .get()
            .and_then(|state| state.try_borrow().ok())
            .is_some_and(|state| !state.board_panel.isHidden())
    }

    pub(crate) fn click_saved_highlight(&self, at: NSPoint) -> bool {
        let Some(state) = self.ivars().state.get() else {
            return false;
        };
        let Ok(mut state) = state.try_borrow_mut() else {
            return false;
        };
        if state.epub.is_some() && let Some((rect,body))=state.epub_view.footnote_at(at) {
            self.present_footnote(&state.epub_view.view,rect,&body);
            return true;
        }
        if state.compare.attached() && let Some((rect,body))=state.compare.epub.footnote_at(at) {
            self.present_footnote(&state.compare.epub.view,rect,&body);
            return true;
        }
        state.select_saved_mark_at(at).unwrap_or(false)
    }

    pub(crate) fn begin_scan_selection(&self, point: NSPoint) -> bool {
        let Some(state) = self.ivars().state.get() else {
            return false;
        };
        let Ok(mut s) = state.try_borrow_mut() else {
            return false;
        };
        if s.compare.body_contains(point) {
            let State { compare, store, .. } = &mut *s;
            let (Some(document), Some(book)) = (&compare.document, &compare.book) else {
                return false;
            };
            let reader = compare.pdf.clone();
            let selected = compare.scan.begin(document, &reader, point, |page| {
                store.cached_ocr(&book.id, page).ok().flatten()
            });
            if selected {
                s.reader_host().makeFirstResponder(Some(&reader));
            }
            return selected;
        }
        let State {
            document,
            reader,
            current,
            scan,
            store,
            ..
        } = &mut *s;
        let (Some(document), Some(book)) = (document.as_ref(), current.as_ref()) else {
            return false;
        };
        let reader = reader.clone();
        let selected = scan.begin(document, &reader, point, |page| {
            store.cached_ocr(&book.id, page).ok().flatten()
        });
        if selected {
            s.reader_host().makeFirstResponder(Some(&reader));
        }
        selected
    }

    pub(crate) fn extend_scan_selection(&self, point: NSPoint) {
        self.ivars().reader_selection_changed.set(true);
        self.with_state(|s| {
            if s.compare_active {
                if let Some(document) = &s.compare.document {
                    s.compare.scan.extend(document, &s.compare.pdf, point);
                }
            } else if let Some(document) = &s.document {
                s.scan.extend(document, &s.reader, point);
            }
            Ok(())
        });
    }

    pub(crate) fn clear_pdf_selection(&self) {
        self.with_state(|s| {
            if s.compare_active {
                s.compare.clear_selection();
            } else {
                s.clear_source_selection();
            }
            Ok(())
        });
    }

    pub(crate) fn handle_reading_key(&self, window: &NSWindow, event: &NSEvent) -> bool {
        let modifiers = NSEventModifierFlags::Shift
            | NSEventModifierFlags::Command
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Control;
        if event.modifierFlags().intersects(modifiers) {
            return false;
        }
        let step = match event.keyCode() {
            116 | 123 | 126 => -1, // Page Up, left and up
            121 | 124 | 125 => 1,  // Page Down, right and down
            53 => 0,               // Escape
            _ => return false,
        };
        let Some(cell) = self.ivars().state.get() else {
            return false;
        };
        let Ok(mut state) = cell.try_borrow_mut() else {
            return false;
        };
        if !state.reader_visible() || !std::ptr::eq(state.reader_host(), window) {
            return false;
        }
        if state.reading_folders.is_some() {
            if step == 0 {
                state.close_reading_folders();
                return true;
            }
            return false;
        }
        if state.current.is_none() {
            return false;
        }
        if self
            .ivars()
            .navigation
            .borrow()
            .as_ref()
            .is_some_and(|menu| menu.isShown())
            || state
                .preview
                .as_ref()
                .is_some_and(|preview| preview.popover.isShown())
            || state
                .board_lookup
                .as_ref()
                .is_some_and(|lookup| lookup.popover.isShown())
        {
            return false;
        }
        let responder = window
            .firstResponder()
            .and_then(|responder| responder.downcast::<NSView>().ok());
        if responder.as_ref().is_some_and(|view| {
            view.downcast_ref::<NSTextView>()
                .is_some_and(|text| text.isEditable())
                || view
                    .downcast_ref::<NSTextField>()
                    .is_some_and(|field| field.isEditable())
                || view.downcast_ref::<NSPopUpButton>().is_some()
                || view.downcast_ref::<NSSegmentedControl>().is_some()
        }) {
            return false;
        }
        if step == 0 {
            if state.epub_toc.is_some() {
                state.close_epub_toc();
                return true;
            }
            if state.focus_shelf.is_some() {
                state.set_focus(false);
                return true;
            }
            if state.pinned_notes.is_none() {
                return false;
            }
            state.close_pinned_notes();
            return true;
        }
        let secondary = state.compare.attached()
            && state.compare.book.is_some()
            && responder.as_ref().map_or(state.compare_active, |view| {
                if view.isDescendantOf(&state.compare.view) {
                    true
                } else if view.isDescendantOf(&state.primary_pane) {
                    false
                } else {
                    state.compare_active
                }
            });
        let result = if secondary {
            let State { compare, store, .. } = &mut *state;
            compare.turn_by_key(step, store)
        } else {
            state.turn_by_key(step)
        };
        if let Err(error) = result.and_then(|()| state.refresh_following_process_notes(self)) {
            state.message(&error.to_string());
        }
        true
    }

    pub(crate) fn handle_epub_wheel(&self, window: &NSWindow, event: &NSEvent) -> bool {
        self.handle_epub_wheel_at(window, event, event.locationInWindow())
    }

    fn handle_epub_wheel_at(&self, window: &NSWindow, event: &NSEvent, point: NSPoint) -> bool {
        let Some(cell) = self.ivars().state.get() else {
            return false;
        };
        let Ok(mut state) = cell.try_borrow_mut() else {
            return false;
        };
        if !state.reader_visible()
            || !std::ptr::eq(state.reader_host(), window)
            || state.reading_folders.is_some()
            || self
                .ivars()
                .navigation
                .borrow()
                .as_ref()
                .is_some_and(|menu| menu.isShown())
        {
            return false;
        }
        let Some(content) = window.contentView() else {
            return false;
        };
        // The window retains its view hierarchy throughout this event.
        let content_point = unsafe { content.superview() }
            .map_or(point, |parent| parent.convertPoint_fromView(point, None));
        let Some(under_pointer) = content.hitTest(content_point) else {
            return false;
        };
        let (secondary, step) = if state.compare.attached()
            && state.compare.epub_chapter().is_some()
            && (std::ptr::eq(&*under_pointer, state.compare.epub.view.as_super())
                || under_pointer.isDescendantOf(&state.compare.epub.view))
        {
            (true, state.compare.epub.wheel_step(event))
        } else if state.epub.is_some()
            && (std::ptr::eq(&*under_pointer, state.epub_view.view.as_super())
                || under_pointer.isDescendantOf(&state.epub_view.view))
        {
            (false, state.epub_view.wheel_step(event))
        } else {
            return false;
        };
        if let Some(step) = step
            && let Err(error) = state.turn_visible_epub(self, secondary, step)
        {
            state.message(&error.to_string());
        }
        true
    }

    pub(crate) fn accepts_reader_event(&self, window: &NSWindow, point: NSPoint) -> bool {
        let Some(state) = self
            .ivars()
            .state
            .get()
            .and_then(|state| state.try_borrow().ok())
        else {
            return false;
        };
        if !std::ptr::eq(state.reader_host(), window) {
            return false;
        }
        if state.margin_hover.contains(point)
            || state.reading_folders.as_ref().is_some_and(|drawer| {
                crate::reader_controls::contains(
                    drawer.view.bounds(),
                    drawer.view.convertPoint_fromView(point, None),
                )
            })
            || state.pinned_notes.as_ref().is_some_and(|notes| {
                crate::reader_controls::contains(
                    notes.view.bounds(),
                    notes.view.convertPoint_fromView(point, None),
                )
            })
        {
            return false;
        }
        let layers: [&NSView; 3] = [
            &state.selection_actions,
            &state.margin.view,
            &state.compare_margin.view,
        ];
        if layers.iter().any(|layer| {
            !layer.isHidden()
                && crate::reader_controls::contains(
                    layer.bounds(),
                    layer.convertPoint_fromView(point, None),
                )
        }) {
            return false;
        }
        state.source_at(point).is_some()
    }

    pub(crate) fn reader_clicked(&self, point: NSPoint) {
        self.with_state(|s| {
            let tools_point = s.selection_actions.convertPoint_fromView(point, None);
            let tools = s.selection_actions.bounds();
            if !s.selection_actions.isHidden()
                && tools_point.x >= 0.0
                && tools_point.y >= 0.0
                && tools_point.x <= tools.size.width
                && tools_point.y <= tools.size.height
            {
                return Ok(());
            }
            s.hide_selection_actions();
            if s.compare.body_contains(point) {
                s.compare_active = true;
            } else {
                let point = s.primary_pane.convertPoint_fromView(point, None);
                let bounds = s.primary_pane.visibleRect();
                if point.x >= bounds.origin.x
                    && point.y >= bounds.origin.y
                    && point.x < bounds.origin.x + bounds.size.width
                    && point.y < bounds.origin.y + bounds.size.height
                {
                    s.compare_active = false;
                }
            }
            Ok(())
        });
    }

    pub(crate) fn receive_quote(&self, quote: Quote, offset: usize) -> bool {
        let Some(state) = self.ivars().state.get() else {
            return false;
        };
        let Ok(mut state) = state.try_borrow_mut() else {
            return false;
        };
        if !state
            .current
            .as_ref()
            .is_some_and(|book| book.id == quote.book_id)
            && !state
                .compare
                .book
                .as_ref()
                .is_some_and(|book| book.id == quote.book_id)
        {
            state.message("这条选文的书已关闭，请重新选择。");
            return false;
        }
        match state.insert_excerpt_segments(&quote.book_id, quote.anchor, quote.extra, offset) {
            Ok(()) => true,
            Err(error) => {
                state.message(&error.to_string());
                false
            }
        }
    }

    pub(crate) fn inspect_citation(&self, cite: Citation, range: NSRange, bounds: NSRect) {
        self.with_state(|s| {
            if s.relation_picks.is_some() {
                return s.pick_inline_excerpt(cite, range);
            }
            s.show_citation(self, cite, range, bounds)
        });
    }

    pub(crate) fn inspect_connection(&self, id: i64, bounds: NSRect) {
        self.with_state(|state| state.preview_connection(self, id, bounds));
    }

    pub(crate) fn inspect_article_reference(&self, cite: Citation, range: NSRange, bounds: NSRect) {
        self.with_articles(|view, store| {
            view.show_reference(self, store, cite, range.location, bounds)
        });
    }

    fn with_state(&self, operation: impl FnOnce(&mut State) -> Result<()>) {
        let Some(state) = self.ivars().state.get() else {
            return;
        };
        let Ok(mut state) = state.try_borrow_mut() else {
            return;
        };
        if let Err(error) = operation(&mut state) {
            state.message(&error.to_string());
        }
    }

    fn close_navigation(&self) {
        if let Some(popover) = self.ivars().navigation.borrow_mut().take() {
            popover.close();
        }
        if let Some(mut state) = self
            .ivars()
            .state
            .get()
            .and_then(|state| state.try_borrow_mut().ok())
        {
            state.close_reading_folders();
        }
    }

    pub(crate) fn dismiss_reading_folders_outside(&self, window: &NSWindow, point: NSPoint) {
        let Some(mut state) = self
            .ivars()
            .state
            .get()
            .and_then(|state| state.try_borrow_mut().ok())
        else {
            return;
        };
        if !state.reader_visible() || !std::ptr::eq(state.reader_host(), window) {
            return;
        }
        if let Some(drawer) = &state.reading_folders {
            let frame = drawer.view.convertRect_toView(drawer.view.bounds(), None);
            if !crate::reader_controls::contains(frame, point)
                && !crate::reader_controls::contains(state.reading_shelf.folder_anchor(None), point)
            {
                state.close_reading_folders();
            }
        }
    }

    pub(crate) fn hover_margin_note(&self, sender: &NSButton, entering: bool) {
        let has_menu = self
            .ivars()
            .navigation
            .borrow()
            .as_ref()
            .is_some_and(|popover| popover.isShown());
        self.with_state(|state| {
            let tag = sender.tag();
            if !entering {
                state.margin_hover.leave(tag);
                return Ok(());
            }
            if has_menu || !state.reader_visible() || state.pinned_notes.is_some() {
                return Ok(());
            }
            let (rail, pane) = if tag < 0 {
                (&state.compare_margin, &state.compare.view)
            } else {
                (&state.margin, &state.primary_pane)
            };
            let ids = rail.ids(tag.unsigned_abs().saturating_sub(1));
            if !ids.is_empty() {
                let mut notes = Vec::new();
                for (mark, snippet) in ids.iter().take(3).filter_map(|id| rail.note(*id)) {
                    let body = state
                        .store
                        .process_note(mark.id)?
                        .map(|note| note.body)
                        .or_else(|| {
                            state
                                .store
                                .zotero_annotation(mark.id)
                                .ok()
                                .flatten()
                                .map(|note| note.comment)
                        })
                        .unwrap_or_else(|| snippet.clone());
                    notes.push((mark, body));
                }
                state.margin_hover.show(
                    self,
                    sender,
                    &state.reader_workspace,
                    pane,
                    &notes,
                    ids.len(),
                );
            }
            Ok(())
        });
    }

    fn show_navigation(&self, sender: &NSButton, items: &[(&str, &str, Sel)]) {
        if let Some(popover) = self.ivars().navigation.borrow().as_ref()
            && popover.isShown()
        {
            popover.close();
            return;
        }
        let m = self.mtm();
        let height = items.len() as f64 * 38.0 + 12.0;
        let view = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 180.0, height));
        let surface = appearance::surface(m, view.bounds(), &appearance::color(0xfffefa, 0x242923));
        view.addSubview(&surface);
        for (index, &(title, icon, action)) in items.iter().enumerate() {
            let item = button(
                self,
                title,
                action,
                rect(9.0, height - 43.0 - index as f64 * 38.0, 162.0, 35.0),
            );
            appearance::toolbar_button(&item);
            appearance::add_icon(&item, icon);
            item.setAlignment(NSTextAlignment::Left);
            view.addSubview(&item);
        }
        self.show_tool_popover(sender, &view);
    }

    fn show_library_picker(&self, sender: &NSButton) {
        let m = self.mtm();
        let ink = appearance::color(0x405b64, 0xc8dce0);
        let surface = appearance::surface(
            m,
            rect(0.0, 0.0, 220.0, 122.0),
            &appearance::color(0xfcfcf8, 0x242923),
        );
        surface.setAccessibilityLabel(Some(&ns("选择书库")));
        for (title, action, y) in [
            ("读书", sel!(openShelf:), 63.0),
            ("Zotero", sel!(openZotero:), 8.0),
        ] {
            let item = button(self, title, action, rect(9.0, y, 202.0, 52.0));
            appearance::toolbar_button(&item);
            item.setAlignment(NSTextAlignment::Left);
            item.setFont(Some(&NSFont::systemFontOfSize(15.0)));
            item.setContentTintColor(Some(&ink));
            // Give the label a fixed left inset independent of the macOS icon font.
            item.setTitle(&ns(&format!("            {title}")));
            item.setAccessibilityLabel(Some(&ns(title)));
            surface.addSubview(&item);
            if title == "读书" {
                if let Some(image) =
                    NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("book"), None)
                {
                    let icon = NSImageView::imageViewWithImage(&image, m);
                    icon.setFrame(rect(24.0, y + 15.0, 20.0, 22.0));
                    icon.setContentTintColor(Some(&ink));
                    surface.addSubview(&icon);
                }
            } else {
                let logo = NSTextField::labelWithString(&ns("Z"), m);
                logo.setFrame(rect(25.0, y + 9.0, 23.0, 30.0));
                logo.setFont(NSFont::fontWithName_size(&ns("Georgia"), 23.0).as_deref());
                logo.setTextColor(Some(&appearance::color(0x917257, 0xd7b299)));
                surface.addSubview(&logo);
            }
        }
        self.show_tool_popover(sender, &surface);
    }

    fn show_tool_popover(&self, sender: &NSButton, view: &NSView) {
        self.show_tool_popover_at(sender, view, NSRectEdge::MinY);
    }

    fn show_tool_popover_at(&self, sender: &NSButton, view: &NSView, edge: NSRectEdge) {
        let m = self.mtm();
        let content = NSViewController::new(m);
        content.setView(view);
        let popover = NSPopover::new(m);
        popover.setContentViewController(Some(&content));
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(view.bounds().size);
        popover.showRelativeToRect_ofView_preferredEdge(sender.bounds(), sender, edge);
        self.ivars().navigation.replace(Some(popover));
    }

    fn finish(&self) -> bool {
        let Some(state) = self.ivars().state.get() else {
            return true;
        };
        let Ok(mut state) = state.try_borrow_mut() else {
            return false;
        };
        state.collect_flags(self);
        if state.import_job.is_some() {
            state.message("书籍正在复制到书库，请稍后退出。");
            return false;
        }
        if let Some(view) = state.zotero.as_ref().filter(|view| view.importing()) {
            view.message("正在复制 PDF 或读取批注，请稍后再退出。");
            if !state.reader_visible()
                && let Some(overlay) = &state.zotero_overlay
            {
                overlay.setHidden(false);
            }
            if let Some(window) = view.content.window() {
                window.makeKeyAndOrderFront(None);
            }
            return false;
        }
        if state.backup_job.is_some() {
            state.message("正在导出备份，请稍后退出。");
            return false;
        }
        if state.cloud_sync_job.is_some() && !state.sync_in_background {
            state.message("坚果云传输仍在进行。完成后可以退出问间。");
            return false;
        }
        if let Some(recovery) = state.recovery.as_ref().filter(|view| view.busy()) {
            recovery.show();
            return false;
        }
        let result = state
            .flush_draft()
            .and_then(|()| state.flush_question_draft())
            .and_then(|()| state.flush_articles())
            .and_then(|()| state.flush_process_draft())
            .and_then(|()| state.flush_connection_draft())
            .and_then(|()| state.flush_cards(self))
            .and_then(|()| state.persist_position())
            .and_then(|()| {
                let State { compare, store, .. } = &mut *state;
                compare.persist(store)
            });
        if let Err(error) = result {
            state.message(&format!("尚未保存，请保持窗口打开。{error}"));
            return false;
        }
        if state.reader_visible() { state.remember_pdf(); state.remember_board_position(); }
        if let Some(q) = state.questions.as_ref() { q.remember_view(&state.store); }
        if let Some(view)=&state.articles { view.remember(&state.store); }
        state.close_search();
        state.book_scan = None;
        state.scan.stop();
        state.compare.scan.stop();
        true
    }
}

pub(crate) fn ns(value: &str) -> Retained<NSString> {
    NSString::from_str(value)
}

pub(crate) fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

pub(crate) fn button(
    c: &Controller,
    title: &str,
    action: Sel,
    frame: NSRect,
) -> Retained<NSButton> {
    let value = unsafe {
        NSButton::buttonWithTitle_target_action(&ns(title), Some(c), Some(action), c.mtm())
    };
    value.setFrame(frame);
    value
}

pub(crate) fn popup(c: &Controller, action: Sel, frame: NSRect) -> Retained<NSPopUpButton> {
    let item = NSPopUpButton::initWithFrame_pullsDown(c.mtm().alloc(), frame, false);
    unsafe {
        item.setTarget(Some(c));
        item.setAction(Some(action));
    }
    item
}

impl State {
    fn new(root: &Path, c: &Controller) -> Result<Self> {
        let store = Store::open(root)?;
        let m = c.mtm();
        let window = ReaderWindow::new_for_owner(
            c,
            rect(0.0, 0.0, 1180.0, 760.0),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Resizable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::FullSizeContentView,
        );
        window.setTitle(&ns("问间 · 读书"));
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarAppearsTransparent(true);
        for button in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(control) = window.standardWindowButton(button) {
                control.setHidden(true);
            }
        }
        unsafe { window.setReleasedWhenClosed(false) };
        window.setContentMinSize(NSSize::new(1050.0, 520.0));
        window.center();
        let root_view = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 1180.0, 760.0));
        window.setContentView(Some(&root_view));
        window.setDelegate(Some(ProtocolObject::from_ref(c)));

        use crate::reader_header::{self, Role};
        use NSAutoresizingMaskOptions as A;
        let chrome = reader_header::header_paper();
        let paper = reader_header::note_paper();
        let rule = reader_header::rule();
        let ink = reader_header::ink();
        let muted = reader_header::muted();
        let header_height = reader_header::HEIGHT;
        let body_height = 734.0 - header_height;
        let top = reader_header::Header::new(m, rect(0.0, body_height, 708.0, header_height));
        top.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        let background = appearance::surface(m, top.bounds(), &chrome);
        background.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        top.addSubview(&background);
        let separator = appearance::surface(m, rect(0.0, 0.0, 708.0, 1.0), &rule);
        separator.setAutoresizingMask(A::ViewWidthSizable);
        top.addSubview(&separator);
        let command = |title, action, x, w| {
            let control = button(c, title, action, rect(x, 51.0, w, 32.0));
            appearance::reader_action(&control);
            control.setContentTintColor(Some(&ink));
            top.addSubview(&control);
            control
        };
        let color_face = appearance::surface(m, rect(0.0, 0.0, 34.0, 31.0), &chrome);
        let color_button = button(c, "颜色", sel!(openMarkPalette:), color_face.bounds());
        appearance::toolbar_button(&color_button);
        color_button.setToolTip(Some(&ns("标记颜色")));
        color_button.setAccessibilityLabel(Some(&ns("标记颜色")));
        color_button.setAlignment(NSTextAlignment::Right);
        color_button.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        color_button.setContentTintColor(Some(&ink));
        let tint = crate::mark_colors::tint(crate::mark_colors::preference(&store.db, false)?, 1.0);
        let palette_swatch =
            appearance::bordered_surface(m, rect(8.0, 8.0, 13.0, 13.0), &tint, &tint, 6.5);
        color_face.addSubview(&palette_swatch);
        color_face.addSubview(&color_button);
        top.addSubview(&color_face);
        let library_button = command("", sel!(toggleReadingShelf:), 86.0, 34.0);
        library_button.setAccessibilityLabel(Some(&ns("显示或收起书架")));
        library_button.setToolTip(Some(&ns("显示或收起书架")));

        let books_menu = popup(c, sel!(selectBook:), rect(124.0, 51.0, 192.0, 29.0));
        appearance::quiet_menu(&books_menu);
        books_menu.setFont(Some(&NSFont::systemFontOfSize_weight(14.0, unsafe {
            NSFontWeightSemibold
        })));
        books_menu.setAlignment(NSTextAlignment::Left);
        if let Some(cell) = books_menu
            .cell()
            .and_then(|cell| cell.downcast::<NSPopUpButtonCell>().ok())
        {
            cell.setArrowPosition(NSPopUpArrowPosition::NoArrow);
            cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        books_menu.setContentTintColor(Some(&ink));
        books_menu.setAccessibilityLabel(Some(&ns("当前阅读书目")));
        top.addSubview(&books_menu);
        let search_button = command("", sel!(openBookSearch:), 342.0, 35.0);
        search_button.setAccessibilityLabel(Some(&ns("搜索本书")));
        search_button.setToolTip(Some(&ns("搜索本书")));
        search_button.setEnabled(false);
        let compare_button = command("对照", sel!(toggleComparison:), 477.0, 69.0);
        compare_button.setToolTip(Some(&ns("对照阅读")));
        compare_button.setEnabled(false);
        let record = command("", sel!(openReadingActions:), 550.0, 40.0);
        record.setAccessibilityLabel(Some(&ns("阅读更多操作")));
        record.setToolTip(Some(&ns("阅读更多操作")));
        let board_face = appearance::bordered_surface(
            m,
            rect(0.0, 0.0, 82.0, 31.0),
            &reader_header::active(),
            &appearance::color(0xdce6d6, 0x526651),
            6.0,
        );
        let board_button = button(c, "写笔记", sel!(toggleBoardPanel:), board_face.bounds());
        appearance::toolbar_button(&board_button);
        board_button.setButtonType(NSButtonType::OnOff);
        board_button.setContentTintColor(Some(&ink));
        board_button.setAccessibilityLabel(Some(&ns("写笔记")));
        board_button.setState(NSControlStateValueOn);
        board_button.setToolTip(Some(&ns("显示或收起笔记板")));
        board_face.addSubview(&board_button);
        top.addSubview(&board_face);
        let process_note_face = appearance::bordered_surface(
            m,
            rect(452.0, 55.0, 86.0, 32.0),
            &NSColor::clearColor(),
            &NSColor::clearColor(),
            7.0,
        );
        let process_note_button = button(
            c,
            "过程笔记",
            sel!(togglePageProcessNotes:),
            process_note_face.bounds(),
        );
        appearance::toolbar_button(&process_note_button);
        process_note_button.setContentTintColor(Some(&ink));
        process_note_button.setButtonType(NSButtonType::OnOff);
        process_note_button.setAccessibilityLabel(Some(&ns("过程笔记")));
        process_note_button.setToolTip(Some(&ns("展开过程笔记，随阅读位置更新")));
        process_note_face.addSubview(&process_note_button);
        top.addSubview(&process_note_face);
        let exit_surface = appearance::bordered_surface(
            m,
            rect(0.0, 0.0, 72.0, 32.0),
            &appearance::color(0xf7f9f4, 0x313a33),
            &appearance::color(0xccd5cb, 0x516055),
            7.0,
        );
        let exit_button = button(
            c,
            "退出阅读",
            sel!(exitReading:),
            rect(2.0, 2.0, 70.0, 29.0),
        );
        appearance::toolbar_button(&exit_button);
        exit_button.setContentTintColor(Some(&appearance::color(0x415347, 0xcbdbce)));
        exit_button.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        exit_button.setAccessibilityLabel(Some(&ns("退出阅读")));
        exit_button.setToolTip(Some(&ns("退出阅读")));
        exit_surface.addSubview(&exit_button);
        for (control, symbol) in [
            (&*library_button, "sidebar.leading"),
            (&*search_button, "magnifyingglass"),
            (&*compare_button, "rectangle.split.2x1"),
            (&*board_button, "pencil"),
            (&*process_note_button, "text.bubble"),
            (&*record, "ellipsis"),
        ] {
            appearance::add_icon(control, symbol);
        }
        let navigation = |title, action, x, w| {
            let control = button(c, title, action, rect(x, 12.0, w, 30.0));
            appearance::reader_action(&control);
            control.setContentTintColor(Some(&ink));
            top.addSubview(&control);
            control
        };
        let previous_button = navigation("", sel!(previousPage:), 14.0, 38.0);
        let next_button = navigation("", sel!(nextPage:), 136.0, 38.0);
        for (button, name, icon) in [
            (&previous_button, "上一页", "arrow.left"),
            (&next_button, "下一页", "arrow.right"),
        ] {
            button.setAccessibilityLabel(Some(&ns(name)));
            button.setToolTip(Some(&ns(name)));
            appearance::add_icon(button, icon);
        }
        let display_mode = reader_header::PdfLayouts::new(c);
        top.addSubview(&display_mode.view);
        let pdf_chapters =
            PdfChapterMenu::new(c, sel!(choosePdfChapter:), rect(425.0, 12.0, 91.0, 28.0));
        appearance::quiet_menu(&pdf_chapters.button);
        top.addSubview(&pdf_chapters.button);
        let type_button = navigation("Aa",sel!(showEpubStyle:), 600.0,44.0);
        type_button.setAccessibilityLabel(Some(&ns("EPUB 排版")));
        type_button.setToolTip(Some(&ns("字体、行距、页边距与纸张")));
        type_button.setFont(Some(&NSFont::systemFontOfSize(16.0)));
        let epub_toc_button = navigation("目录", sel!(toggleEpubToc:), 176.0, 208.0);
        appearance::add_icon(&epub_toc_button, "list.bullet");
        epub_toc_button.setAlignment(NSTextAlignment::Left);
        if let Some(cell) = epub_toc_button.cell() {
            cell.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        epub_toc_button.setAccessibilityLabel(Some(&ns("EPUB 目录")));
        epub_toc_button.setHidden(true);
        let page_field = NSTextField::initWithFrame(m.alloc(), rect(56.0, 13.0, 36.0, 24.0));
        page_field.setAlignment(NSTextAlignment::Right);
        page_field.setBordered(false);
        page_field.setDrawsBackground(false);
        page_field.setTextColor(Some(&ink));
        page_field.setPlaceholderString(Some(&ns("页码")));
        page_field.setAccessibilityLabel(Some(&ns("PDF 页码")));
        unsafe {
            page_field.setTarget(Some(c));
            page_field.setAction(Some(sel!(jumpPage:)));
        }
        top.addSubview(&page_field);
        let pdf_page_total = NSTextField::labelWithString(&ns(""), m);
        pdf_page_total.setFrame(rect(91.0, 13.0, 38.0, 21.0));
        pdf_page_total.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        pdf_page_total.setTextColor(Some(&NSColor::secondaryLabelColor()));
        top.addSubview(&pdf_page_total);
        let ocr_button = navigation("", sel!(recognizePage:), 647.0, 40.0);
        ocr_button.setAccessibilityLabel(Some(&ns("识别文字")));
        ocr_button.setToolTip(Some(&ns("识别文字")));
        appearance::add_icon(&ocr_button, "text.viewfinder");
        ocr_button.setAutoresizingMask(A::ViewMinXMargin);
        ocr_button.setEnabled(false);
        let pdf_zoom = NSView::initWithFrame(m.alloc(), rect(263.0, 12.0, 159.0, 30.0));
        pdf_zoom.addSubview(&appearance::bordered_surface(
            m,
            rect(34.0, 1.0, 82.0, 28.0),
            &appearance::color(0xf6f8f5, 0x333d36),
            &rule,
            6.0,
        ));
        let pdf_zoom_menu = popup(c, sel!(zoomPdf:), rect(34.0, 1.0, 82.0, 26.0));
        appearance::quiet_menu(&pdf_zoom_menu);
        pdf_zoom_menu.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        pdf_zoom_menu.setAccessibilityLabel(Some(&ns("PDF 显示方式")));
        for title in ["适合宽度", "适合页面", "100%"] {
            pdf_zoom_menu.addItemWithTitle(&ns(title));
        }
        pdf_zoom.addSubview(&pdf_zoom_menu);
        for (label, tag, x, symbol) in [
            ("缩小 PDF", -1, 0.0, "minus.magnifyingglass"),
            ("放大 PDF", 1, 119.0, "plus.magnifyingglass"),
        ] {
            let zoom = button(c, "", sel!(zoomPdf:), rect(x, 0.0, 32.0, 30.0));
            appearance::reader_action(&zoom);
            appearance::add_icon(&zoom, symbol);
            zoom.setContentTintColor(Some(&muted));
            zoom.setAccessibilityLabel(Some(&ns(label)));
            zoom.setToolTip(Some(&ns(label)));
            zoom.setTag(tag);
            pdf_zoom.addSubview(&zoom);
        }
        top.addSubview(&pdf_zoom);
        let epub_page_field = NSTextField::initWithFrame(m.alloc(), page_field.frame());
        epub_page_field.setAlignment(NSTextAlignment::Center);
        epub_page_field.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            13.0, unsafe { NSFontWeightRegular },
        )));
        epub_page_field.setPlaceholderString(Some(&ns("跳页")));
        epub_page_field.setFocusRingType(NSFocusRingType::None);
        epub_page_field.setTextColor(Some(&ink));
        epub_page_field.setAccessibilityLabel(Some(&ns("EPUB 页码")));
        unsafe {
            epub_page_field.setTarget(Some(c));
            epub_page_field.setAction(Some(sel!(jumpEpubPage:)));
        }
        epub_page_field.setHidden(true);
        top.addSubview(&epub_page_field);
        let epub_page_kind = NSTextField::labelWithString(&ns(""), m);
        epub_page_kind.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        epub_page_kind.setTextColor(Some(&NSColor::secondaryLabelColor()));
        epub_page_kind.setFrame(rect(103.0, 8.0, 37.0, 19.0));
        epub_page_kind.setHidden(true);
        top.addSubview(&epub_page_kind);

        let empty_reader_header = appearance::surface(m, top.bounds(), &chrome);
        empty_reader_header.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        top.addSubview(&empty_reader_header);
        top.addSubview(&exit_surface);
        top.bind(&[
            (Role::Shelf, &library_button),
            (Role::Title, &books_menu),
            (Role::Color, &color_face),
            (Role::Search, &search_button),
            (Role::Compare, &compare_button),
            (Role::Board, &board_face),
            (Role::ProcessNotes, &process_note_face),
            (Role::More, &record),
            (Role::Exit, &exit_surface),
            (Role::Previous, &previous_button),
            (Role::Next, &next_button),
            (Role::Page, &page_field),
            (Role::PageTotal, &pdf_page_total),
            (Role::EpubPage, &epub_page_field),
            (Role::EpubKind, &epub_page_kind),
            (Role::Modes, &display_mode.view),
            (Role::Zoom, &pdf_zoom),
            (Role::PdfChapter, &pdf_chapters.button),
            (Role::EpubChapter, &epub_toc_button),
            (Role::Appearance, &type_button),
            (Role::Ocr, &ocr_button),
        ]);
        let split = reader_header::ReadingSplit::new(m, rect(0.0, 0.0, 1180.0, 760.0));
        split.setIdentifier(Some(&ns("reader-workspace-layout")));
        split.setVertical(true);
        split.setDividerStyle(NSSplitViewDividerStyle::Thin);
        split.setDelegate(Some(ProtocolObject::from_ref(c)));
        split.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        root_view.addSubview(&split);

        let reading_column = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 708.0, 734.0));
        let reading_split = reader_header::ReadingSplit::new(m, rect(0.0, 0.0, 708.0, body_height));
        reading_split.setVertical(true);
        reading_split.setDividerStyle(NSSplitViewDividerStyle::Thin);
        reading_split.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        reading_column.addSubview(&reading_split);
        reading_column.addSubview(&top);
        let left = NSView::initWithFrame(m.alloc(), reading_split.bounds());
        let right = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 471.0, 734.0));
        reading_split.addArrangedSubview(&left);
        split.addArrangedSubview(&reading_column);
        split.addArrangedSubview(&right);
        split.setPosition_ofDividerAtIndex(708.0, 0);
        let backdrop = reader_header::stage();
        let reading_background = appearance::surface(m, left.bounds(), &backdrop);
        reading_background.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        left.addSubview(&reading_background);
        let reader = unsafe {
            PDFView::initWithFrame(
                m.alloc(),
                rect(
                    37.0,
                    0.0,
                    left.bounds().size.width - 80.0,
                    left.bounds().size.height - 35.0,
                ),
            )
        };
        reader.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        unsafe {
            reader.setDisplayMode(PDFDisplayMode::SinglePage);
            reader.setAutoScales(true);
            reader.setBackgroundColor(&backdrop);
            reader.setPageBreakMargins(NSEdgeInsets {
                top: 0.0,
                left: 0.0,
                bottom: 14.0,
                right: 0.0,
            });
        }
        left.addSubview(&reader);
        let focus_page = NSTextField::labelWithString(&ns(""), m);
        focus_page.setTextColor(Some(&muted));
        focus_page.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            11.0, unsafe { NSFontWeightRegular },
        )));
        focus_page.setAccessibilityLabel(Some(&ns("阅读进度")));
        focus_page.setAlignment(NSTextAlignment::Center);
        focus_page.setHidden(true);
        left.addSubview(&focus_page);
        let epub_size = left.bounds().size;
        let epub_view = epub_view::Reader::new(
            c,
            rect(
                0.0,
                0.0,
                (epub_size.width - 43.0).max(0.0),
                epub_size.height,
            ),
            false,
        );
        left.addSubview(&epub_view.view);
        let empty_face =
            appearance::surface(m, left.bounds(), &appearance::color(0xf5f6f2, 0x262c27));
        empty_face.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        left.addSubview(&empty_face);
        let empty = NSView::initWithFrame(
            m.alloc(),
            rect(
                (left.bounds().size.width - 376.0) / 2.0,
                (left.bounds().size.height - 183.0) / 2.0 + 32.0,
                376.0,
                183.0,
            ),
        );
        empty.setAutoresizingMask(
            A::ViewMinXMargin | A::ViewMaxXMargin | A::ViewMinYMargin | A::ViewMaxYMargin,
        );
        let artwork =
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns("book"), None);
        if let Some(image) = artwork {
            let icon = NSImageView::imageViewWithImage(&image, m);
            icon.setFrame(rect(169.0, 132.0, 40.0, 40.0));
            icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            icon.setContentTintColor(Some(&appearance::color(0x6c8975, 0xb1cbb9)));
            empty.addSubview(&icon);
        }
        let shelf_empty_title = NSTextField::labelWithString(&ns("把书带进问间"), m);
        shelf_empty_title.setFrame(rect(0.0, 85.0, 376.0, 32.0));
        shelf_empty_title.setAlignment(NSTextAlignment::Center);
        shelf_empty_title.setFont(NSFont::fontWithName_size(&ns("Songti SC"), 23.0).as_deref());
        shelf_empty_title.setTextColor(Some(&ink));
        empty.addSubview(&shelf_empty_title);
        let shelf_empty_caption =
            NSTextField::labelWithString(&ns("支持 PDF 和 EPUB，书籍保存在本机。"), m);
        shelf_empty_caption.setFrame(rect(0.0, 51.0, 376.0, 25.0));
        shelf_empty_caption.setAlignment(NSTextAlignment::Center);
        shelf_empty_caption.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        shelf_empty_caption.setTextColor(Some(&muted));
        empty.addSubview(&shelf_empty_caption);
        let import_face = appearance::bordered_surface(
            m,
            rect(134.0, 0.0, 108.0, 36.0),
            &appearance::color(0x456653, 0x405f4d),
            &appearance::color(0x456653, 0x405f4d),
            8.0,
        );
        let add = button(
            c,
            "导入书籍",
            sel!(importRailBook:),
            rect(2.0, 2.0, 104.0, 31.0),
        );
        appearance::toolbar_button(&add);
        appearance::add_icon(&add, "doc.badge.plus");
        add.setContentTintColor(Some(&NSColor::whiteColor()));
        import_face.addSubview(&add);
        empty.addSubview(&import_face);
        empty_face.addSubview(&empty);
        let reading_shelf = crate::reading_shelf_rail::Rail::new(c, root_view.bounds().size.height);
        root_view.addSubview(&reading_shelf.view);

        let paper_background = appearance::surface(m, right.bounds(), &paper);
        paper_background.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        right.addSubview(&paper_background);
        let board_top = right.bounds().size.height;
        let board_book = NSTextField::labelWithString(&ns(""), m);
        board_book.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        board_book.setTextColor(Some(&muted));
        board_book.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        // The book name yields to the controls when the board is narrow.
        board_book.setFrame(rect(128.0, board_top - 33.0, 224.0, 17.0));
        board_book.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        right.addSubview(&board_book);

        let board_menu = popup(
            c,
            sel!(chooseReadingBoard:),
            rect(12.0, board_top - 39.0, 112.0, 30.0),
        );
        appearance::quiet_menu(&board_menu);
        board_menu.setContentTintColor(Some(&ink));
        board_menu.setFont(Some(&NSFont::systemFontOfSize_weight(13.0, unsafe {
            NSFontWeightMedium
        })));
        board_menu.setAutoresizingMask(A::ViewMinYMargin | A::ViewMaxXMargin);
        board_menu.setAccessibilityLabel(Some(&ns("本书笔记")));
        board_menu.addItemWithTitle(&ns("本书笔记"));
        board_menu.setEnabled(false);
        right.addSubview(&board_menu);

        let board_action = |title, symbol, action, x| {
            let item = button(c, "", action, rect(x, board_top - 39.0, 30.0, 30.0));
            appearance::reader_action(&item);
            appearance::add_icon(&item, symbol);
            item.setImagePosition(NSCellImagePosition::ImageOnly);
            item.setContentTintColor(Some(&ink));
            item.setToolTip(Some(&ns(title)));
            item.setAccessibilityLabel(Some(&ns(title)));
            item.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
            right.addSubview(&item);
            item
        };
        let records_button = board_action("查找本书笔记", "magnifyingglass", sel!(openBoardNotesLookup:), 358.0);
        records_button.setEnabled(false);
        board_action("新建笔记", "square.and.pencil", sel!(createReadingBoard:), 392.0);
        board_action("收起笔记", "sidebar.right", sel!(toggleBoardPanel:), 429.0);

        let board_tool = |title, action, x, width| {
            let tool = button(c, title, action, rect(x, board_top - 83.0, width, 28.0));
            appearance::reader_action(&tool);
            tool.setContentTintColor(Some(&appearance::color(0x55674e, 0xaabda6)));
            tool.setFont(Some(&NSFont::systemFontOfSize(12.0)));
            tool.setAutoresizingMask(A::ViewMinYMargin);
            right.addSubview(&tool);
            tool
        };
        board_tool("引用选文", sel!(addExcerpt:), 13.0, 61.0);
        board_tool("已有摘录", sel!(openBoardExcerpts:), 76.0, 61.0);
        let board_relation = board_tool("梳理联系", sel!(openBoardConnection:), 138.0, 70.0);
        let board_delete = board_tool("", sel!(deleteBoardNote:), 434.0, 28.0);
        board_delete.setAutoresizingMask(A::ViewMinXMargin | A::ViewMinYMargin);
        board_delete.setToolTip(Some(&ns("删除本篇笔记")));
        appearance::add_icon(&board_delete, "trash");
        board_delete.setAccessibilityLabel(Some(&ns("删除本篇笔记")));
        board_delete.setHidden(true);

        let board_fields_rule =
            appearance::surface(m, rect(17.0, board_top - 96.0, 431.0, 1.0), &rule);
        board_fields_rule.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        right.addSubview(&board_fields_rule);
        let board_title =
            NSTextField::initWithFrame(m.alloc(), rect(17.0, board_top - 147.0, 431.0, 32.0));
        board_title.setBordered(false);
        board_title.setDrawsBackground(false);
        board_title.setFocusRingType(NSFocusRingType::None);
        let title_placeholder = unsafe {
            NSAttributedString::initWithString_attributes(
                NSAttributedString::alloc(),
                &ns("标题（选填）"),
                Some(&NSDictionary::from_slices(
                    &[NSForegroundColorAttributeName],
                    &[appearance::color(0x989f97, 0x9fae9d).as_ref()],
                )),
            )
        };
        board_title.setPlaceholderAttributedString(Some(&title_placeholder));
        board_title.setEditable(false);
        board_title.setFont(Some(&NSFont::systemFontOfSize_weight(20.0, unsafe {
            NSFontWeightMedium
        })));
        board_title.setTextColor(Some(&ink));
        board_title.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        board_title.setAutoresizingMask(A::ViewWidthSizable | A::ViewMinYMargin);
        board_title.setAccessibilityLabel(Some(&ns("笔记标题")));
        right.addSubview(&board_title);
        let board_topics = button(
            c,
            "▸ 主题 +",
            sel!(editBoardTopics:),
            rect(254.0, 16.0, 76.0, 26.0),
        );
        let board_questions = button(
            c,
            "▸ 关联问题",
            sel!(linkBoardQuestion:),
            rect(331.0, 16.0, 91.0, 26.0),
        );
        for item in [&board_topics, &board_questions] {
            appearance::toolbar_button(item);
            item.setContentTintColor(Some(&muted));
            item.setAutoresizingMask(A::ViewMinXMargin);
            right.addSubview(item);
        }
        let save = button(c, "", sel!(saveBoard:), rect(423.0, 16.0, 27.0, 26.0));
        save.setAccessibilityLabel(Some(&ns("保存笔记")));
        save.setToolTip(Some(&ns("保存笔记")));
        save.setAutoresizingMask(A::ViewMinXMargin);
        appearance::toolbar_button(&save);
        appearance::add_icon(&save, "ellipsis");
        right.addSubview(&save);

        let scroll = NSScrollView::initWithFrame(
            m.alloc(),
            rect(16.0, 53.0, 437.0, (board_top - 204.0).max(1.0)),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setBackgroundColor(&paper);
        let editor = BoardView::new_for_scroll(c, rect(0.0, 0.0, 437.0, 477.0));
        editor.set_placeholder("在这里写下自己的思考……");
        scroll.setDocumentView(Some(&editor));
        scroll.setAutoresizingMask(A::ViewWidthSizable | A::ViewHeightSizable);
        scroll.setBorderType(NSBorderType::NoBorder);
        editor.setRichText(true);
        editor.setImportsGraphics(false);
        editor.setAllowsUndo(true);
        editor.setAutomaticQuoteSubstitutionEnabled(false);
        editor.setBackgroundColor(&paper);
        editor.setTextContainerInset(NSSize::new(1.0, 8.0));
        editor.setFont(Some(&NSFont::systemFontOfSize(16.0)));
        editor.setEditable(false);
        editor.setDelegate(Some(ProtocolObject::from_ref(c)));
        editor.register_excerpt_drops();
        right.addSubview(&scroll);

        let footer_line = appearance::surface(m, rect(20.0, 49.0, 431.0, 1.0), &rule);
        footer_line.setAutoresizingMask(A::ViewWidthSizable);
        right.addSubview(&footer_line);
        let status = NSTextField::labelWithString(&ns(""), m);
        status.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        status.setTextColor(Some(&muted));
        status.setFrame(rect(12.0, 20.0, 238.0, 17.0));
        status.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        status.setAutoresizingMask(A::ViewWidthSizable | A::ViewMaxYMargin);
        right.addSubview(&status);

        let selection_actions =
            appearance::bordered_surface(m, rect(0.0, 0.0, 207.0, 35.0), &paper, &rule, 7.0);
        selection_actions.setHidden(true);
        selection_actions.setWantsLayer(true);
        crate::reader_controls::shadow(&selection_actions);
        let primary_action = appearance::bordered_surface(
            m,
            rect(4.0, 4.0, 62.0, 27.0),
            &appearance::color(0xf6eed0, 0x564b30),
            &appearance::color(0xf6eed0, 0x564b30),
            6.0,
        );
        selection_actions.addSubview(&primary_action);
        for (caption, action, icon, x, width) in [
            ("高亮", sel!(highlight:), "highlighter", 5.0, 60.0),
            (
                "过程笔记",
                sel!(writeProcessSelection:),
                "text.bubble",
                76.0,
                100.0,
            ),
            ("", sel!(openReadingActions:), "ellipsis", 171.0, 29.0),
        ] {
            let tool = button(c, caption, action, rect(x, 2.0, width, 30.0));
            appearance::toolbar_button(&tool);
            appearance::add_icon(&tool, icon);
            tool.setContentTintColor(Some(&ink));
            if caption.is_empty() {
                tool.setAccessibilityLabel(Some(&ns("选文更多操作")));
            }
            selection_actions.addSubview(&tool);
        }
        let selection_delete = button(
            c,
            "删除",
            sel!(deleteSelectedAnnotation:),
            rect(207.0, 2.0, 62.0, 30.0),
        );
        appearance::toolbar_button(&selection_delete);
        appearance::add_icon(&selection_delete, "trash");
        selection_delete.setAccessibilityLabel(Some(&ns("删除所选高亮或批注")));
        selection_delete.setHidden(true);
        selection_actions.addSubview(&selection_delete);
        root_view.addSubview(&selection_actions);
        reader.setPostsFrameChangedNotifications(true);
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                c,
                sel!(pdfViewportResized:),
                Some(NSViewFrameDidChangeNotification),
                Some(&reader),
            );
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                c,
                sel!(textDidChange:),
                Some(NSControlTextDidChangeNotification),
                Some(&board_title),
            );
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                c,
                sel!(pdfPageChanged:),
                Some(PDFViewPageChangedNotification),
                Some(&reader),
            );
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                c,
                sel!(readingSelectionChanged:),
                Some(PDFViewSelectionChangedNotification),
                Some(&reader),
            );
            epub_view.observe_selection(c);
            // The reader can move between the library and the main window.
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                c,
                sel!(epubResizeEnded:),
                Some(NSWindowDidEndLiveResizeNotification),
                None,
            );
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                c,
                sel!(epubViewportResized:),
                Some(NSViewFrameDidChangeNotification),
                Some(&epub_view.view),
            );
        }
        Ok(Self {
            store,
            root: root.to_owned(),
            window,
            reader_workspace: root_view.clone(),
            focus_shelf: None,
            focus_page,
            reader_header: top,
            shelf_empty_title,
            shelf_empty_caption,
            shelf_empty_import: import_face,
            reader_overlay: None,
            zotero_overlay: None,
            workspace_split: split,
            reading_shelf,
            shelf_lookup: None,
            reading_folders: None,
            board_panel: right,
            board_button,
            board_delete,
            board_width: 459.0,
            reading_split,
            primary_pane: left,
            compare: Comparison::new(c),
            compare_button,
            compare_active: false,
            single_divider: None,
            reader,
            palette_swatch,
            selection_actions,
            selection_delete,
            shown_quote: None,
            selected_saved: None,
            margin: crate::process_margin::Rail::new(c, &root_view, false),
            compare_margin: crate::process_margin::Rail::new(c, &root_view, true),
            margin_hover: crate::process_margin::Hover::new(c, &root_view),
            pinned_notes: None,
            follow_process_notes: false,
            follow_process_secondary: false,
            process_note_button,
            process_note_face,
            empty_reader_header,
            trail: navigation::Trail::default(),
            pdf_zoom_mode: PdfZoomMode::Width,
            pdf_zoom_menu,
            editor,
            board_menu,
            board_title,
            board_topics,
            board_questions,
            board_relation,
            relation_picks: None,
            books_menu,
            records_button,
            ocr_button,
            search_button,
            display_mode,
            pdf_layout_choice: None,
            facing_scan_pair: None,
            facing_scan_next: None,
            pdf_chapters,
            pdf_zoom,
            epub_toc_button,
            epub_toc: None,
            epub_toc_folded: HashSet::new(),
            epub_page_field,
            epub_page_kind,
            epub_view,
            epub: None,
            recent_epub: None,
            scan: ScanReader::default(),
            status,
            board_book,
            page_field,
            pdf_page_total,
            empty: empty_face,
            books: Vec::new(),
            current: None,
            document: None,
            overlays: HashMap::new(),
            draft_due: Autosave::default(),
            page_due: None,
            compare_due: None,
            import_job: None,
            backup_job: None,
            cloud_sync_job: None,
            cloud_sync_status: "资料保存在本机".into(),
            sync_schedule: crate::sync_schedule::Schedule::load(root),
            sync_generation: None,
            sync_in_background: false,
            update_job: None,
            oss_backup_job: None,
            plugin_market_job: None,
            pdf_export_job: None,
            recovery: None,
            shelf: None,
            zotero: None,
            reading_records: None,
            board_lookup: None,
            historical_sources: Vec::new(),
            process_editor: None,
            paired_placements: Vec::new(),
            connection_editor: None,
            preview: None,
            search_panel: None,
            book_scan: None,
            scan_notice: None,
            questions: None,
            cards: None,
            finder: None,
            articles: None,
            article_insertion: None,
        })
    }

    fn message(&self, text: &str) {
        let text = if text.is_empty() && self.current.is_some() {
            "尚未修改"
        } else {
            text
        };
        self.status.setStringValue(&ns(text));
        self.status.setToolTip(Some(&ns(text)));
    }

    fn show_workspace_history(&mut self, owner: &Controller) -> Result<()> {
        self.flush_question_draft()?;
        let entries = crate::workspace_history::entries(&self.store)?;
        let questions = self.questions.get_or_insert_with(|| Questions::new(owner));
        questions.show_history(owner, &entries)
    }

    fn open_workspace_history_entry(&mut self, owner: &Controller, index: usize) -> Result<()> {
        use crate::workspace_history::Target;
        let Some(questions) = &mut self.questions else {
            return Ok(());
        };
        let Some(target) = questions.history_target(index) else {
            return Ok(());
        };
        questions.close_history();
        match target {
            Target::Question(id) => questions.show_question(owner, &self.store, id),
            Target::Card(id) => self.show_cards(owner, Some(id)),
            Target::ReadingBoard(id, version) => {
                let (book, _, _) = crate::reading_boards::read(&self.store.db, id)?;
                self.open_library_book(owner, &book)?;
                self.set_board_visible(true)?;
                self.switch_reading_board(owner.mtm(), Some(id))?;
                self.show_board_history(owner, id, version)
            }
            Target::Connection(id) => self.show_connection(owner, Some(id)),
            Target::Article(id, version) => {
                let (title,body,date):(String,String,i64)=self.store.db.query_row(
                    "SELECT title,body,saved_at FROM article_versions WHERE article_id=?1 AND id=?2",
                    rusqlite::params![id,version],|r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
                )?;
                crate::question_view::review_text(
                    owner.mtm(),
                    &title,
                    &timestamp(date),
                    &board::searchable_text(&body),
                );
                Ok(())
            }
            Target::ProcessNote(id, version) => {
                let mark = self.store.reading_mark(id)?.ok_or("找不到这条过程笔记。")?;
                let (body, reason, date): (String, String, i64) = self.store.db.query_row(
                    "SELECT body,reason,revised_at FROM process_note_versions WHERE mark_id=?1 AND id=?2",
                    rusqlite::params![id, version], |r| Ok((r.get(0)?, r.get(1)?,r.get(2)?)),
                )?;
                let title = format!("过程笔记修改 · {}", timestamp(date));
                let detail = self.source_label(&mark);
                let old = if reason.is_empty() {
                    format!("{}\n\n{body}", mark.anchor.quote)
                } else {
                    format!("修改原因 · {reason}\n\n{}\n\n{body}", mark.anchor.quote)
                };
                crate::question_view::review_text(owner.mtm(), &title, &detail, &old);
                Ok(())
            }
        }
    }

    fn show_board_history(&mut self, owner: &Controller, note: i64, version: i64) -> Result<()> {
        let (body, date): (String, i64) = self.store.db.query_row(
            "SELECT body,saved_at FROM reading_board_history WHERE board_id=?1 AND id=?2",
            rusqlite::params![note, version],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let archived = crate::legacy_migration::archived_board_revision(
            &self.store.db,
            note,
            version,
            &body,
            date,
        )?;
        self.historical_sources = if let Some(snapshot) = &archived {
            crate::legacy_migration::historical_sources(snapshot)
        } else {
            let mut sources = Vec::new();
            for citation in board::stored_reading_citations(&body) {
                if let Some(mark) = self.store.reading_mark(citation.id)? {
                    let passage = self.store.same_passage(mark.id)?.map_or_else(
                        || mark.anchor.quote.clone(),
                        |parts| {
                            parts
                                .into_iter()
                                .map(|part| part.anchor.quote)
                                .collect::<Vec<_>>()
                                .join("\n\n")
                        },
                    );
                    sources.push((
                        citation.label,
                        format!("{}\n\n{}", self.source_label(&mark), passage),
                    ));
                }
            }
            sources
        };
        let m = owner.mtm();
        let height = 380.0;
        let panel = appearance::surface(
            m,
            rect(0.0, 0.0, 410.0, height),
            &crate::reader_header::note_paper(),
        );
        let stamp = timestamp(date);
        let reason = archived
            .as_ref()
            .and_then(|snapshot| snapshot["reason"].as_str())
            .filter(|reason| !reason.trim().is_empty());
        let caption = format!("笔记历史 · {stamp}");
        let heading = NSTextField::labelWithString(&ns(&caption), m);
        heading.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        heading.setFrame(rect(14.0, 344.0, 376.0, 23.0));
        panel.addSubview(&heading);
        let visible = board::searchable_text(&body);
        let text = if let Some(reason) = reason {
            format!("修改原因 · {reason}\n\n{visible}")
        } else {
            visible.into_owned()
        };
        panel.addSubview(&reading_text(m, rect(14.0, 52.0, 382.0, 282.0), &text, false).0);
        let sources = popup(
            owner,
            sel!(showHistoricalSource:),
            rect(14.0, 13.0, 382.0, 29.0),
        );
        sources.addItemWithTitle(&ns(&if self.historical_sources.is_empty() {
            "这个版本没有原文引用".into()
        } else {
            format!("查看该版本原文 · {}", self.historical_sources.len())
        }));
        for (index, (title, _)) in self.historical_sources.iter().enumerate() {
            sources.addItemWithTitle(&ns(&format!("{}  {title}", index + 1)));
        }
        sources.setEnabled(!self.historical_sources.is_empty());
        panel.addSubview(&sources);
        let content = NSViewController::new(m);
        content.setView(&panel);
        let popover = NSPopover::new(m);
        popover.setContentViewController(Some(&content));
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(NSSize::new(410.0, height));
        popover.showRelativeToRect_ofView_preferredEdge(
            self.board_title.bounds(),
            &self.board_title,
            NSRectEdge::MinX,
        );
        *owner.ivars().navigation.borrow_mut() = Some(popover);
        Ok(())
    }

    fn reload_books(&mut self) -> Result<()> {
        self.books = self.store.books()?;
        let empty = self.books.is_empty();
        self.shelf_empty_title.setStringValue(&ns(if empty {
            "把书带进问间"
        } else {
            "从左侧选择一本书"
        }));
        self.shelf_empty_caption.setHidden(!empty);
        self.shelf_empty_import.setHidden(!empty);
        self.records_button.setEnabled(!self.books.is_empty());
        if let Some(book) = &mut self.current
            && let Some(updated) = self.books.iter().find(|updated| updated.id == book.id)
        {
            book.title.clone_from(&updated.title);
            book.author.clone_from(&updated.author);
            book.folder = updated.folder;
            book.finished = updated.finished;
            Self::display_reading_title(&self.board_book, &self.books_menu, &book.title);
        }
        if let Some(book) = &mut self.compare.book
            && let Some(updated) = self.books.iter().find(|updated| updated.id == book.id)
        {
            book.title.clone_from(&updated.title);
        }
        self.books_menu.removeAllItems();
        self.books_menu
            .addItemWithTitle(&ns(if self.books.is_empty() {
                "书库为空"
            } else {
                "选择一本书"
            }));
        let mut counts = HashMap::new();
        for book in &self.books {
            *counts.entry(book.title.as_str()).or_insert(0) += 1;
        }
        for (index, book) in self.books.iter().enumerate() {
            let title = if counts[book.title.as_str()] > 1 {
                format!("{} · {}", book.title, index + 1)
            } else {
                book.title.clone()
            };
            self.books_menu.addItemWithTitle(&ns(&title));
        }
        self.select_current();
        self.reload_comparison_books();
        if let Some(shelf) = &mut self.shelf {
            shelf.reload(&self.books, self.store.book_folders()?);
        }
        Ok(())
    }

    fn refresh_archived_material(&mut self, owner: &Controller) -> Result<()> {
        self.reload_books()?;
        if self.compare.attached() {
            self.set_comparison_visible(false)?;
        }
        if let Some(old) = self.current.take() {
            if let Some(book) = self.books.iter().find(|book| book.id == old.id).cloned() {
                self.open_book(book, owner.mtm())?;
            } else {
                self.scan.close_book();
                self.overlays.clear();
                self.document = None;
                self.epub = None;
                unsafe { self.reader.setDocument(None) };
                self.reader.setHidden(true);
                self.epub_view.clear();
                self.empty.setHidden(false);
                self.empty_reader_header.setHidden(false);
                self.editor.setEditable(false);
            }
        }
        self.refresh_shelf_rail(owner)?;
        if let Some(questions) = &mut self.questions {
            questions.close_editor(&self.store)?;
            questions.reload(owner, &self.store)?;
        }
        self.reload_board_menu()?;
        self.refresh_writing_notes(owner)?;
        self.reading_records_changed();
        Ok(())
    }

    fn show_reading_records(&mut self, owner: &Controller) -> Result<()> {
        let book = if self.compare_active {
            self.compare.book.as_ref()
        } else {
            None
        }
        .or(self.current.as_ref())
        .or(self.books.first())
        .ok_or("请先导入一本书。")?;
        let view = self
            .reading_records
            .get_or_insert_with(|| reading_records_view::View::new(owner));
        view.activate(&self.books, &book.id, &self.store, &self.root)?;
        view.show();
        Ok(())
    }

    fn show_board_lookup(
        &mut self,
        owner: &Controller,
        anchor: &NSView,
        mode: crate::board_lookup::Mode,
    ) -> Result<()> {
        self.collect_flags(owner);
        self.flush_draft()?;
        self.close_board_lookup();
        self.close_preview();
        let book = self.current.as_ref().ok_or("请先打开一本书。")?.id.clone();
        let note = crate::reading_boards::active(&self.store.db, &book)?;
        let offset = NSTextInputClient::selectedRange(self.editor.as_super()).location;
        let mut view = crate::board_lookup::View::new(
            owner,
            mode,
            book,
            note,
            (offset, self.editor.edit_generation()),
        );
        view.reload(owner, &self.store, false)?;
        view.show(anchor);
        self.board_lookup = Some(view);
        Ok(())
    }

    fn reload_board_lookup(&mut self, owner: &Controller, more: bool) -> Result<()> {
        if let Some(view) = &mut self.board_lookup {
            view.reload(owner, &self.store, more)?;
        }
        Ok(())
    }

    fn close_board_lookup(&mut self) {
        if let Some(view) = self.board_lookup.take() {
            view.popover.close();
        }
    }

    fn choose_board_lookup(&mut self, owner: &Controller, tag: isize) -> Result<()> {
        use crate::board_lookup::Mode;
        let Some(view) = self.board_lookup.as_ref() else {
            return Ok(());
        };
        let Some((mode, id)) = view.entry(tag) else {
            return Ok(());
        };
        let (offset, revision) = view.position;
        let book = view.book.clone();
        let valid = self
            .current
            .as_ref()
            .is_some_and(|current| current.id == book)
            && crate::reading_boards::active(&self.store.db, &book)? == view.note;
        if !valid || (matches!(mode, Mode::Excerpts) && revision != self.editor.edit_generation()) {
            return Err("写作位置已经改变，请回到当前笔记重新选择摘录。".into());
        }
        match mode {
            Mode::Notes => {
                self.close_board_lookup();
                self.collect_flags(owner);
                self.switch_reading_board(owner.mtm(), id)?;
                self.reader_host().makeFirstResponder(Some(&self.editor));
            }
            Mode::Excerpts => {
                let mark = self
                    .store
                    .reading_mark(id.ok_or("未选中摘录。")?)?
                    .ok_or("找不到这条摘录。")?;
                self.insert_existing_excerpt(&book, &mark, offset)?;
                self.close_board_lookup();
                self.reader_host().makeFirstResponder(Some(&self.editor));
            }
        }
        Ok(())
    }

    fn update_board_footer(&self) -> Result<()> {
        if let Some(book) = &self.current {
            let note = crate::reading_boards::active(&self.store.db, &book.id)?;
            let topics = self.store.reading_note_topics(&book.id, note)?;
            let questions = self.store.reading_note_questions(&book.id, note)?;
            let topic_title = if topics.is_empty() {
                "▸ 主题 +".into()
            } else {
                format!("▸ 主题 · {}", topics.len())
            };
            let question_title = if questions.is_empty() {
                "▸ 关联问题".into()
            } else {
                format!("▸ 关联问题 · {}", questions.len())
            };
            self.board_topics.setTitle(&ns(&topic_title));
            self.board_topics.setToolTip(Some(&ns(&topics.join("、"))));
            self.board_questions.setTitle(&ns(&question_title));
        }
        Ok(())
    }

    fn display_reading_title(label: &NSTextField, menu: &NSPopUpButton, title: &str) {
        let full = ns(&format!("《{title}》"));
        label.setStringValue(&full);
        label.setToolTip(Some(&full));
        menu.setToolTip(Some(&full));
    }

    fn reload_board_menu(&self) -> Result<()> {
        self.board_menu.removeAllItems();
        self.board_delete
            .setHidden(self.current.is_none() || !crate::plugins::enabled(&self.root));
        let Some(book) = &self.current else {
            self.board_title.setStringValue(&ns(""));
            self.board_title.setEditable(false);
            self.board_menu.addItemWithTitle(&ns("本书笔记"));
            self.board_menu.setEnabled(false);
            return Ok(());
        };
        let active = crate::reading_boards::active(&self.store.db, &book.id)?;
        let mut choices = self.store.reading_boards(&book.id)?;
        if choices.len() > 1
            && active.is_some()
            && choices[0].title.is_empty()
            && self.store.default_board(&book.id)?.body.is_empty()
        {
            choices.remove(0);
        }
        let mut active_index = 0;
        self.board_menu
            .addItemWithTitle(&ns(&format!("本书笔记 · {} 篇", choices.len())));
        for (index, choice) in choices.iter().enumerate() {
            let label = if choice.title.is_empty() {
                if choice.id.is_none() {
                    "随读笔记"
                } else {
                    "未命名笔记"
                }
            } else {
                &choice.title
            };
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    self.board_menu.mtm().alloc(),
                    &ns(label),
                    None,
                    &ns(""),
                )
            };
            item.setTag(choice.id.unwrap_or(0) as isize);
            if let Some(menu) = self.board_menu.menu() {
                menu.addItem(&item);
            }
            if choice.id == active {
                active_index = index as isize;
                self.board_title.setStringValue(&ns(&choice.title));
            }
        }
        if active_index >= 0
            && let Some(selected) = self.board_menu.itemAtIndex(active_index + 1)
        {
            selected.setState(NSControlStateValueOn);
        }
        self.board_menu.selectItemAtIndex(0);
        self.board_menu.setEnabled(true);
        self.board_title.setEditable(true);
        self.update_board_footer()
    }

    fn switch_reading_board(&mut self, mtm: MainThreadMarker, id: Option<i64>) -> Result<()> {
        if NSTextInputClient::hasMarkedText(self.editor.as_super()) {
            return Err("请先完成当前选词。".into());
        }
        self.flush_draft()?;
        let book = self.current.as_ref().ok_or("请先打开一本书。")?;
        if crate::reading_boards::active(&self.store.db, &book.id)? == id {
            return Ok(());
        }
        self.remember_board_position();
        self.load_reading_board(mtm, id)
    }

    fn load_reading_board(&mut self, mtm: MainThreadMarker, id: Option<i64>) -> Result<()> {
        let book = self.current.as_ref().ok_or("请先打开一本书。")?;
        let board = match id {
            Some(id) => {
                let (owner, _, board) = crate::reading_boards::read(&self.store.db, id)?;
                if owner != book.id {
                    return Err("这篇笔记不属于当前书目。".into());
                }
                board
            }
            None => self.store.default_board(&book.id)?,
        };
        let (text, _) = board::decode(&board.body, &NSFont::systemFontOfSize(16.0), mtm)?;
        self.store.select_reading_board(&book.id, id)?;
        self.end_inline_selection();
        self.close_board_lookup();
        self.close_preview();
        self.editor.setAllowsUndo(false);
        self.editor.storage().setAttributedString(&text);
        self.editor.setAllowsUndo(true);
        self.restore_board_caret(id);
        self.reload_board_menu()?;
        self.message(if board.is_draft {
            "已恢复草稿"
        } else {
            ""
        });
        Ok(())
    }

    fn archive_board_note(
        &mut self,
        owner: &Controller,
        book: &str,
        id: Option<i64>,
    ) -> Result<()> {
        let on_reader = self
            .current
            .as_ref()
            .is_some_and(|current| current.id == book)
            && crate::reading_boards::active(&self.store.db, book)? == id;
        let on_writing = self
            .articles
            .as_ref()
            .and_then(|view| view.notes.source())
            .is_some_and(|target| target == writing_notes::Target::Note(book.to_owned(), id));
        if on_reader {
            self.flush_draft()?;
        }
        if on_writing && let Some(view) = &mut self.articles {
            view.notes.flush(&mut self.store)?;
        }
        crate::plugin_archive::archive_board(&self.store, book, id)?;
        if on_reader {
            let next = self
                .store
                .reading_boards(book)?
                .into_iter()
                .find_map(|board| board.id);
            self.load_reading_board(owner.mtm(), next)?;
        } else if self
            .current
            .as_ref()
            .is_some_and(|current| current.id == book)
        {
            self.reload_board_menu()?;
        }
        self.refresh_writing_notes(owner)?;
        self.reading_records_changed();
        Ok(())
    }

    fn delete_annotation(&mut self, owner: &Controller, id: i64) -> Result<()> {
        if !crate::plugins::enabled(&self.root) {
            return Ok(());
        }
        let mark = self.store.reading_mark(id)?.ok_or("找不到这条阅读记录。")?;
        if !crate::plugins::confirm_delete(
            owner.mtm(),
            &mark.anchor.quote,
            "该条高亮或批注及其原文位置可恢复。",
        ) {
            return Ok(());
        }
        self.collect_flags(owner);
        self.flush_process_draft()?;
        crate::plugin_archive::change(
            &self.store,
            crate::plugin_archive::Kind::Annotation,
            &id.to_string(),
            true,
        )?;
        self.close_preview();
        self.hide_selection_actions();
        self.clear_source_selection();
        self.compare.clear_selection();
        self.margin.invalidate();
        self.compare_margin.invalidate();
        if let (Some(session), Some(book)) = (&self.epub, &self.current) {
            self.epub_view.replace_highlights(&self.store.page_highlights(&book.id, session.chapter)?);
        } else if let (Some(document), Some(book)) = (&self.document, &self.current) {
            let viewport = pdf::Viewport::capture(&self.reader);
            let pages = unsafe { self.reader.visiblePages() };
            self.overlays.clear();
            for page in pages.iter() {
                let index = unsafe { document.indexForPage(&page) };
                pdf::refresh_highlights(
                    &self.store,
                    &book.id,
                    document,
                    index,
                    &mut self.overlays,
                )?;
            }
            if let Some(viewport) = viewport {
                viewport.restore();
            }
        }
        if self.compare.attached() {
            self.compare.reload_marks(&self.store)?;
        }
        self.refresh_process_margins(owner)?;
        if let Some(notes) = &self.pinned_notes {
            self.show_pinned_notes(owner, notes.secondary, &[])?;
        }
        self.refresh_writing_notes(owner)?;
        self.reading_records_changed();
        Ok(())
    }

    fn refresh_writing_notes(&mut self, owner: &Controller) -> Result<()> {
        if let Some(view) = &mut self.articles {
            view.notes.refresh_after_archive(owner, &mut self.store)?;
        }
        Ok(())
    }

    fn set_shelf_rail_visible(&mut self, open: bool) {
        if !open {
            self.close_reading_folders();
        }
        let width = if open {
            crate::reading_shelf_rail::Rail::WIDTH
        } else {
            0.0
        };
        let mut frame = self.workspace_split.frame();
        frame.size.width += frame.origin.x - width;
        frame.origin.x = width;
        self.workspace_split.setFrame(frame);
        self.reading_shelf.view.setHidden(!open);
        self.workspace_split.adjustSubviews();
        self.place_board(self.board_width);
        if let Some(page) = self.reader_page() {
            self.layout_pdf_view(page);
        }
    }

    fn toggle_reading_folders(&mut self, owner: &Controller) -> Result<()> {
        self.close_epub_toc();
        if self.reading_folders.is_some() {
            self.close_reading_folders();
            return Ok(());
        }
        let folders = self.store.book_folders()?;
        let drawer = self
            .reading_shelf
            .folder_drawer(owner, &self.books, &folders);
        crate::reader_controls::shadow(&drawer);
        self.reader_workspace.addSubview(&drawer);
        self.reading_folders = Some(ReadingFolders {
            ideal_height: drawer.frame().size.height,
            view: drawer,
        });
        self.reading_shelf.set_folder_drawer_open(true);
        self.place_reading_folders();
        Ok(())
    }

    fn place_reading_folders(&self) {
        let Some(drawer) = &self.reading_folders else {
            return;
        };
        let anchor = self
            .reading_shelf
            .folder_anchor(Some(&self.reader_workspace));
        let height = drawer.ideal_height.min((anchor.origin.y - 13.0).max(96.0));
        let frame = rect(
            anchor.origin.x,
            (anchor.origin.y - height - 5.0).max(8.0),
            drawer.view.frame().size.width,
            height,
        );
        if frame != drawer.view.frame() {
            drawer.view.setFrame(frame);
        }
    }

    fn close_reading_folders(&mut self) {
        if let Some(drawer) = self.reading_folders.take() {
            drawer.view.removeFromSuperview();
            self.reading_shelf.set_folder_drawer_open(false);
        }
    }

    fn refresh_shelf_rail(&mut self, owner: &Controller) -> Result<()> {
        let (_, _, query) = self.reading_shelf.filter();
        let text = query.trim().to_lowercase();
        self.shelf_lookup.take();
        if !text.is_empty() {
            self.shelf_lookup = Some(shelf_lookup::Job::start(&self.root, text)?);
            return Ok(());
        }
        self.apply_shelf_matches(owner, &[])
    }

    fn poll_shelf_matches(&mut self, owner: &Controller) -> Result<()> {
        let Some(job) = &self.shelf_lookup else { return Ok(()) };
        let Some(found) = job.poll() else { return Ok(()) };
        let current = self.reading_shelf.filter().2.trim().to_lowercase() == job.text;
        self.shelf_lookup = None;
        if current { self.apply_shelf_matches(owner, &found?)?; }
        Ok(())
    }

    fn apply_shelf_matches(&mut self, owner: &Controller, found: &[String]) -> Result<()> {
        self.reading_shelf.reload(
            owner, &self.books, &self.store.book_folders()?,
            self.current.as_ref().map(|book| book.id.as_str()), found,
        );
        Ok(())
    }

    fn show_shelf(&mut self, owner: &Controller) -> Result<()> {
        let folders = self.store.book_folders()?;
        let shelf = self.shelf.get_or_insert_with(|| Shelf::new(owner));
        shelf.reload(&self.books, folders);
        shelf.importing(self.import_job.is_some());
        shelf.show();
        self.close_zotero();
        Ok(())
    }

    fn present_zotero(&mut self, owner: &Controller) -> Result<()> {
        if self.reader_visible() {
            self.finish_reading(owner)?;
        }
        let questions = self.questions.get_or_insert_with(|| Questions::new(owner));
        questions.close_settings();
        questions.close_zotero_consent();
        questions.close_history();
        questions.show(owner, &self.store)?;
        questions.close_editor(&self.store)?;
        let view = self
            .zotero
            .get_or_insert_with(|| zotero_view::View::new(owner, crate::zotero::Client::default()));
        let host = questions.window.contentView().ok_or("找不到主界面。")?;
        if self.zotero_overlay.is_none() {
            self.zotero_overlay = Some(crate::workspace_overlay::Overlay::workspace(
                owner.mtm(),
                &host,
                &view.content,
            ));
        }
        if let Some(overlay) = &self.zotero_overlay {
            overlay.setHidden(false);
        }
        questions.window.makeKeyAndOrderFront(None);
        view.refresh_reading_status(owner, &self.store)?;
        view.fetch(true, 0)?;
        if let Some(shelf) = &self.shelf {
            shelf.window.orderOut(None);
        }
        Ok(())
    }

    fn close_zotero(&self) {
        if let Some(overlay) = &self.zotero_overlay {
            if let Some(questions) = &self.questions {
                questions.window.makeFirstResponder(None);
            }
            overlay.setHidden(true);
        }
    }

    fn poll_zotero(&mut self, owner: &Controller) -> Result<()> {
        let Some(view) = &mut self.zotero else {
            return Ok(());
        };
        let Some(imported) = view.poll(owner) else {
            return Ok(());
        };
        let front = self.zotero_visible();
        if front {
            self.close_zotero();
        }
        let caption = zotero_view::import_message(&imported);
        self.reload_books()?;
        if front {
            self.open_library_book(owner, &imported.id)?;
        }
        if self
            .current
            .as_ref()
            .is_some_and(|book| book.id == imported.id)
        {
            self.overlays.clear();
            self.update_page()?;
            self.reading_records_changed();
        }
        self.message(&caption);
        Ok(())
    }

    fn select_current(&self) {
        let index = self
            .current
            .as_ref()
            .and_then(|book| self.books.iter().position(|b| b.id == book.id));
        self.books_menu
            .selectItemAtIndex(index.map_or(0, |index| index as isize + 1));
        self.books_menu
            .setToolTip(self.current.as_ref().map(|book| ns(&book.title)).as_deref());
    }

    fn reload_comparison_books(&mut self) {
        self.compare.reload_books(
            &self.books,
            self.current.as_ref().map(|book| book.id.as_str()),
        );
    }

    fn toggle_comparison(&mut self) -> Result<()> {
        self.set_comparison_visible(!self.compare.attached())
    }

    fn set_board_visible(&mut self, visible: bool) -> Result<()> {
        if visible == !self.board_panel.isHidden() {
            return Ok(());
        }
        if !visible && NSTextInputClient::hasMarkedText(self.editor.as_super()) {
            return Err("请先完成当前选词。".into());
        }
        let primary_offset = self.epub.as_ref().map(|_| self.epub_view.scroll_offset());
        let primary_page = self.reader_page();
        let comparison_offset = self
            .compare
            .book
            .as_ref()
            .filter(|book| book.format == BookFormat::Epub)
            .map(|_| self.compare.epub.scroll_offset());
        let comparison_page = self.compare.pdf_page();
        if !visible {
            self.flush_draft()?;
            self.close_preview();
            self.remember_board_position();
            self.board_width = self.board_panel.frame().size.width.max(280.0);
        }
        self.board_panel.setHidden(!visible);
        self.workspace_split.adjustSubviews();
        self.workspace_split.setNeedsDisplay(true);
        if visible {
            self.place_board(self.board_width);
        } else if let Some(reading) = self.workspace_split.arrangedSubviews().firstObject() {
            reading.setFrame(self.workspace_split.bounds());
        }
        self.reader_workspace.layoutSubtreeIfNeeded();
        self.epub_view.set_writing(visible);
        self.sync_board_button();
        if let Some(page) = primary_page {
            self.layout_pdf_view(page);
        }
        if let Some(offset) = primary_offset {
            self.layout_epub_body();
            self.epub_view.scroll_to(offset);
            self.update_epub_page_field();
        } else if let Some(page) = primary_page
            && self.reader_page() != Some(page)
        {
            self.go_to_page(page)?;
        }
        if let Some(offset) = comparison_offset {
            self.compare.epub.scroll_to(offset);
        } else if let Some(page) = comparison_page
            && self.compare.pdf_page() != Some(page)
        {
            self.compare.go_to_pdf_page(page)?;
        }
        Ok(())
    }

    fn sync_board_button(&self) {
        self.board_button.setState(if self.board_panel.isHidden() {
            NSControlStateValueOff
        } else {
            NSControlStateValueOn
        });
    }

    fn place_board(&self, width: f64) {
        if !self.board_panel.isHidden() {
            let span = self.workspace_split.bounds().size.width;
            let (left_limit, right_limit) = crate::reader_header::reader_split_limits(span);
            let divider = (span - width - self.workspace_split.dividerThickness())
                .clamp(left_limit, right_limit);
            self.workspace_split
                .setPosition_ofDividerAtIndex(divider, 0);
        }
    }

    fn layout_pdf_view(&mut self, index: usize) {
        use crate::reader_header::PdfLayout;
        let pane = self.primary_pane.bounds().size;
        let width = (pane.width - 80.0 - self.process_margin_reserved(false)).max(1.0);
        let focus = self.focus_shelf.is_some();
        let footer = if focus { 32.0 } else { 0.0 };
        let height = (pane.height - footer - if focus { 18.0 } else { 35.0 }).max(1.0);
        let Some(document) = &self.document else {
            return;
        };
        let count = unsafe { document.pageCount() };
        let layout = match self.pdf_layout_choice {
            Some(PdfLayout::Facing) if count < 2 => PdfLayout::Single,
            Some(layout) => layout,
            None if count > 1 && width >= 700.0 && !self.compare.attached() => PdfLayout::Facing,
            None => PdfLayout::Single,
        };
        let facing = layout == PdfLayout::Facing;
        let mode_changed = unsafe { self.reader.displayMode() != layout.mode() };
        if mode_changed {
            self.facing_scan_pair = None;
            self.facing_scan_next = None;
            self.display_mode.select(layout);
            unsafe {
                self.reader.setDisplayMode(layout.mode());
                self.reader.setPageBreakMargins(NSEdgeInsets {
                    top: 0.0,
                    left: if facing { 5.0 } else { 0.0 },
                    bottom: 14.0,
                    right: if facing { 5.0 } else { 0.0 },
                });
            }
        }
        let mut view_height = height;
        if self.pdf_zoom_mode != PdfZoomMode::Custom && width > 120.0 {
            let first = if facing { index & !1 } else { index };
            let last = if facing {
                (first + 1).min(count - 1)
            } else {
                first
            };
            let (paper_width, paper_height) = (first..=last)
                .filter_map(|page| unsafe { document.pageAtIndex(page) })
                .map(|page| unsafe {
                    let crop = page.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox);
                    let drawn = self.reader.convertRect_fromPage(crop, &page).size;
                    let zoom = self.reader.scaleFactor();
                    (drawn.width / zoom, drawn.height / zoom)
                })
                .fold((0.0, 0.0_f64), |(width, height), (w, h)| {
                    (width + w, height.max(h))
                });
            if paper_width.is_finite() && paper_width > 0.0 {
                // PDFKit adds a gap between the two page surfaces.
                let inset = if facing { 22.0 } else { 2.0 };
                let width_scale = (width - inset) / paper_width;
                let scale = if self.pdf_zoom_mode == PdfZoomMode::Page
                    && paper_height.is_finite()
                    && paper_height > 0.0
                {
                    width_scale.min((height - 2.0) / paper_height)
                } else {
                    width_scale
                }
                .clamp(0.10, 6.0);
                unsafe {
                    if layout == PdfLayout::Single && paper_height.is_finite() {
                        view_height = height.min((paper_height * scale + 2.0).max(1.0));
                    }
                    if (self.reader.scaleFactor() - scale).abs() >= 0.01 {
                        self.reader.setAutoScales(false);
                        self.reader.setScaleFactor(scale);
                    }
                }
            }
        }
        let frame = rect(37.0, height - view_height + footer, width, view_height);
        if focus {
            self.focus_page.setFrame(rect(frame.origin.x, 7., width, 18.));
            self.focus_number(index);
        }
        self.focus_page.setHidden(!focus);
        if self.reader.frame() != frame {
            self.reader.setFrame(frame);
        }
        if mode_changed && let Some(page) = unsafe { document.pageAtIndex(index) } {
            unsafe { self.reader.goToPage(&page) };
            self.page_due = Some(Instant::now());
        }
        if let Some(item) = self.pdf_zoom_menu.itemAtIndex(2) {
            let label = ns(&format!(
                "{:.0}%",
                unsafe { self.reader.scaleFactor() } * 100.0
            ));
            if *item.title() != *label {
                item.setTitle(&label);
            }
        }
    }

    fn zoom_pdf(&mut self, step: isize) -> Result<()> {
        let Some(page) = self.reader_page() else {
            return Ok(());
        };
        if step == 0 {
            return self.set_pdf_zoom_mode(PdfZoomMode::Width);
        }
        let position = unsafe { self.reader.currentDestination() };
        unsafe {
            match step {
                -1 if self.reader.canZoomOut() => self.reader.zoomOut(None),
                1 if self.reader.canZoomIn() => self.reader.zoomIn(None),
                _ => return Ok(()),
            }
        }
        self.apply_pdf_zoom_mode(page, PdfZoomMode::Custom)?;
        if let Some(position) = position {
            unsafe { self.reader.goToDestination(&position); }
        }
        Ok(())
    }

    fn set_pdf_zoom_mode(&mut self, mode: PdfZoomMode) -> Result<()> {
        if let Some(page) = self.reader_page() {
            let position = unsafe { self.reader.currentDestination() };
            self.apply_pdf_zoom_mode(page, mode)?;
            if let Some(position) = position {
                unsafe { self.reader.goToDestination(&position); }
            }
        }
        Ok(())
    }

    fn apply_pdf_zoom_mode(&mut self, page: usize, mode: PdfZoomMode) -> Result<()> {
        self.pdf_zoom_mode = mode;
        self.pdf_zoom_menu.selectItemAtIndex(match mode {
            PdfZoomMode::Width => 0,
            PdfZoomMode::Page => 1,
            PdfZoomMode::Custom => 2,
        });
        self.layout_pdf_view(page);
        if self.reader_page() != Some(page) {
            self.go_to_page(page)?;
        }
        Ok(())
    }

    fn set_comparison_visible(&mut self, visible: bool) -> Result<()> {
        if !visible {
            if !self.follow_process_notes
                && self
                    .pinned_notes
                    .as_ref()
                    .is_some_and(|notes| notes.secondary)
            {
                self.close_pinned_notes();
            }
            self.paired_placements.clear();
        }
        if visible == self.compare.attached() {
            return Ok(());
        }
        let current = self.current.as_ref().ok_or("请先打开一本书。")?;
        let primary_offset = self.epub.as_ref().map(|_| self.epub_view.scroll_offset());
        let primary_page = self.reader_page();
        if visible {
            self.single_divider = Some(if self.board_panel.isHidden() {
                self.board_width
            } else {
                self.board_panel.frame().size.width
            });
            self.reading_split.addArrangedSubview(&self.compare.view);
            self.place_board(305.0);
            self.reading_split
                .setPosition_ofDividerAtIndex(self.reading_split.bounds().size.width / 2.0, 0);
            self.compare.reload_books(&self.books, Some(&current.id));
            self.reader_header.set_comparing(true);
        } else {
            self.compare.persist(&self.store)?;
            if self.search_panel.as_ref().is_some_and(|panel| {
                self.compare
                    .book
                    .as_ref()
                    .is_some_and(|book| book.id == panel.book.id)
            }) {
                self.close_search();
            }
            self.compare.clear();
            self.reading_split.removeArrangedSubview(&self.compare.view);
            self.compare.view.removeFromSuperview();
            self.reading_split.adjustSubviews();
            if let Some(width) = self.single_divider.take() {
                self.board_width = width;
                self.place_board(width);
            }
            self.compare_active = false;
            self.reader_header.set_comparing(false);
            self.reading_records_changed();
        }
        if let Some(offset) = primary_offset {
            self.epub_view.scroll_to(offset);
        } else if let Some(page) = primary_page
            && self.reader_page() != Some(page)
        {
            self.go_to_page(page)?;
        }
        Ok(())
    }

    fn open_comparison(&mut self, id: &str) -> Result<()> {
        if self.current.as_ref().is_some_and(|book| book.id == id) {
            return Ok(());
        }
        let book = self
            .books
            .iter()
            .find(|book| book.id == id)
            .ok_or("原文书籍不在资料库中。")?
            .clone();
        if self.search_panel.as_ref().is_some_and(|panel| {
            panel.book.id != id
                && self
                    .compare
                    .book
                    .as_ref()
                    .is_some_and(|old| old.id == panel.book.id)
        }) {
            self.close_search();
        }
        self.set_comparison_visible(true)?;
        if !self.follow_process_notes
            && self
                .pinned_notes
                .as_ref()
                .is_some_and(|notes| notes.secondary && notes.book != id)
        {
            self.close_pinned_notes();
        }
        self.compare.open(book, &self.store)?;
        self.compare.refresh(&self.store, !self.scan.busy())?;
        self.reading_records_changed();
        Ok(())
    }

    fn swap_comparison(&mut self, mtm: MainThreadMarker) -> Result<()> {
        let previous = self.current.as_ref().ok_or("还没有打开主书。")?.id.clone();
        let comparison = self
            .compare
            .book
            .as_ref()
            .ok_or("请先打开对照书。")?
            .clone();
        self.open_book(comparison, mtm)?;
        self.select_current();
        self.open_comparison(&previous)
    }

    fn start_import(
        &mut self,
        path: PathBuf,
        folder: Option<i64>,
        mtm: MainThreadMarker,
    ) -> Result<()> {
        if self.import_job.is_some() {
            return Err("已有一本书正在导入。".into());
        }
        let format = BookFormat::from_path(&path).ok_or("请选择 PDF 或 EPUB 文件。")?;
        if format == BookFormat::Pdf {
            pdf::open(&path, mtm)?;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let root = self.root.clone();
        std::thread::spawn(move || {
            let result = Store::open(&root).and_then(|store| store.import_book_in(&path, folder));
            let _ = tx.send(result);
        });
        self.import_job = Some(rx);
        if let Some(shelf) = &self.shelf {
            shelf.importing(true);
        }
        self.message("正在导入书籍…");
        Ok(())
    }

    fn poll_import(&mut self, owner: &Controller) -> Result<()> {
        let Some(job) = self.import_job.as_ref() else {
            return Ok(());
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => Err("书籍导入中断，请重试。".into()),
        };
        self.import_job = None;
        if let Some(shelf) = &self.shelf {
            shelf.importing(false);
            if let Err(error) = &result {
                shelf.message(&error.to_string());
            }
        }
        let id = result?;
        self.reload_books()?;
        let book = self
            .books
            .iter()
            .find(|b| b.id == id)
            .cloned()
            .ok_or("找不到刚导入的书。")?;
        self.open_book(book, owner.mtm())?;
        if self.reader_visible() {
            self.refresh_shelf_rail(owner)?;
        }
        self.present_reader(owner)?;
        self.select_current();
        Ok(())
    }

    fn start_backup(&mut self, owner: &Controller, destination: PathBuf) -> Result<()> {
        if self.backup_job.is_some() {
            return Err("已有一份备份正在导出。".into());
        }
        self.flush_library(owner)?;
        let (tx, rx) = mpsc::sync_channel(1);
        let root = self.root.clone();
        std::thread::spawn(move || {
            let _ = tx.send(backup::export(&root, &destination));
        });
        self.backup_job = Some(rx);
        self.message("正在导出本地备份…");
        Ok(())
    }

    fn start_recovery(
        &mut self,
        owner: &Controller,
        source: PathBuf,
        destination: PathBuf,
    ) -> Result<()> {
        self.check_recovery_target(&destination)?;
        self.recovery
            .get_or_insert_with(|| Recovery::new(owner))
            .start(source, destination)
    }

    fn check_recovery_target(&self, destination: &Path) -> Result<()> {
        let parent = destination
            .parent()
            .ok_or("请选择恢复位置。")?
            .canonicalize()?;
        if parent.starts_with(self.root.canonicalize()?) {
            return Err("请选择当前资料库之外的新文件夹。".into());
        }
        Ok(())
    }

    fn open_library(&mut self, owner: &Controller, path: &Path) -> Result<()> {
        let path = backup::profile_path(path)?;
        self.collect_flags(owner);
        self.flush_library(owner)?;
        if path == self.root.canonicalize()? {
            self.present_reader(owner)
        } else {
            recovery_view::launch(&path)
        }
    }

    fn flush_library(&mut self, owner: &Controller) -> Result<()> {
        self.flush_draft()?;
        self.flush_question_draft()?;
        self.flush_cards(owner)?;
        self.flush_articles()?;
        self.flush_process_draft()?;
        self.flush_connection_draft()?;
        self.persist_position()?;
        self.compare.persist(&self.store)
    }

    fn start_cloud_sync(
        &mut self,
        owner: &Controller,
        request: crate::native_sync::Request,
    ) -> Result<()> {
        use crate::native_sync::Action;
        if self.cloud_sync_job.is_some() {
            return Err("坚果云传输仍在进行。".into());
        }
        let status = match request.action {
            Action::Check => "正在检查坚果云连接…",
            Action::Push => {
                self.collect_flags(owner);
                self.flush_library(owner)?;
                self.sync_generation = Some(crate::sync_schedule::Generation::read(&self.store)?);
                "正在上传本机资料…"
            }
            Action::Review => "正在读取云端版本…",
            Action::Pull(_) | Action::PullVersion(_, _) => "正在下载云端资料…",
        };
        match crate::native_sync::start(self.root.clone(), request) {
            Ok(job) => self.cloud_sync_job = Some(job),
            Err(error) => {
                self.sync_generation = None;
                return Err(error);
            }
        }
        self.cloud_sync_status = status.into();
        self.message(status);
        Ok(())
    }

    fn poll_sync_schedule(&mut self, owner: &Controller) {
        use crate::native_sync::{self, Action};
        use crate::sync_schedule::Generation;
        if owner.ivars().smoke.borrow().is_some()
            || self.cloud_sync_job.is_some()
            || !self.sync_schedule.due(Instant::now())
        {
            return;
        }
        let result = (|| -> Result<()> {
            self.collect_flags(owner);
            self.flush_library(owner)?;
            let generation = Generation::read(&self.store)?;
            if self.sync_schedule.changed(generation) {
                self.cloud_sync_job = Some(native_sync::start_saved(self.root.clone(), Action::Push)?);
                self.sync_generation = Some(generation);
                self.sync_in_background = true;
                self.cloud_sync_status = "正在自动上传本机资料…".into();
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.cloud_sync_status = error.to_string();
        }
    }

    fn poll_cloud_sync(&mut self, owner: &Controller) {
        let Some(job) = &self.cloud_sync_job else {
            return;
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("坚果云传输已中断。本机资料已保留。".into())
            }
        };
        self.cloud_sync_job = None;
        if let Some(generation) = self.sync_generation.take() {
            if result.as_ref().is_ok_and(|report| report.uploaded) {
                let _ = crate::local_ui::save(&self.root, "upload", &crate::store::clock_ms());
            }
            self.sync_schedule.finished(generation, result.as_ref().map(|_| ()).map_err(String::as_str));
        } else if let Err(error) = &result {
            self.sync_schedule.note_throttling(error);
        }
        if std::mem::take(&mut self.sync_in_background) {
            self.cloud_sync_status = match result {
                Ok(report) => report.message,
                Err(error) => format!("自动同步暂缓 · {error}"),
            };
        } else {
            self.report_cloud_sync(owner, result);
        }
    }

    fn choose_cloud_version(&mut self, owner: &Controller, versions: Vec<crate::native_sync::CloudVersion>) {
        if versions.is_empty() {
            self.update_alert(owner, "尚无云端资料", "上传资料后，可以在这里查看版本。");
            return;
        }
        let alert = NSAlert::new(owner.mtm());
        alert.setMessageText(&ns("查看云端版本"));
        alert.setInformativeText(&ns("选择要核对的一份版本，下载到新的本机目录。"));
        let choices = NSPopUpButton::initWithFrame_pullsDown(owner.mtm().alloc(),
            rect(0.0, 0.0, 300.0, 27.0), false);
        for version in &versions {
            let base = if version.matches_local_base { " · 本机上次同步的版本" } else { "" };
            choices.addItemWithTitle(&ns(&format!("{} · {} 本书{base}", &version.id[..12], version.books)));
        }
        alert.setAccessoryView(Some(&choices));
        alert.addButtonWithTitle(&ns("下载副本…"));
        alert.addButtonWithTitle(&ns("取消"));
        if alert.runModal() != NSAlertFirstButtonReturn { return; }
        let Some(version) = versions.get(choices.indexOfSelectedItem() as usize) else { return; };
        let panel = NSSavePanel::savePanel(owner.mtm());
        panel.setNameFieldStringValue(&ns("问间云端资料副本"));
        if panel.runModal() != NSModalResponseOK { return; }
        let Some(path) = panel.URL().and_then(|url| url.path()) else { return; };
        let destination = PathBuf::from(path.to_string());
        let result = self.check_recovery_target(&destination).and_then(|()| {
            crate::native_sync::start_saved(self.root.clone(),
                crate::native_sync::Action::PullVersion(destination, version.id.clone()))
        });
        match result {
            Ok(job) => {
                self.cloud_sync_job = Some(job);
                self.cloud_sync_status = "正在下载云端版本…".into();
            }
            Err(error) => self.report_cloud_sync(owner, Err(error.to_string())),
        }
    }

    fn report_cloud_sync(
        &mut self,
        owner: &Controller,
        result: std::result::Result<crate::native_sync::Report, String>,
    ) {
        let mut result = result;
        if let Ok(report) = &mut result
            && let Some(versions) = report.versions.take()
        {
            self.cloud_sync_status = report.message.clone();
            self.choose_cloud_version(owner, versions);
            return;
        }
        let window = self
            .questions
            .as_ref()
            .map(|questions| &*questions.window)
            .unwrap_or(self.window.as_super());
        let alert = NSAlert::new(owner.mtm());
        match result {
            Ok(report) => {
                self.cloud_sync_status = report.message;
                alert.setMessageText(&ns(&self.cloud_sync_status));
                if let Some(path) = report.downloaded {
                    alert.setInformativeText(&ns(&format!(
                        "{}\n\n可通过「打开本地资料库」查看此副本。",
                        path.display()
                    )));
                }
            }
            Err(error) => {
                self.cloud_sync_status = error;
                alert.setMessageText(&ns("坚果云同步"));
                alert.setInformativeText(&ns(&self.cloud_sync_status));
            }
        }
        alert.addButtonWithTitle(&ns("好"));
        alert.beginSheetModalForWindow_completionHandler(window, None);
    }

    fn poll_plugin_market(&mut self, owner: &Controller) {
        use crate::plugins::{self, MarketOutcome};
        let Some(job) = &self.plugin_market_job else { return; };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("插件市场请求已中断。".into()),
        };
        self.plugin_market_job = None;
        match result {
            Ok(MarketOutcome::Catalog(entries)) if entries.is_empty() => {
                self.update_alert(owner, "暂未有适用的市场插件", "可以从本机安装外部工具接入包。");
            }
            Ok(MarketOutcome::Catalog(entries)) => {
                let m = owner.mtm();
                let alert = NSAlert::new(m);
                alert.setMessageText(&ns("插件市场"));
                alert.setInformativeText(&ns("选择插件查看作者、权限和打开的网址。"));
                let choices = NSPopUpButton::initWithFrame_pullsDown(m.alloc(),
                    rect(0.0, 0.0, 310.0, 27.0), false);
                for (index, entry) in entries.iter().enumerate() {
                    choices.addItemWithTitle(&ns(&format!("{} · {} · {}", index + 1, entry.name, entry.author)));
                }
                alert.setAccessoryView(Some(&choices));
                alert.addButtonWithTitle(&ns("查看接入包"));
                alert.addButtonWithTitle(&ns("关闭"));
                if alert.runModal() != NSAlertFirstButtonReturn { return; }
                let Some(entry) = entries.into_iter().nth(choices.indexOfSelectedItem() as usize) else { return; };
                match plugins::browse_market(Some(entry)) {
                    Ok(job) => self.plugin_market_job = Some(job),
                    Err(error) => self.update_alert(owner, "无法下载插件", &error.to_string()),
                }
            }
            Ok(MarketOutcome::Preview(bytes, entry)) => {
                let result = plugins::install_market(owner.mtm(), &self.root, &bytes, &entry).and_then(|installed| {
                    if installed {
                        self.reload_board_menu()?;
                        if let Some(view) = &mut self.questions {
                            view.show_preference(owner, &self.store, crate::workspace_settings::Preference::Plugins)?;
                        }
                    }
                    Ok(())
                });
                if let Err(error) = result {
                    self.update_alert(owner, "无法安装插件", &error.to_string());
                }
            }
            Err(error) => self.update_alert(owner, "插件市场暂不可用", &error),
        }
    }

    fn oss_connection_form(&self, owner: &Controller) -> Result<Option<crate::oss_backup::Config>> {
        let saved = crate::oss_backup::load()?;
        let alert = NSAlert::new(owner.mtm());
        alert.setMessageText(&ns("连接阿里云 OSS"));
        alert.setInformativeText(&ns("连接会保存到 macOS 钥匙串。请选择可访问私有 Bucket 的 AccessKey。"));
        let m = owner.mtm();
        let form = NSView::initWithFrame(m.alloc(), rect(0.0, 0.0, 345.0, 126.0));
        let fields = ["地域 ID（例如 cn-hangzhou）", "Bucket 名称", "AccessKey ID"];
        let inputs = std::array::from_fn::<_, 3, _>(|i| {
            let field = NSTextField::initWithFrame(m.alloc(), rect(0.0, 99.0 - i as f64 * 32.0, 345.0, 25.0));
            field.setAccessibilityLabel(Some(&ns(fields[i])));
            field.setPlaceholderString(Some(&ns(fields[i])));
            form.addSubview(&field);
            field
        });
        let [region, bucket, access_id] = inputs;
        if let Some(saved) = &saved {
            region.setStringValue(&ns(&saved.region));
            bucket.setStringValue(&ns(&saved.bucket));
            access_id.setStringValue(&ns(&saved.access_id));
        }
        let secret = NSSecureTextField::initWithFrame(m.alloc(), rect(0.0, 3.0, 345.0, 25.0));
        secret.setAccessibilityLabel(Some(&ns("AccessKey Secret")));
        secret.setPlaceholderString(Some(&ns(if saved.is_some() {
            "AccessKey Secret（留空沿用）"
        } else {
            "AccessKey Secret"
        })));
        form.addSubview(&secret);
        alert.setAccessoryView(Some(&form));
        alert.addButtonWithTitle(&ns("验证并保存"));
        alert.addButtonWithTitle(&ns("取消"));
        if alert.runModal() != NSAlertFirstButtonReturn { return Ok(None); }
        let mut password = secret.stringValue().to_string().trim().to_string();
        secret.setStringValue(&ns(""));
        let access_id = access_id.stringValue().to_string().trim().to_string();
        if password.is_empty()
            && let Some(saved) = saved.filter(|saved| saved.access_id == access_id)
        {
            password = saved.secret;
        }
        Ok(Some(crate::oss_backup::Config {
            region: region.stringValue().to_string().trim().into(),
            bucket: bucket.stringValue().to_string().trim().into(),
            access_id,
            secret: password,
        }))
    }

    fn start_oss_backup(&mut self, owner: &Controller, action: crate::oss_backup::Action) {
        match crate::oss_backup::start(self.root.clone(), action) {
            Ok(job) => self.oss_backup_job = Some(job),
            Err(error) => self.update_alert(owner, "无法启动 OSS 操作", &error.to_string()),
        }
    }

    fn poll_oss_backup(&mut self, owner: &Controller) {
        use crate::oss_backup::Outcome;
        let Some(job) = &self.oss_backup_job else { return; };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("OSS 操作已中断。".into()),
        };
        self.oss_backup_job = None;
        match result {
            Ok(Outcome::Connected) => self.update_alert(owner, "已连接阿里云 OSS", "可以创建备份或查看已有备份。"),
            Ok(Outcome::Saved(books)) => self.update_alert(owner, "OSS 备份已完成", &format!("已备份资料库与 {books} 本书。")),
            Ok(Outcome::Restored(books, path)) => self.update_alert(owner, "OSS 备份已恢复",
                &format!("已恢复 {books} 本书。可通过「打开本地资料库」查看。
{}", path.display())),
            Ok(Outcome::Listed(entries)) => self.choose_oss_backup(owner, entries),
            Err(error) => self.update_alert(owner, "OSS 操作未完成", &error),
        }
    }

    fn choose_oss_backup(&mut self, owner: &Controller, entries: Vec<crate::oss_backup::Entry>) {
        if entries.is_empty() {
            self.update_alert(owner, "OSS 里暂无 Rust 版备份", "可以先用「创建备份」上传一份。");
            return;
        }
        let m = owner.mtm();
        let alert = NSAlert::new(m);
        alert.setMessageText(&ns("从 OSS 恢复备份"));
        alert.setInformativeText(&ns("选择一份备份，恢复到新的本机资料库。列表时间以 UTC 显示。"));
        let choices = NSPopUpButton::initWithFrame_pullsDown(m.alloc(), rect(0.0, 0.0, 290.0, 27.0), false);
        for (index, entry) in entries.iter().enumerate() {
            choices.addItemWithTitle(&ns(&format!("{} · {}", index + 1, entry.label)));
        }
        alert.setAccessoryView(Some(&choices));
        alert.addButtonWithTitle(&ns("恢复…"));
        alert.addButtonWithTitle(&ns("取消"));
        if alert.runModal() != NSAlertFirstButtonReturn { return; }
        let Some(entry) = entries.into_iter().nth(choices.indexOfSelectedItem() as usize) else { return; };
        let panel = NSSavePanel::savePanel(m);
        panel.setNameFieldStringValue(&ns("问间 OSS 资料副本"));
        if panel.runModal() != NSModalResponseOK { return; }
        let Some(path) = panel.URL().and_then(|url| url.path()) else { return; };
        let path = PathBuf::from(path.to_string());
        if let Err(error) = self.check_recovery_target(&path) {
            self.update_alert(owner, "无法恢复 OSS 备份", &error.to_string());
            return;
        }
        self.start_oss_backup(owner, crate::oss_backup::Action::Restore(entry, path));
    }

    fn update_alert(&self, owner: &Controller, title: &str, detail: &str) {
        let alert = NSAlert::new(owner.mtm());
        alert.setMessageText(&ns(title));
        alert.setInformativeText(&ns(detail));
        alert.addButtonWithTitle(&ns("好"));
        let window = self.questions.as_ref().map(|questions| &*questions.window)
            .unwrap_or(self.window.as_super());
        alert.beginSheetModalForWindow_completionHandler(window, None);
    }

    fn poll_update(&mut self, owner: &Controller) {
        use crate::laptop_update::{self, Outcome};
        let Some(job) = &self.update_job else { return; };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("更新任务已中断。".into()),
        };
        self.update_job = None;
        match result {
            Ok(Outcome::Checked(None)) => {
                self.update_alert(owner, "问间已是最新版本", crate::laptop_update::DISPLAY_VERSION);
            }
            Ok(Outcome::Checked(Some(update))) => {
                let alert = NSAlert::new(owner.mtm());
                alert.setMessageText(&ns(&format!("发现问间 {}", update.tag)));
                alert.setInformativeText(&ns("下载后会校验安装包。请在 Finder 中解压，再将新版放入「应用程序」。"));
                alert.addButtonWithTitle(&ns("下载并校验"));
                alert.addButtonWithTitle(&ns("稍后"));
                if alert.runModal() != NSAlertFirstButtonReturn { return; }
                let panel = NSSavePanel::savePanel(owner.mtm());
                panel.setNameFieldStringValue(&ns(&update.file));
                if panel.runModal() != NSModalResponseOK { return; }
                let Some(path) = panel.URL().and_then(|url| url.path()) else { return; };
                match laptop_update::download(update, PathBuf::from(path.to_string())) {
                    Ok(job) => self.update_job = Some(job),
                    Err(error) => self.update_alert(owner, "无法下载更新", &error.to_string()),
                }
            }
            Ok(Outcome::Downloaded(path)) => self.update_alert(owner, "安装包已下载并通过校验",
                &format!("{}

请先退出问间，在 Finder 中解压，再将新版放入「应用程序」。", path.display())),
            Err(error) => self.update_alert(owner, "更新检查或下载未完成", &error),
        }
    }

    fn poll_pdf_export(&mut self) {
        let Some(job) = &self.pdf_export_job else {
            return;
        };
        let message = match job.try_recv() {
            Ok(Ok(0)) => "批注版 PDF 已导出".into(),
            Ok(Ok(count)) => format!("批注版 PDF 已导出，有 {count} 处高亮需要核对位置"),
            Ok(Err(error)) => format!("PDF 导出失败 · {error}"),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => "PDF 导出任务中断".into(),
        };
        self.pdf_export_job = None;
        self.message(&message);
    }

    fn poll_backup(&mut self) -> Result<()> {
        let Some(job) = self.backup_job.as_ref() else {
            return Ok(());
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return Ok(()),
            Err(mpsc::TryRecvError::Disconnected) => Err("备份中断，请重试。".into()),
        };
        self.backup_job = None;
        self.message(&format!("备份已校验，包含 {} 本书。", result?));
        Ok(())
    }

    fn open_book(&mut self, mut book: Book, mtm: MainThreadMarker) -> Result<()> {
        if self.current.as_ref().is_some_and(|b| b.id == book.id) {
            return Ok(());
        }
        if NSTextInputClient::hasMarkedText(self.editor.as_super()) {
            return Err("请先完成当前选词。".into());
        }
        self.flush_draft()?;
        self.persist_position()?;
        self.remember_pdf();
        self.remember_board_position();
        self.compare.persist(&self.store)?;
        self.hide_selection_actions();
        (book.page, book.offset) = self.store.reading_position(&book.id)?;
        let path = self.store.book_path(&book.id, book.format)?;
        let board = self.store.board(&book.id)?;
        let (text, _) = board::decode(&board.body, &NSFont::systemFontOfSize(16.0), mtm)?;
        let content = match book.format {
            BookFormat::Pdf => OpenedBook::Pdf(pdf::open_for_view(&path, mtm, &self.reader)?),
            BookFormat::Epub => {
                if let Some((id, cached)) = &mut self.recent_epub
                    && *id == book.id
                {
                    let (index, mut chapter) = cached.book.opening_chapter(book.page)?;
                    if index != book.page { book.offset = 0; }
                    let marks = self.store.page_highlights(&book.id, index)?;
                    let (_, mut session) = self.recent_epub.take().unwrap();
                    session.chapter = index;
                    session.fragments = std::mem::take(&mut chapter.fragments);
                    OpenedBook::Epub(Box::new(session), chapter, marks)
                } else {
                    let mut epub = Publication::open(&path)?;
                    self.store.remember_epub_chapters(&book.id, &epub)?;
                    let (index, mut chapter) = epub.opening_chapter(book.page)?;
                    if index != book.page { book.offset = 0; }
                    let marks = self.store.page_highlights(&book.id, index)?;
                    let session = EpubSession {
                        book: epub,
                        chapter: index,
                        fragments: std::mem::take(&mut chapter.fragments),
                        pages: match epub_pages::Job::start(path, &self.root) {
                            Ok(job) => EpubPagination::Indexing(job),
                            Err(_) => EpubPagination::Unavailable(
                                "无法整理页码，可以使用目录跳转。".into(),
                            ),
                        },
                    };
                    OpenedBook::Epub(Box::new(session), chapter, marks)
                }
            }
        };
        self.close_board_lookup();
        self.end_inline_selection();
        if !self.follow_process_notes {
            self.close_pinned_notes();
        }
        self.close_preview();
        self.margin_hover.hide();
        self.close_search();
        self.scan.close_book();
        self.facing_scan_pair = None;
        self.facing_scan_next = None;
        self.overlays.clear();
        self.empty.setHidden(true);
        self.empty_reader_header.setHidden(true);
        if let Some(session) = self.epub.take()
            && let Some(previous) = &self.current
        {
            self.recent_epub = Some((previous.id.clone(), session));
        }
        self.trail = navigation::Trail::default();
        self.current = Some(book.clone());
        if let Some(width) = crate::local_ui::load::<f64>(&self.root, &format!("width-{}",book.id))
            .filter(|v| v.is_finite() && (220.0..=8192.0).contains(v)) {
            self.board_width = width;
            if !self.compare.attached() { self.place_board(self.board_width); }
        }
        self.compare_active = false;
        if self
            .compare
            .book
            .as_ref()
            .is_some_and(|other| other.id == book.id)
        {
            self.compare.clear();
        }
        self.reload_comparison_books();
        self.search_button.setEnabled(true);
        self.compare_button.setEnabled(true);
        let is_epub = book.format == BookFormat::Epub;
        self.reader_header.set_epub(is_epub);
        self.reader.setHidden(is_epub);
        self.focus_page.setHidden(is_epub || self.focus_shelf.is_none());
        self.page_field.setHidden(is_epub);
        self.pdf_page_total.setHidden(is_epub);
        self.pdf_zoom.setHidden(is_epub);
        self.display_mode.view.setHidden(is_epub);
        self.ocr_button.setHidden(is_epub);
        self.ocr_button.setEnabled(!is_epub);
        self.close_epub_toc();
        self.epub_toc_button.setHidden(!is_epub);
        self.epub_page_field.setHidden(!is_epub);
        self.epub_page_kind.setHidden(!is_epub);
        match content {
            OpenedBook::Pdf(document) => {
                self.epub_view.clear();
                pdf::show_at(&self.reader, &document, book.page);
                self.pdf_page_total
                    .setStringValue(&ns(&format!("/ {}", unsafe { document.pageCount() })));
                self.document = Some(document);
                self.resume_pdf(&book);
            }
            OpenedBook::Epub(session, chapter, marks) => {
                self.document = None;
                self.epub_toc_folded = session.book.toc.windows(2).enumerate()
                    .filter_map(|(i, pair)| (pair[1].depth > pair[0].depth).then_some(i))
                    .collect();
                self.epub = Some(*session);
                self.epub_view.view.setHidden(false);
                self.epub_view.style.set(crate::local_ui::load::<epub_view::Preferences>(&self.root,&format!("type-{}",book.id)).unwrap_or_default().normalized());
                self.epub_view.display(&chapter, &marks, book.offset);
                self.update_epub_page_field();
            }
        }
        self.editor.setEditable(true);
        self.editor.register_excerpt_drops();
        self.editor.setAllowsUndo(false);
        self.editor.storage().setAttributedString(&text);
        self.editor.setAllowsUndo(true);
        self.restore_board_caret(crate::reading_boards::active(&self.store.db,&book.id)?);
        self.apply_reader_theme();
        Self::display_reading_title(&self.board_book, &self.books_menu, &book.title);
        self.reload_board_menu()?;
        self.select_current();
        self.reload_pdf_chapters()?;
        self.update_page()?;
        let notice = if crate::last_reading::save(&self.root, &book.id).is_err() {
            "未能记录本次阅读位置"
        } else if board.is_draft {
            "已恢复草稿"
        } else {
            ""
        };
        self.message(notice);
        Ok(())
    }

    fn reader_page(&self) -> Option<usize> {
        let document = self.document.as_ref()?;
        unsafe {
            let page = self.reader.currentPage()?;
            let index = document.indexForPage(&page);
            (index < document.pageCount()).then_some(index)
        }
    }

    fn reload_pdf_chapters(&mut self) -> Result<()> {
        if let Some(book) = self
            .current
            .as_ref()
            .filter(|book| book.format == BookFormat::Pdf)
        {
            let page = self.reader_page().unwrap_or(book.page);
            let count = self
                .document
                .as_ref()
                .map_or(0, |doc| unsafe { doc.pageCount() });
            let chapters = self
                .store
                .pdf_chapters(&book.id)?
                .into_iter()
                .filter(|chapter| chapter.start < count)
                .collect();
            self.pdf_chapters.load(chapters, page);
            self.pdf_chapters.button.setHidden(false);
        } else {
            self.pdf_chapters.button.setHidden(true);
        }
        Ok(())
    }

    fn pdf_chapter_edit(
        &self,
        comparison: bool,
        editing: bool,
    ) -> Result<Option<pdf_chapters_view::Edit>> {
        let (book, document, page) = if comparison {
            (
                self.compare.book.as_ref(),
                self.compare.document.as_ref(),
                self.compare.pdf_page(),
            )
        } else {
            (
                self.current.as_ref(),
                self.document.as_ref(),
                self.reader_page(),
            )
        };
        let (Some(book), Some(document), Some(page)) = (book, document, page) else {
            return Ok(None);
        };
        let existing = self
            .store
            .pdf_chapter_at(&book.id, page)?
            .filter(|chapter| editing || chapter.start == page);
        if editing && existing.is_none() {
            return Ok(None);
        }
        let page = existing.as_ref().map_or(page, |chapter| chapter.start);
        Ok(Some(pdf_chapters_view::Edit {
            book: book.id.clone(),
            existing,
            page,
            page_count: unsafe { document.pageCount() },
        }))
    }

    fn save_pdf_chapter(
        &mut self,
        info: &pdf_chapters_view::Edit,
        title: &str,
        input: &str,
    ) -> Result<()> {
        let page = info.validate(input)?;
        self.store.save_pdf_chapter(
            &info.book,
            info.existing.as_ref().map(|chapter| chapter.id),
            page,
            title,
        )?;
        self.reload_pdf_chapters()?;
        self.compare.reload_pdf_chapters(&self.store)?;
        if let Some(view) = &mut self.reading_records
            && let Err(error) = view.refresh_pdf_chapters(&self.store, &self.root, &info.book)
        {
            view.message(&error.to_string());
        }
        self.message("PDF 章节已保存");
        Ok(())
    }

    fn update_epub_toc_button(&self) {
        if let Some(current) = &self.epub {
            let title = current.book.current_title(
                current.chapter, &current.fragments, self.epub_view.scroll_offset(),
            );
            if self.epub_toc_button.toolTip().is_some_and(|t| *t == *ns(title)) {
                return;
            }
            self.epub_toc_button.setToolTip(Some(&ns(title)));
            self.epub_toc_button.setTitle(&ns(&format!("目录 · {title}")));
        }
    }

    fn place_epub_toc(&self) {
        if let Some(drawer) = &self.epub_toc {
            let size = self.reader_workspace.bounds().size;
            drawer.place(size.width, size.height, self.workspace_split.frame().origin.x);
        }
    }

    fn toggle_epub_toc(&mut self, owner: &Controller) {
        if self.epub_toc.is_some() {
            self.close_epub_toc();
            return;
        }
        if self.epub.is_none() {
            return;
        }
        self.close_reading_folders();
        owner.close_navigation();
        let drawer = crate::epub_toc::Drawer::new(owner);
        crate::reader_controls::shadow(&drawer.view);
        self.reader_workspace.addSubview(&drawer.view);
        self.epub_toc = Some(drawer);
        self.place_epub_toc();
        self.refresh_epub_toc(owner, true);
    }

    fn close_epub_toc(&mut self) {
        if let Some(drawer) = self.epub_toc.take() {
            drawer.view.removeFromSuperview();
        }
    }

    fn refresh_epub_toc(&mut self, owner: &Controller, reveal: bool) {
        let (Some(drawer), Some(session)) = (&self.epub_toc, &self.epub) else { return; };
        let entries = &session.book.toc;
        let at = self.epub_view.scroll_offset();
        let selected = session.book.current_entry(session.chapter, &session.fragments, at);
        if reveal && let Some(i) = selected {
            crate::epub_toc::unfold_active(entries, i, &mut self.epub_toc_folded);
        }
        drawer.reload(owner, entries, &self.epub_toc_folded, selected, reveal);
    }

    fn jump_epub_toc(&mut self, index: usize) -> Result<()> {
        let Some(entry) = self.epub.as_ref().and_then(|session| session.book.toc.get(index)).cloned()
            else { return Ok(()); };
        self.track_jump(|s|s.load_epub_chapter(entry.chapter, entry.fragment.as_deref()))?;
        self.close_epub_toc();
        self.epub_view.clear_selection();
        self.reader_host().makeFirstResponder(Some(self.epub_view.active_text()));
        Ok(())
    }

    fn load_epub_chapter(&mut self, index: usize, fragment: Option<&str>) -> Result<()> {
        self.move_epub(index, EpubTarget::Fragment(fragment))
    }

    fn move_epub(&mut self, index: usize, target: EpubTarget<'_>) -> Result<()> {
        self.navigate_epub(index, target, 0)
    }

    fn navigate_epub(&mut self, index: usize, target: EpubTarget<'_>, direction: isize) -> Result<()> {
        self.persist_position()?;
        let id = self.current.as_ref().ok_or("请先打开 EPUB。")?.id.clone();
        let session = self.epub.as_mut().ok_or("请先打开 EPUB。")?;
        if index != session.chapter {
            let Some((index, mut chapter)) = session.book.reading_chapter(index, direction)? else {
                return Ok(());
            };
            let marks = self.store.page_highlights(&id, index)?;
            let offset = target.offset(&chapter.fragments)?;
            session.fragments = std::mem::take(&mut chapter.fragments);
            session.chapter = index;
            self.epub_view.display(&chapter, &marks, offset);
        } else {
            let offset = target.offset(&session.fragments)?;
            self.epub_view.scroll_to(offset);
        }
        self.update_epub_page_field();
        self.persist_position()
    }

    fn poll_epub_pages(&mut self) {
        let Some(session) = self.epub.as_mut() else {
            return;
        };
        let EpubPagination::Indexing(job) = &session.pages else {
            return;
        };
        let Some(result) = job.poll() else { return };
        session.pages = match result {
            Ok(map) => EpubPagination::Ready(map),
            Err(error) => EpubPagination::Unavailable(error.to_string()),
        };
        self.update_epub_page_field();
    }

    fn rehearsal_wait_for_epub_pages(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.poll_epub_pages();
            match &self.epub.as_ref().ok_or("missing EPUB state")?.pages {
                EpubPagination::Ready(_) => return Ok(()),
                EpubPagination::Unavailable(reason) => return Err(reason.clone().into()),
                EpubPagination::Indexing(_) if Instant::now() >= deadline => {
                    return Err("EPUB pagination test timed out".into());
                }
                EpubPagination::Indexing(_) => {
                    NSRunLoop::currentRunLoop()
                        .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.035));
                }
            }
        }
    }

    fn finish_epub_resize(&self) {
        if self.epub.is_some() && !self.epub_view.view.isHidden() {
            self.update_epub_page_field();
        }
        if self.compare.epub_chapter().is_some() && !self.compare.epub.view.isHidden() {
            self.compare.update_controls();
        }
    }

    fn update_epub_page_field(&self) {
        let Some(session) = &self.epub else { return };
        self.epub_view.refresh_pagination();
        self.update_epub_toc_button();
        let (value, kind, tooltip) = match &session.pages {
            EpubPagination::Indexing(_) => (String::new(), "整理", "正在整理这本书的页码。".into()),
            EpubPagination::Unavailable(reason) => (String::new(), "目录", reason.clone()),
            EpubPagination::Ready(map) => {
                let (value, tooltip) = map.current(EpubLocation {
                    chapter: session.chapter,
                    offset: self.epub_view.scroll_offset(),
                });
                (value, if map.printed() { "书内" } else { "估算" }, tooltip)
            }
        };
        let (screen, total) = self.epub_view.screen_page();
        let shown = self.epub_view.visible_pages();
        let screens = if shown.len() == 2 {
            format!("{}–{}", shown.start + 1, shown.end)
        } else {
            (screen + 1).to_string()
        };
        let chapter_progress = format!("本章第 {screens} / {total} 页");
        let progress = match (&session.pages, self.epub_view.visible_text_bounds()) {
            (EpubPagination::Ready(map), Some((first, last))) => map.progress_range(
                EpubLocation { chapter: session.chapter, offset: first },
                EpubLocation { chapter: session.chapter, offset: last },
            ),
            _ => String::new(),
        };
        let footer = if progress.is_empty() { &chapter_progress } else { &progress };
        self.epub_view.set_progress(footer);
        let tooltip = ns(&format!("{chapter_progress}。{tooltip}"));
        self.epub_page_field
            .setEnabled(matches!(session.pages, EpubPagination::Ready(_)));
        self.epub_page_field.setToolTip(Some(&tooltip));
        self.epub_page_kind.setToolTip(Some(&tooltip));
        self.epub_page_kind.setStringValue(&ns(kind));
        if self.epub_page_field.currentEditor().is_none()
            && self.epub_page_field.stringValue().to_string() != value
        {
            self.epub_page_field.setStringValue(&ns(&value));
        }
    }

    fn jump_epub_page(&mut self) -> Result<()> {
        let session = self.epub.as_ref().ok_or("请先打开 EPUB。")?;
        let EpubPagination::Ready(map) = &session.pages else {
            return Err("页码暂时无法使用，可以先用目录跳转。".into());
        };
        let input = self.epub_page_field.stringValue().to_string();
        let target = map.target(
            &input,
            EpubLocation {
                chapter: session.chapter,
                offset: self.epub_view.scroll_offset(),
            },
        )?;
        self.track_jump(|s|s.move_epub(target.chapter, EpubTarget::Offset(target.offset)))?;
        self.reader_host()
            .makeFirstResponder(Some(self.epub_view.active_text()));
        self.update_epub_page_field();
        Ok(())
    }

    fn turn_by_key(&mut self, step: isize) -> Result<()> {
        self.hide_selection_actions();
        self.margin_hover.hide();
        if let Some(epub) = &self.epub {
            if self.epub_view.turn_page(step) {
                self.update_epub_page_field();
                return self.persist_position();
            }
            if let Some(chapter) = epub
                .chapter
                .checked_add_signed(step)
                .filter(|index| *index < epub.book.chapters.len())
            {
                self.epub_view.clear_selection();
                self.epub_view.begin_turn(step);
                return self.navigate_epub(
                    chapter,
                    EpubTarget::Offset(if step < 0 { usize::MAX } else { 0 }),
                    step,
                );
            }
            return Ok(());
        }
        self.turn(step)
    }

    fn turn_visible_epub(
        &mut self,
        owner: &Controller,
        secondary: bool,
        step: isize,
    ) -> Result<()> {
        if secondary && self.compare.attached() && self.compare.epub_chapter().is_some() {
            self.compare.turn_by_key(step, &self.store)?;
        } else if !secondary && self.epub.is_some() {
            self.turn_by_key(step)?;
        } else {
            return Ok(());
        }
        self.refresh_following_process_notes(owner)
    }

    fn turn(&mut self, step: isize) -> Result<()> {
        if let Some(epub) = &self.epub {
            if let Some(next) = epub
                .chapter
                .checked_add_signed(step)
                .filter(|next| *next < epub.book.chapters.len())
            {
                self.navigate_epub(next, EpubTarget::Offset(0), step)?;
            }
        } else if let (Some(page), Some(doc)) = (self.reader_page(), &self.document) {
            let (page, step) = if unsafe { self.reader.displayMode() } == PDFDisplayMode::TwoUp {
                (page & !1, step * 2)
            } else {
                (page, step)
            };
            if let Some(next) = page
                .checked_add_signed(step)
                .filter(|next| *next < unsafe { doc.pageCount() })
            {
                self.go_to_page(next)?;
            }
        }
        Ok(())
    }

    fn go_to_page(&mut self, index: usize) -> Result<()> {
        let document = self.document.as_ref().ok_or("请先打开一本 PDF。")?;
        if index >= unsafe { document.pageCount() } {
            return Err("页码超出这本书的范围。".into());
        }
        let page = unsafe { document.pageAtIndex(index) }.ok_or("找不到这一页。")?;
        self.layout_pdf_view(index);
        unsafe { self.reader.goToPage(&page) };
        self.update_pdf_navigation(index);
        Ok(())
    }

    fn update_pdf_navigation(&mut self, page: usize) {
        self.pdf_chapters.update(page);
        self.focus_number(page);
        if self.page_field.currentEditor().is_none() {
            self.page_field.setStringValue(&ns(&(page + 1).to_string()));
        }
    }

    fn update_page(&mut self) -> Result<()> {
        if self.epub.is_some() {
            self.update_epub_page_field();
            return self.persist_position();
        }
        let Some(page) = self.reader_page() else {
            return Ok(());
        };
        self.update_pdf_navigation(page);
        self.persist_position()?;
        let (Some(book), Some(document)) = (&self.current, &self.document) else {
            return Ok(());
        };
        let viewport = pdf::Viewport::capture(&self.reader);
        pdf::refresh_highlights(&self.store, &book.id, document, page, &mut self.overlays)?;
        if let Some(viewport) = viewport {
            viewport.restore();
        }
        self.update_scan(false)
    }

    fn edit_scan(&mut self, owner:&Controller, undo:bool)->Result<()> {
        let book=self.current.as_ref().filter(|b| b.format==BookFormat::Pdf).ok_or("请先打开 PDF。")?.id.clone();
        let anchor=self.scan.visible_anchor(&self.reader).cloned();
        let page=anchor.as_ref().map(|a|a.page).or_else(||self.reader_page()).ok_or("找不到当前页。")?;
        let alert=NSAlert::new(owner.mtm());
        let result=if undo {
            alert.setMessageText(&ns(&format!("撤销第 {} 页上次 OCR 校正？",page+1)));
            alert.setInformativeText(&ns("已经保存的高亮和摘录将保持原样。"));
            alert.addButtonWithTitle(&ns("撤销校正"));
            alert.addButtonWithTitle(&ns("取消"));
            if alert.runModal()!=NSAlertFirstButtonReturn {return Ok(())}
            self.store.undo_correction(&book,page)?
        }else{
            let Some((range,anchor))=self.scan.selected_line().zip(anchor) else {
                self.update_alert(owner,"校正扫描页文字","请先在扫描页中选中同一行的识别文字，再打开「… → 校正选中文字」。");
                return Ok(())
            };
            alert.setMessageText(&ns(&format!("校正第 {} 页的识别文字",page+1)));
            alert.setInformativeText(&ns("校正用于选字、复制和书内搜索，原 PDF 和已保存的摘录保持原样。"));
            let field=NSTextField::initWithFrame(owner.mtm().alloc(),rect(0.,0.,420.,28.));
            field.setStringValue(&ns(&anchor.quote));
            alert.setAccessoryView(Some(&field));
            alert.window().setInitialFirstResponder(Some(&field));
            alert.addButtonWithTitle(&ns("保存校正"));
            alert.addButtonWithTitle(&ns("取消"));
            if alert.runModal()!=NSAlertFirstButtonReturn {return Ok(())}
            let value=field.stringValue().to_string();
            if value==anchor.quote{return Ok(())}
            self.store.correct_ocr(&book,page,range,&anchor.quote,&value)?
        };
        self.scan.replace_page(&book,page,result);
        self.hide_selection_actions();
        self.selected_saved=None;
        self.close_search();
        self.set_ocr_status(if undo {"已撤销上次校正"}else{"本页使用已校正文字"});
        Ok(())
    }

    fn update_scan(&mut self, force: bool) -> Result<()> {
        let Some(page) = self.reader_page() else {
            return Ok(());
        };
        let facing = unsafe { self.reader.displayMode() } == PDFDisplayMode::TwoUp;
        if facing {
            let first = page & !1;
            if !force && self.facing_scan_pair == Some(first) {
                return Ok(());
            }
            self.facing_scan_pair = Some(first);
            self.facing_scan_next = self.document.as_ref().and_then(|document| {
                let neighbor = page ^ 1;
                (neighbor < unsafe { document.pageCount() }).then_some(neighbor)
            });
        } else {
            self.facing_scan_pair = None;
            self.facing_scan_next = None;
        }
        self.schedule_scan(page, force)
    }

    fn schedule_scan(&mut self, page: usize, force: bool) -> Result<()> {
        let Some(book) = &self.current else {
            return Ok(());
        };
        if let Some(status) = self.scan.update_scheduled(
            &self.store,
            &book.id,
            page,
            &self.reader,
            force,
            !self.compare.scan.busy(),
        )? {
            self.set_ocr_status(status);
        } else if self.scan.reading(&book.id, page) {
            self.set_ocr_status("正在识别本页文字…");
        } else if force {
            self.set_ocr_status("扫描识别已排队");
        } else {
            self.ocr_button
                .setToolTip(Some(&ns("扫描页会自动识别，也可以手动识别当前页")));
        }
        Ok(())
    }

    fn poll_pdf_scan(&mut self) -> Result<()> {
        let reading = self.reader_visible() || self.reader_overlay.is_none();
        if !self.scan.busy() && (!reading || (!self.scan.pending() && self.facing_scan_next.is_none())) {
            return Ok(());
        }
        let page = self.reader_page();
        let facing = unsafe { self.reader.displayMode() } == PDFDisplayMode::TwoUp;
        let scheduled = self.scan.scheduled_page().filter(|active| {
            page.is_some_and(|page| *active == page || (facing && *active & !1 == page & !1))
        });
        let allow_start = reading && !self.compare.scan.busy();
        if let Some(message) = self.scan.poll_scheduled(
            &self.store,
            self.current.as_ref().map(|book| book.id.as_str()),
            scheduled.or(page),
            allow_start,
        )? {
            self.set_ocr_status(&message);
        }
        if allow_start
            && facing
            && !self.scan.pending()
            && let Some(neighbor) = self.facing_scan_next.take()
            && page.is_some_and(|page| neighbor & !1 == page & !1)
        {
            self.schedule_scan(neighbor, false)?;
        }
        Ok(())
    }

    fn set_ocr_status(&self, message: &str) {
        self.ocr_button.setToolTip(Some(&ns(message)));
        self.ocr_button.setAccessibilityLabel(Some(&ns(message)));
        if message.contains("失败") || message.contains("未存入") || message.contains("未识别到")
        {
            self.message(message);
        }
    }

    fn persist_position(&mut self) -> Result<()> {
        let position = if let Some(epub) = &self.epub {
            Some((epub.chapter, self.epub_view.scroll_offset()))
        } else {
            self.reader_page().map(|page| (page, 0))
        };
        if let Some((page, offset)) = position
            && let Some(book) = self.current.as_mut()
            && (book.page != page || book.offset != offset)
        {
            self.store.position(&book.id, page, offset)?;
            book.page = page;
            book.offset = offset;
            if let Some(menu_book) = self.books.iter_mut().find(|entry| entry.id == book.id) {
                menu_book.page = page;
                menu_book.offset = offset;
            }
            if matches!(book.format, BookFormat::Pdf) {
                self.reading_shelf.record_position(book);
            }
        }
        Ok(())
    }

    fn clear_source_selection(&mut self) {
        if self.epub.is_some() {
            self.epub_view.clear_selection();
        } else {
            self.scan.clear_selection();
            unsafe { self.reader.setCurrentSelection(None) };
        }
    }

    fn selected_quote(&self) -> Result<Quote> {
        if let Some((quote, _)) = &self.selected_saved {
            return Ok(quote.clone());
        }
        if self.compare_active
            && let Some(book) = &self.compare.book
        {
            return Quote::from_segments(book.id.clone(), self.compare.selected_segments()?)
                .ok_or("请选取原文。".into());
        }
        let book = self.current.as_ref().ok_or("请先打开一本书。")?;
        let parts = if let Some(epub) = &self.epub {
            vec![self.epub_view.selected(epub.chapter)?]
        } else if let Some(ocr) = self.scan.visible_anchor(&self.reader) {
            vec![ocr.clone()]
        } else {
            let doc = self.document.as_ref().ok_or("请先打开 PDF。")?;
            let selection =
                unsafe { self.reader.currentSelection() }.ok_or("请先在 PDF 中选中原文。")?;
            pdf::anchor_segments(doc, &selection)?
        };
        Quote::from_segments(book.id.clone(), parts).ok_or("请选取原文。".into())
    }

    fn hide_selection_actions(&mut self) {
        self.selection_actions.setHidden(true);
        self.shown_quote = None;
        self.selected_saved = None;
    }

    fn sides_for(&self, book: &str) -> Option<(bool, usize)> {
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.id == book)
        {
            return Some((false, self.epub.as_ref().map_or(0, |book| book.chapter)));
        }
        self.compare
            .book
            .as_ref()
            .filter(|a| a.id == book && self.compare.attached())
            .map(|_| (true, self.compare.epub_chapter().unwrap_or_default()))
    }

    fn source_rects(&self, book: &str, anchor: &crate::store::Anchor) -> Vec<NSRect> {
        let Some((secondary, _)) = self.sides_for(book) else {
            return Vec::new();
        };
        self.pane_anchor_rects(secondary, anchor)
    }

    fn pane_anchor_rects(&self, secondary: bool, anchor: &crate::store::Anchor) -> Vec<NSRect> {
        let (pdf, document, epub) = if secondary {
            (
                &self.compare.pdf,
                self.compare.document.as_ref(),
                &self.compare.epub,
            )
        } else {
            (&self.reader, self.document.as_ref(), &self.epub_view)
        };
        if let Some(document) = document {
            pdf::anchor_rects(document, pdf, anchor)
        } else if (if secondary {
            self.compare.epub_chapter()
        } else {
            self.epub.as_ref().map(|session| session.chapter)
        }) == Some(anchor.page)
        {
            epub.anchor_rects(anchor)
        } else {
            Vec::new()
        }
    }

    fn source_view(&self, secondary: bool) -> &NSView {
        if secondary {
            if self.compare.document.is_some() {
                &self.compare.pdf
            } else {
                self.compare.epub.paper_view()
            }
        } else if self.epub.is_some() {
            self.epub_view.paper_view()
        } else {
            &self.reader
        }
    }

    fn select_saved_mark_at(&mut self, point: NSPoint) -> Result<bool> {
        let tools = self.selection_actions.convertPoint_fromView(point, None);
        if !self.selection_actions.isHidden()
            && crate::reader_controls::contains(self.selection_actions.bounds(), tools)
        {
            return Ok(false);
        }
        let Some((secondary, book, page)) = self.source_at(point) else {
            return Ok(false);
        };
        let mark = self
            .store
            .page_highlights(&book.id, page)?
            .into_iter()
            .rev()
            .find(|mark| {
                self.source_rects(&book.id, &mark.anchor)
                    .into_iter()
                    .any(|r| crate::reader_controls::contains(r, point))
            });
        let Some(mark) = mark else {
            return Ok(false);
        };
        let marks = self
            .store
            .same_passage(mark.id)?
            .unwrap_or_else(|| vec![mark.clone()]);
        let anchors = marks.iter().map(|part| &part.anchor).collect::<Vec<_>>();
        let (pdf_view, document) = if secondary {
            (&*self.compare.pdf, self.compare.document.as_ref())
        } else {
            (&*self.reader, self.document.as_ref())
        };
        let full_selection = anchors.len() > 1
            && document.is_some_and(|document| pdf::select_segments(pdf_view, document, &anchors));
        let selected = if full_selection {
            true
        } else if secondary {
            if let Some(doc) = &self.compare.document {
                self.compare
                    .scan
                    .select_mark(doc, &self.compare.pdf, &mark.anchor)
            } else {
                self.compare.epub.select_mark(&mark.anchor, point)
            }
        } else if let Some(doc) = &self.document {
            self.scan.select_mark(doc, &self.reader, &mark.anchor)
        } else {
            self.epub_view.select_mark(&mark.anchor, point)
        };
        if !selected {
            return Ok(false);
        }
        self.compare_active = secondary;
        let responder: &NSResponder = if secondary {
            if self.compare.document.is_some() {
                &self.compare.pdf
            } else {
                self.compare.epub.active_text()
            }
        } else if self.epub.is_some() {
            self.epub_view.active_text()
        } else {
            &self.reader
        };
        self.reader_host().makeFirstResponder(Some(responder));
        let id = mark.id;
        if let Some(notes)=&self.pinned_notes && notes.secondary==secondary && notes.book==mark.book_id
            && let Some(column)=&notes.column {
            column.reveal_quote(id,&mark.anchor);
            self.place_pinned_notes();
        }
        let quote = Quote::from_segments(
            mark.book_id,
            marks.into_iter().map(|part| part.anchor).collect(),
        )
        .ok_or("找不到高亮的原文位置。")?;
        self.selected_saved = Some((quote.clone(), id));
        self.show_selection_actions(quote, Some(point));
        Ok(true)
    }

    fn source_at(&self, point: NSPoint) -> Option<(bool, &Book, usize)> {
        let secondary = self.compare.body_contains(point);
        let view = self.source_view(secondary);
        if !crate::reader_controls::contains(
            view.visibleRect(),
            view.convertPoint_fromView(point, None),
        ) {
            return None;
        }
        let (book, pdf, document, chapter) = if secondary {
            (
                self.compare.book.as_ref()?,
                &self.compare.pdf,
                self.compare.document.as_ref(),
                self.compare.epub_chapter(),
            )
        } else {
            (
                self.current.as_ref()?,
                &self.reader,
                self.document.as_ref(),
                self.epub.as_ref().map(|book| book.chapter),
            )
        };
        let page = if let Some(doc) = document {
            crate::scan_reader::reader_point(doc, pdf, point)?.0
        } else {
            chapter?
        };
        Some((secondary, book, page))
    }

    fn show_selection_actions(&mut self, quote: Quote, point: Option<NSPoint>) {
        let can_delete = self.selected_saved.as_ref().is_some_and(|(saved, _)| {
            saved.book_id == quote.book_id && saved.anchor == quote.anchor
        }) && crate::plugins::enabled(&self.root);
        self.selection_delete.setHidden(!can_delete);
        self.selection_actions
            .setFrameSize(NSSize::new(if can_delete { 274.0 } else { 207.0 }, 35.0));
        let Some((secondary, _)) = self.sides_for(&quote.book_id) else {
            return;
        };
        let workspace = &self.reader_workspace;
        let view = self.source_view(secondary);
        let limits = view.convertRect_toView(view.visibleRect(), Some(workspace));
        let selected = std::iter::once(&quote.anchor)
            .chain(&quote.extra)
            .flat_map(|part| self.source_rects(&quote.book_id, part))
            .map(|r| workspace.convertRect_fromView(r, None))
            .filter(|r| crate::reader_controls::intersects(*r, limits))
            .last();
        let anchor = selected.or_else(|| {
            point.map(|p| {
                let p = workspace.convertPoint_fromView(p, None);
                rect(p.x, p.y, 1.0, 1.0)
            })
        });
        let Some(anchor) = anchor else {
            self.hide_selection_actions();
            return;
        };
        let placement = crate::reader_controls::place_toolbar(
            anchor,
            limits,
            self.selection_actions.bounds().size,
        );
        self.selection_actions.setFrameOrigin(placement);
        self.shown_quote = Some(quote);
        self.selection_actions.setHidden(false);
    }

    fn refresh_selection_actions(&mut self) {
        if !self.reader_host().isKeyWindow() || self.current.is_none() {
            self.hide_selection_actions();
            return;
        }
        if self.shown_quote.as_ref().is_some_and(|current| {
            self.selected_saved.as_ref().is_some_and(|(saved, _)| {
                saved.book_id == current.book_id && saved.anchor == current.anchor
            })
        }) {
            return;
        }
        let Ok(quote) = self.selected_quote() else {
            self.hide_selection_actions();
            return;
        };
        let cursor = self.reader_host().mouseLocationOutsideOfEventStream();
        self.show_selection_actions(quote, Some(cursor));
    }

    fn take_active_quote(&mut self) -> Result<Quote> {
        self.selection_actions.setHidden(true);
        self.shown_quote
            .take()
            .map_or_else(|| self.selected_quote(), Ok)
    }

    fn refresh_process_margins(&mut self, owner: &Controller) -> Result<()> {
        for secondary in [false, true] {
            let snapshot = self.margin_snapshot(secondary);
            let rail = if secondary {
                &mut self.compare_margin
            } else {
                &mut self.margin
            };
            let Some((id, pages, frame, stamp, viewport)) = snapshot else {
                if !rail.view.isHidden() {
                    rail.close();
                    self.margin_hover.hide();
                }
                continue;
            };
            if !rail.position_changed(&id, &pages, &stamp) {
                continue;
            }
            self.margin_hover.hide();
            if !rail.same_source(&id, &pages) {
                let mut notes = Vec::new();
                for page in &pages {
                    notes.extend(self.store.margin_notes(&id, *page)?);
                }
                rail.use_notes(id.clone(), pages, notes);
            }
            let margin = if secondary {
                &self.compare_margin
            } else {
                &self.margin
            };
            let positions = margin
                .notes()
                .iter()
                .filter_map(|(mark, _)| {
                    let anchors = self.pane_anchor_rects(secondary, &mark.anchor);
                    let point = if anchors.is_empty() {
                        self.margin_page_position(secondary, mark.anchor.page, viewport)?
                    } else {
                        let area = anchors
                            .into_iter()
                            .find(|r| crate::reader_controls::intersects(*r, viewport))?;
                        NSPoint::new(area.origin.x, area.origin.y + area.size.height / 2.0)
                    };
                    let p = self.reader_workspace.convertPoint_fromView(point, None);
                    Some((mark.id, p.y - frame.origin.y))
                })
                .collect();
            let rail = if secondary {
                &mut self.compare_margin
            } else {
                &mut self.margin
            };
            rail.apply(owner, frame, stamp, positions);
            if let Some(quote) = self
                .shown_quote
                .as_ref()
                .filter(|quote| quote.book_id == id)
                .cloned()
            {
                self.show_selection_actions(quote, None);
            }
        }
        Ok(())
    }

    fn margin_page_position(
        &self,
        secondary: bool,
        index: usize,
        viewport: NSRect,
    ) -> Option<NSPoint> {
        let (pdf, document) = if secondary {
            (&self.compare.pdf, self.compare.document.as_ref())
        } else {
            (&self.reader, self.document.as_ref())
        };
        let page_area = if let Some(document) = document {
            let page = unsafe { document.pageAtIndex(index) }?;
            let crop = unsafe { page.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox) };
            let position = unsafe { pdf.convertRect_fromPage(crop, &page) };
            pdf.convertRect_toView(position, None)
        } else {
            viewport
        };
        if !crate::reader_controls::intersects(page_area, viewport) {
            return None;
        }
        let top = (page_area.origin.y + page_area.size.height)
            .min(viewport.origin.y + viewport.size.height);
        let bottom = page_area.origin.y.max(viewport.origin.y);
        Some(NSPoint::new(page_area.origin.x, (top - 14.0).max(bottom)))
    }

    fn margin_snapshot(
        &self,
        secondary: bool,
    ) -> Option<(String, Vec<usize>, NSRect, [f64; 5], NSRect)> {
        let book = if secondary {
            self.compare
                .book
                .as_ref()
                .filter(|_| self.compare.attached())?
        } else {
            self.current.as_ref()?
        };
        let view = self.source_view(secondary);
        let viewport = view.convertRect_toView(view.visibleRect(), None);
        if viewport.size.height < 20.0 {
            return None;
        }
        let frame = self.reader_workspace.convertRect_fromView(viewport, None);
        let (pages, scroll, zoom) = if book.format == BookFormat::Pdf {
            let (pdf, doc) = if secondary {
                (&self.compare.pdf, self.compare.document.as_ref()?)
            } else {
                (&self.reader, self.document.as_ref()?)
            };
            let pages = unsafe { pdf.visiblePages() };
            let first = pages.firstObject()?;
            let paper = unsafe {
                pdf.convertRect_fromPage(
                    first.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox),
                    &first,
                )
            };
            let indices = pages
                .iter()
                .map(|p| unsafe { doc.indexForPage(&p) })
                .collect::<Vec<_>>();
            (indices, paper.origin.y, unsafe { pdf.scaleFactor() })
        } else if secondary {
            (
                vec![self.compare.epub_chapter()?],
                self.compare.epub.scroll_offset() as f64,
                1.0,
            )
        } else {
            (
                vec![self.epub.as_ref()?.chapter],
                self.epub_view.scroll_offset() as f64,
                1.0,
            )
        };
        let pane = if secondary {
            &self.compare.view
        } else {
            &self.primary_pane
        };
        let pane_bounds = pane.convertRect_toView(pane.bounds(), Some(&self.reader_workspace));
        let last = pane_bounds.origin.x + pane_bounds.size.width - 36.0;
        let x = (frame.origin.x + frame.size.width + 4.0).min(last);
        let rail = rect(x, frame.origin.y, 32.0, frame.size.height);
        let stamp = [x, frame.origin.y, frame.size.height, scroll, zoom];
        Some((book.id.clone(), pages, rail, stamp, viewport))
    }

    fn open_margin_notes(&mut self, owner: &Controller, sender: &NSButton) -> Result<()> {
        let tag = sender.tag();
        let secondary = tag < 0;
        let rail = if secondary {
            &self.compare_margin
        } else {
            &self.margin
        };
        let selected = rail.ids(tag.unsigned_abs().saturating_sub(1)).to_vec();
        if selected.is_empty() {
            return Ok(());
        }
        if let Some(notes) = &self.pinned_notes
            && notes.secondary == secondary
            && let Some(column) = &notes.column
            && self
                .process_scope(secondary)
                .is_some_and(|(book, pages, bounds)| book == notes.book && notes.pages == pages && notes.text_bounds == bounds)
        {
            column.reveal(selected[0]);
            return Ok(());
        }
        self.show_pinned_notes(owner, secondary, &selected)
    }

    fn process_note_page(&self, secondary: bool) -> Option<(&str, usize)> {
        if secondary {
            Some((
                &self.compare.book.as_ref()?.id,
                self.compare
                    .pdf_page()
                    .or_else(|| self.compare.epub_chapter())?,
            ))
        } else {
            Some((
                &self.current.as_ref()?.id,
                self.reader_page()
                    .or_else(|| self.epub.as_ref().map(|session| session.chapter))?,
            ))
        }
    }

    // PDF notes are addressed by physical page. EPUB anchors are UTF-16
    // ranges within a chapter, which may occupy hundreds of screen pages.
    fn process_scope(&self, secondary: bool) -> Option<(&str, Vec<usize>, Option<(usize, usize)>)> {
        let (book, page) = self.process_note_page(secondary)?;
        let (view, doc, epub) = if secondary {
            (&self.compare.pdf, self.compare.document.as_ref(), &self.compare.epub)
        } else {
            (&self.reader, self.document.as_ref(), &self.epub_view)
        };
        let Some(doc) = doc else {
            return Some((book, vec![page], epub.visible_text_bounds()));
        };
        let count = unsafe { doc.pageCount() };
        let pages = match unsafe { view.displayMode() } {
            PDFDisplayMode::TwoUp => {
                let first = page & !1;
                (first..(first + 2).min(count)).collect()
            }
            PDFDisplayMode::SinglePageContinuous | PDFDisplayMode::TwoUpContinuous => {
                let mut pages: Vec<_> = unsafe { view.visiblePages() }.iter()
                    .map(|p| unsafe { doc.indexForPage(&p) })
                    .filter(|p| *p < count).collect();
                pages.sort_unstable();
                pages.dedup();
                if pages.is_empty() { pages.push(page); }
                pages
            }
            _ => vec![page],
        };
        Some((book, pages, None))
    }

    fn refresh_following_process_notes(&mut self, owner: &Controller) -> Result<()> {
        if !self.follow_process_notes {
            return Ok(());
        }
        let secondary =
            self.follow_process_secondary && self.compare.attached() && self.compare.book.is_some();
        let Some((book, pages, bounds)) = self.process_scope(secondary) else {
            return Ok(());
        };
        let (width, height) = self.process_column_size(secondary);
        if self.pinned_notes.as_ref().is_some_and(|notes| {
            let size = notes.view.frame().size;
            notes.book == book
                && notes.secondary == secondary
                && notes.pages == pages
                && notes.text_bounds == bounds
                && (size.width - width).abs() < 1.0
                && (size.height - height).abs() < 1.0
        }) {
            self.place_pinned_notes();
            return Ok(());
        }
        self.show_pinned_notes(owner, secondary, &[])
    }

    fn set_follow_process_notes(&mut self, enabled: bool) {
        self.follow_process_notes = enabled;
        self.process_note_button.setState(if enabled {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        let ink = if enabled {
            appearance::color(0x3f6144, 0xbdd9bd)
        } else {
            crate::reader_header::ink()
        };
        self.process_note_button.setContentTintColor(Some(&ink));
        let (fill, border) = if enabled {
            (crate::reader_header::active(), crate::reader_header::rule())
        } else {
            (NSColor::clearColor(), NSColor::clearColor())
        };
        self.process_note_face.setFillColor(&fill);
        self.process_note_face.setBorderColor(&border);
        self.process_note_button.setToolTip(Some(&ns(if enabled {
            "收起随页展开的过程笔记"
        } else {
            "展开过程笔记，随阅读位置更新"
        })));
    }

    fn following_process_notes_size(&self, secondary: bool) -> (f64, f64) {
        let pane = if secondary {
            &self.compare.view
        } else {
            &self.primary_pane
        };
        (
            (pane.bounds().size.width - 54.0).clamp(245.0, 340.0),
            (self.reader_workspace.bounds().size.height - 122.0).clamp(160.0, 380.0),
        )
    }

    fn process_column_pane(&self, secondary: bool) -> &NSView {
        if secondary {
            &self.compare.body
        } else {
            &self.primary_pane
        }
    }

    fn process_column_size(&self, secondary: bool) -> (f64, f64) {
        let size = self.process_column_pane(secondary).bounds().size;
        let width = (size.width * 0.30)
            .clamp(132.0, 272.0)
            .min((size.width - 168.0).max(76.0));
        (width.round(), size.height.max(1.0))
    }

    fn process_margin_reserved(&self, secondary: bool) -> f64 {
        if self.follow_process_notes && self.follow_process_secondary == secondary {
            self.process_column_size(secondary).0
        } else {
            0.0
        }
    }

    fn layout_epub_body(&self) {
        let size = self.primary_pane.bounds().size;
        let frame = rect(
            0.0,
            0.0,
            (size.width - 43.0 - self.process_margin_reserved(false)).max(1.0),
            size.height,
        );
        if self.epub_view.view.frame() != frame {
            let offset = self.epub_view.scroll_offset();
            self.epub_view.view.setFrame(frame);
            if self.epub.is_some() {
                self.epub_view.scroll_to(offset);
            }
        }
    }

    fn layout_process_readers(&mut self) {
        self.layout_epub_body();
        if let Some(page) = self.reader_page() {
            self.layout_pdf_view(page);
            if self.reader_page() != Some(page)
                && let Some(document) = &self.document
                && let Some(page) = unsafe { document.pageAtIndex(page) }
            {
                unsafe { self.reader.goToPage(&page) };
            }
        }
        self.compare
            .reserve_process_margin(self.process_margin_reserved(true));
    }

    fn show_pinned_notes(
        &mut self,
        owner: &Controller,
        secondary: bool,
        selected: &[i64],
    ) -> Result<()> {
        self.margin_hover.hide();
        self.close_preview();
        let secondary = secondary && self.compare.book.is_some();
        if self.follow_process_notes && (self.pinned_notes.is_none() || self.follow_process_secondary != secondary
            || self.pinned_notes.as_ref().is_some_and(|n| n.column.is_none())) {
            self.follow_process_secondary = secondary;
            self.layout_process_readers();
        }
        let (book, rail) = if secondary {
            (self.compare.book.as_ref(), &self.compare_margin)
        } else {
            (self.current.as_ref(), &self.margin)
        };
        let book = book.ok_or("请先打开一本书。")?;
        let book_id = book.id.clone();
        let format = book.format;
        let mut pages = selected
            .iter()
            .filter_map(|id| rail.note(*id).map(|(mark, _)| mark.anchor.page))
            .collect::<Vec<_>>();
        if self.follow_process_notes {
            let Some((_, pages, text_bounds)) = self.process_scope(secondary) else {
                return Ok(());
            };
            let mut notes = Vec::new();
            for &page in &pages {
                notes.extend(self.store.column_notes(&book_id, page, text_bounds)?);
            }
            notes.sort_by_cached_key(|(mark, _)| {
                let end = self.process_source_end(secondary, &mark.anchor, None);
                (
                    mark.anchor.page,
                    end.is_none(),
                    std::cmp::Reverse(end.map_or(0, |point| (point.y / 4.0).round() as i64)),
                    end.map_or(0, |point| point.x.round() as i64),
                    mark.anchor.start,
                    mark.id,
                )
            });
            if let Some(previous) = self.pinned_notes.take() {
                previous.remove();
            }
            let (width, height) = self.process_column_size(secondary);
            let column = crate::process_margin::MarginColumn::new(
                owner,
                &self.reader_workspace,
                NSSize::new(width, height),
                notes,
                crate::plugins::enabled(&self.root),
            );
            self.pinned_notes = Some(PinnedProcessNotes {
                book: book_id,
                secondary,
                pages,
                text_bounds,
                view: column.view.clone(),
                column: Some(column),
            });
            self.place_pinned_notes();
            if let Some(&id) = selected.first()
                && let Some(column) = self
                    .pinned_notes
                    .as_ref()
                    .and_then(|notes| notes.column.as_ref())
            {
                column.reveal(id);
            }
            return Ok(());
        }
        if pages.is_empty() && let Some((_, page)) = self.process_note_page(secondary) {
            pages.push(page);
        }
        pages.sort_unstable();
        pages.dedup();
        let mut notes = Vec::new();
        for &page in &pages {
            notes.extend(self.store.margin_notes(&book_id, page)?);
        }
        // A badge represents overlapping anchors, not all the notes on its page.
        // Start with the clicked group, then keep the rest below in page order.
        notes.sort_by_key(|(mark, _)| (!selected.contains(&mark.id), mark.anchor.page, mark.id));
        use crate::process_margin::note_label;
        use crate::reading_shelf_rail::ShelfList;
        let m = owner.mtm();
        let (width, _) = self.following_process_notes_size(secondary);
        let line_width = width - 51.0;
        let ink = crate::reader_header::ink();
        let muted = crate::reader_header::muted();
        let line = appearance::color(0xd6e1e2, 0x4d605f);
        let list = ShelfList::new(m, NSSize::ZERO);
        let can_delete = crate::plugins::enabled(&self.root);
        let mut y = 3.0;
        for (mark, brief) in &notes {
            let id = mark.id;
            let reading = self.store.process_note(id)?;
            let zotero = if reading.is_none() {
                self.store.zotero_annotation(id)?
            } else {
                None
            };
            let body = reading
                .as_ref()
                .map(|note| note.body.as_str())
                .or_else(|| zotero.as_ref().map(|note| note.comment.as_str()))
                .unwrap_or(brief);
            let date = reading
                .as_ref()
                .filter(|note| note.created_at > 0)
                .map(|note| timestamp(note.created_at));
            let mut metadata = self.source_label(mark);
            if let Some(date) = date {
                metadata.push_str(" · ");
                metadata.push_str(&date);
            }
            if zotero.is_some() {
                metadata.push_str(" · Zotero");
            }
            if !mark.anchor.quote.trim().is_empty() {
                let quote =
                    crate::process_margin::quote_block(m, &mark.anchor.quote, line_width, 0);
                quote.setFrameOrigin(NSPoint::new(8.0, y));
                y += quote.frame().size.height + 7.0;
                list.addSubview(&quote);
            }
            let note = crate::process_margin::comment_label(m, body, line_width);
            note.setAccessibilityLabel(Some(&ns("过程笔记正文")));
            for row in [note, note_label(m, &metadata, line_width, 10.0, &muted, 2)] {
                row.setSelectable(true);
                row.setFrameOrigin(NSPoint::new(8.0, y));
                y += row.frame().size.height + 4.0;
                list.addSubview(&row);
            }
            let details = button(
                owner,
                "查看详情",
                sel!(openMarginNoteDetail:),
                rect(3.0, y, 81.0, 26.0),
            );
            appearance::toolbar_button(&details);
            details.setContentTintColor(Some(&muted));
            details.setTag(id as isize);
            list.addSubview(&details);
            if can_delete {
                let delete = button(
                    owner,
                    "删除",
                    sel!(deleteMarginAnnotation:),
                    rect(87.0, y, 65.0, 26.0),
                );
                appearance::toolbar_button(&delete);
                appearance::add_icon(&delete, "trash");
                delete.setTag(id as isize);
                list.addSubview(&delete);
            }
            y += 32.0;
            list.addSubview(&appearance::surface(
                m,
                rect(8.0, y, line_width, 1.0),
                &line,
            ));
            y += 11.0;
        }
        if notes.is_empty() {
            let empty = note_label(m, "这页还没有过程笔记。", line_width, 13.0, &muted, 1);
            empty.setFrameOrigin(NSPoint::new(8.0, y + 6.0));
            list.addSubview(&empty);
            y += 38.0;
        }
        let available = (self.reader_workspace.bounds().size.height - 122.0).max(160.0);
        let height = (y + 89.0).clamp(164.0, 420.0).min(available);
        let panel = appearance::bordered_surface(
            m,
            rect(0.0, 0.0, width, height),
            &appearance::color(0xffffff, 0x232b29),
            &line,
            9.0,
        );
        panel.setAccessibilityLabel(Some(&ns("常驻过程笔记")));
        let position = match pages.as_slice() {
            [page] if format == BookFormat::Pdf => format!("第 {} 页", page + 1),
            [_] => "本章".into(),
            _ => "当前页".into(),
        };
        let title = format!("{position}过程笔记 · {}", notes.len());
        let heading = note_label(m, &title, width - 60.0, 14.0, &ink, 1);
        heading.setFont(Some(&NSFont::boldSystemFontOfSize(14.0)));
        heading.setFrameOrigin(NSPoint::new(17.0, height - 38.0));
        panel.addSubview(&heading);
        let close = crate::reading_shelf_rail::icon_button(
            owner,
            sel!(closePinnedProcessNotes:),
            rect(width - 38.0, height - 40.0, 27.0, 30.0),
            "xmark",
            "收起过程笔记",
            &muted,
        );
        panel.addSubview(&close);
        let scroll = crate::reading_shelf_rail::list_scroll(
            m,
            rect(10.0, 39.0, width - 20.0, height - 82.0),
        );
        scroll.setAccessibilityLabel(Some(&ns("本页过程笔记列表")));
        let area = scroll.contentView().bounds().size;
        let span = y.max(area.height);
        list.setFrameSize(NSSize::new(area.width, span));
        crate::reading_shelf_rail::show_shelf_document(&scroll, &list, span, 0.0);
        panel.addSubview(&scroll);
        let all = button(
            owner,
            "全书过程笔记",
            sel!(openBookProcessNotes:),
            rect(13.0, 5.0, 117.0, 29.0),
        );
        appearance::toolbar_button(&all);
        all.setContentTintColor(Some(&ink));
        panel.addSubview(&all);
        if let Some(previous) = self.pinned_notes.take() {
            previous.remove();
        }
        crate::reader_controls::shadow(&panel);
        self.reader_workspace.addSubview(&panel);
        self.pinned_notes = Some(PinnedProcessNotes {
            book: book_id,
            secondary,
            pages,
            text_bounds: None,
            view: panel,
            column: None,
        });
        self.place_pinned_notes();
        Ok(())
    }

    fn place_pinned_notes(&self) {
        let Some(notes) = &self.pinned_notes else {
            return;
        };
        if let Some(column) = &notes.column {
            let pane = self.process_column_pane(notes.secondary);
            let bounds = pane.convertRect_toView(pane.bounds(), Some(&self.reader_workspace));
            let size = column.view.frame().size;
            let frame = rect(
                bounds.origin.x + bounds.size.width - size.width,
                bounds.origin.y,
                size.width,
                size.height,
            );
            if let Some((_, _, _, stamp, _)) = self.margin_snapshot(notes.secondary) {
                let source = self.source_view(notes.secondary);
                let source_viewport = pane.convertRect_toView(source.frame(), None);
                let viewport = self
                    .reader_workspace
                    .convertRect_fromView(source_viewport, None);
                column.update(frame, stamp, viewport, |anchor| {
                    let end =
                        self.process_source_end(notes.secondary, anchor, Some(source_viewport))?;
                    let x = end
                        .x
                        .min(source_viewport.origin.x + source_viewport.size.width - 1.0);
                    let y = end.y.max(source_viewport.origin.y + 1.0);
                    Some(
                        self.reader_workspace
                            .convertPoint_fromView(NSPoint::new(x, y), None),
                    )
                });
            } else {
                column.view.setFrameOrigin(frame.origin);
            }
            return;
        }
        let pane = if notes.secondary {
            &self.compare.view
        } else {
            &self.primary_pane
        };
        let bound = self.reader_workspace.bounds();
        let body = pane.convertRect_toView(pane.bounds(), Some(&self.reader_workspace));
        let size = notes.view.frame().size;
        let x = (body.origin.x + body.size.width - size.width - 40.0)
            .clamp(10.0, (bound.size.width - size.width - 10.0).max(10.0));
        let y = (body.origin.y + body.size.height - size.height - 12.0)
            .clamp(8.0, (bound.size.height - size.height - 8.0).max(8.0));
        let position = NSPoint::new(x, y);
        if notes.view.frame().origin != position {
            notes.view.setFrameOrigin(position);
        }
    }

    fn close_pinned_notes(&mut self) {
        let restore_layout = self.follow_process_notes;
        self.set_follow_process_notes(false);
        if let Some(pinned) = self.pinned_notes.take() {
            pinned.remove();
        }
        if restore_layout {
            self.layout_process_readers();
        }
    }

    fn process_source_end(
        &self,
        secondary: bool,
        anchor: &crate::store::Anchor,
        viewport: Option<NSRect>,
    ) -> Option<NSPoint> {
        self.pane_anchor_rects(secondary, anchor)
            .into_iter()
            .filter(|rect| {
                viewport.is_none_or(|viewport| crate::reader_controls::intersects(*rect, viewport))
            })
            .min_by(|a, b| {
                a.origin.y.total_cmp(&b.origin.y).then_with(|| {
                    (b.origin.x + b.size.width).total_cmp(&(a.origin.x + a.size.width))
                })
            })
            .map(|end| NSPoint::new(end.origin.x + end.size.width + 2.0, end.origin.y - 1.0))
    }

    fn refresh_saved_mark(&mut self, mark: &Mark) -> Result<()> {
        self.margin.invalidate();
        self.compare_margin.invalidate();
        if let Some(notes) = &mut self.pinned_notes
            && self.follow_process_notes
            && notes.book == mark.book_id
            && notes.pages.contains(&mark.anchor.page)
        {
            notes.pages.clear();
        }
        if self
            .current
            .as_ref()
            .is_some_and(|book| book.id == mark.book_id)
        {
            if let Some(epub) = &self.epub {
                if epub.chapter == mark.anchor.page {
                    self.epub_view.highlight(&mark.anchor, mark.color);
                }
            } else {
                self.overlays.remove(&mark.anchor.page);
                self.update_page()?;
            }
        } else if self
            .compare
            .book
            .as_ref()
            .is_some_and(|book| book.id == mark.book_id)
        {
            self.compare.reload_marks(&self.store)?;
        }
        Ok(())
    }

    fn mark(&mut self, kind: MarkKind) -> Result<()> {
        let Quote {
            book_id,
            anchor,
            extra,
        } = self.take_active_quote()?;
        if kind == MarkKind::Excerpt {
            self.set_board_visible(true)?;
            let offset = NSTextInputClient::selectedRange(self.editor.as_super()).location;
            return self.insert_excerpt_segments(&book_id, anchor, extra, offset);
        }
        if !extra.is_empty() {
            let marks = self.store.add_highlight_segments(&book_id, anchor, extra)?;
            for mark in marks {
                self.refresh_saved_mark(&mark)?;
            }
            self.clear_source_selection();
            self.compare.clear_selection();
            self.selected_saved = None;
            self.reading_records_changed();
            self.message("跨页高亮已保存");
            return Ok(());
        }
        if self.compare_active
            && self
                .compare
                .book
                .as_ref()
                .is_some_and(|book| book.id == book_id)
        {
            self.compare.highlight(&self.store, anchor)?;
        } else if self.epub.is_some() {
            let item = self.store.add_mark(&book_id, kind, anchor.clone())?;
            self.epub_view.highlight(&anchor, item.color);
            self.epub_view.clear_selection();
        } else if self.document.is_some() {
            let item = self.store.add_mark(&book_id, kind, anchor)?;
            let viewport = pdf::Viewport::capture(&self.reader);
            self.scan.clear_selection();
            unsafe { self.reader.setCurrentSelection(None) };
            let painting = self
                .overlays
                .get_mut(&item.anchor.page)
                .map_or(pdf::Paint::Rebuild, |layer| {
                    layer.add(&item.anchor, item.color)
                });
            if painting == pdf::Paint::Rebuild {
                self.overlays.remove(&item.anchor.page);
                self.update_page()?;
            }
            if let Some(viewport) = viewport {
                viewport.restore();
            }
            if painting == pdf::Paint::Unpositioned {
                self.selected_saved = None;
                self.reading_records_changed();
                self.message("高亮已保存，原文选区暂未定位。");
                return Ok(());
            }
        }
        self.selected_saved = None;
        self.reading_records_changed();
        self.message("高亮已保存");
        Ok(())
    }

    fn collect_common_excerpt(&mut self) -> Result<()> {
        if self.compare.book.is_none() {
            return Err("请先开启两本书的对照阅读。".into());
        }
        let quote = self.take_active_quote()?;
        let candidates = std::iter::once(quote.anchor)
            .chain(quote.extra)
            .filter(|anchor| {
                !self
                    .paired_placements
                    .iter()
                    .any(|place| place.book == quote.book_id && place.anchor == *anchor)
            })
            .map(|anchor| crate::reading_notes::Placement {
                book: quote.book_id.clone(),
                anchor,
            })
            .collect::<Vec<_>>();
        if self.paired_placements.len() + candidates.len() > 32 {
            return Err("一条共同过程笔记最多包含 32 处原文。".into());
        }
        self.paired_placements.extend(candidates);
        self.clear_source_selection();
        self.compare.clear_selection();
        self.selected_saved = None;
        self.message(&format!("共同选文 · {} 处", self.paired_placements.len()));
        Ok(())
    }

    fn write_common_process(&mut self, owner: &Controller) -> Result<()> {
        if self.show_pending_process_note(owner)? {
            return Ok(());
        }
        let Some(first) = self.paired_placements.first() else {
            return Err("请先把两册的原文分别加入共同选文。".into());
        };
        if !self.paired_placements.iter().any(|p| p.book != first.book) {
            return Err("请再从另一本书加入一处原文。".into());
        }
        let draft = NoteDraft {
            continuous_passage: false,
            source: first.book.clone(),
            anchor: first.anchor.clone(),
            extra: self.paired_placements[1..].to_vec(),
            reason: String::new(),
            mark_id: None,
            body: String::new(),
        };
        self.store.save_process_draft(&draft)?;
        self.paired_placements.clear();
        self.show_process_editor(owner, draft, false);
        Ok(())
    }

    fn write_process_note(&mut self, owner: &Controller) -> Result<()> {
        if self.show_pending_process_note(owner)? {
            return Ok(());
        }
        let quote = self.take_active_quote()?;
        self.show_process_editor(
            owner,
            NoteDraft {
                continuous_passage: !quote.extra.is_empty(),
                extra: quote
                    .extra
                    .into_iter()
                    .map(|anchor| crate::reading_notes::Placement {
                        book: quote.book_id.clone(),
                        anchor,
                    })
                    .collect(),
                reason: String::new(),
                source: quote.book_id,
                anchor: quote.anchor,
                mark_id: None,
                body: String::new(),
            },
            false,
        );
        Ok(())
    }

    fn show_process_editor(&mut self, owner: &Controller, draft: NoteDraft, restored: bool) {
        let chapter = self
            .store
            .pdf_chapter_at(&draft.source, draft.anchor.page)
            .ok()
            .flatten();
        let editor = ProcessEditor::new(
            owner,
            draft,
            restored,
            chapter.as_ref().map(|chapter| chapter.title.as_str()),
        );
        editor.show();
        self.process_editor = Some(editor);
    }

    fn show_pending_process_note(&mut self, owner: &Controller) -> Result<bool> {
        if let Some(editor) = &self.process_editor {
            editor.show();
            return Ok(true);
        }
        if let Some(draft) = self.store.process_draft()? {
            self.show_process_editor(owner, draft, true);
            return Ok(true);
        }
        Ok(false)
    }

    fn resume_process_note(&mut self, owner: &Controller) -> Result<()> {
        if !self.show_pending_process_note(owner)? {
            self.message("没有未完成的过程笔记。");
        }
        Ok(())
    }

    fn insert_source_excerpt(&mut self, source: &str, anchor: Anchor, offset: usize) -> Result<()> {
        self.insert_excerpt_segments(source, anchor, Vec::new(), offset)
    }

    fn insert_excerpt_segments(
        &mut self,
        source: &str,
        anchor: Anchor,
        extra: Vec<Anchor>,
        offset: usize,
    ) -> Result<()> {
        if NSTextInputClient::hasMarkedText(self.editor.as_super()) {
            return Err("请先完成当前选词。".into());
        }
        let book = self.current.as_ref().ok_or("请先打开一本书。")?;
        let range = NSRange::new(offset, 0);
        let storage = self.editor.storage();
        if offset > storage.length()
            || !self
                .editor
                .shouldChangeTextInRange_replacementString(range, Some(&ns("￼")))
        {
            return Err("无法在当前光标位置插入摘录。".into());
        }
        let mut citation = Citation::reading(
            0,
            std::iter::once(&anchor)
                .chain(extra.iter())
                .map(|part| part.quote.as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
        );
        let item = self
            .store
            .add_excerpt(&book.id, source, anchor, extra, |id| {
                let mut stored = citation.clone();
                stored.id = id;
                let attachment = board::attachment(stored, self.editor.mtm());
                board::proposed_edit(&storage, range, &attachment)
            })?;
        citation.id = item.id;
        let citation = board::attachment(citation, self.editor.mtm());
        storage.replaceCharactersInRange_withAttributedString(range, &citation);
        self.editor.setSelectedRange(NSRange::new(offset + 1, 0));
        self.editor.didChangeText();
        if book.id == source {
            self.clear_source_selection();
        } else {
            self.compare.clear_selection();
        }
        self.reading_records_changed();
        self.draft_due.clear();
        self.reader_host().makeFirstResponder(Some(&self.editor));
        self.message("摘录已插入");
        Ok(())
    }

    fn insert_existing_excerpt(&mut self, book: &str, mark: &Mark, offset: usize) -> Result<()> {
        if self.composing_reading_note() {
            return Err("请先完成当前选词。".into());
        }
        let range = NSRange::new(offset, 0);
        let storage = self.editor.storage();
        if offset > storage.length()
            || !self
                .editor
                .shouldChangeTextInRange_replacementString(range, Some(&ns("￼")))
        {
            return Err("无法在当前光标位置插入摘录。".into());
        }
        let label = board::first_label(&mark.anchor.quote);
        let citation = board::attachment(Citation::reading(mark.id, label), self.editor.mtm());
        self.store
            .draft(book, &board::proposed_edit(&storage, range, &citation)?)?;
        storage.replaceCharactersInRange_withAttributedString(range, &citation);
        self.editor.didChangeText();
        self.editor.setSelectedRange(NSRange::new(offset + 1, 0));
        self.draft_due.clear();
        self.message("摘录已插入");
        Ok(())
    }

    fn reading_records_changed(&mut self) {
        if let Some(records) = &mut self.reading_records {
            records.refresh_when_visible();
        }
    }

    fn preview_connection(&mut self, owner: &Controller, id: i64, bounds: NSRect) -> Result<()> {
        self.close_preview();
        owner.close_navigation();
        let saved = self.store.connection(id, None)?;
        let m = owner.mtm();
        let width = 386.0;
        let pane = appearance::surface(
            m,
            rect(0.0, 0.0, width, 397.0),
            &crate::reader_header::note_paper(),
        );
        let title = NSTextField::labelWithString(&ns(saved.draft.display_title()), m);
        title.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(15.0)));
        title.setFrame(rect(13.0, 362.0, 358.0, 24.0));
        pane.addSubview(&title);

        let scroll = NSScrollView::initWithFrame(m.alloc(), rect(10.0, 45.0, 366.0, 310.0));
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        let clip = scroll.contentView();
        let w = clip.bounds().size.width;
        let list = crate::reading_shelf_rail::ShelfList::new(m, NSSize::ZERO);
        let mut y = 4.0;
        let ordered = if saved.draft.occurrences.is_empty() {
            saved.draft.sources.clone()
        } else {
            saved
                .draft
                .occurrences
                .iter()
                .map(|part| part.mark)
                .collect()
        };
        for (index, source) in ordered.into_iter().enumerate() {
            let Some(mark) = self.store.reading_mark(source)? else {
                continue;
            };
            let place = self.source_label(&mark);
            let title = self
                .books
                .iter()
                .find(|b| b.id == mark.book_id)
                .map_or("", |b| b.title.as_str());
            let label = format!("{}  《{title}》 · {place}", index + 1);
            let caption = crate::process_margin::note_label(
                m,
                &label,
                w - 102.0,
                11.0,
                &crate::reader_header::muted(),
                1,
            );
            caption.setFrameOrigin(NSPoint::new(5.0, y));
            list.addSubview(&caption);
            let jump = button(
                owner,
                "回到原文",
                sel!(openInlineRelationSource:),
                rect(w - 88.0, y - 2.0, 80.0, 24.0),
            );
            appearance::toolbar_button(&jump);
            jump.setTag(mark.id as isize);
            list.addSubview(&jump);
            y += 24.0;
            let quote = crate::process_margin::quote_block(m, &mark.anchor.quote, w - 12.0, 0);
            quote.setFrameOrigin(NSPoint::new(5.0, y));
            y += quote.frame().size.height + 10.0;
            list.addSubview(&quote);
        }
        let explanation = crate::process_margin::note_label(
            m,
            "我写的联系",
            w - 12.0,
            11.0,
            &crate::reader_header::muted(),
            1,
        );
        explanation.setFrameOrigin(NSPoint::new(5.0, y + 3.0));
        list.addSubview(&explanation);
        y += explanation.frame().size.height + 7.0;
        let text = crate::process_margin::note_label(
            m,
            &saved.draft.body,
            w - 12.0,
            14.0,
            &crate::reader_header::ink(),
            0,
        );
        text.setSelectable(true);
        text.setFrameOrigin(NSPoint::new(5.0, y));
        y += text.frame().size.height + 8.0;
        list.addSubview(&text);
        list.setFrameSize(NSSize::new(w, y.max(clip.bounds().size.height)));
        scroll.setDocumentView(Some(&list));
        clip.scrollToPoint(NSPoint::ZERO);
        scroll.reflectScrolledClipView(&clip);
        pane.addSubview(&scroll);
        let date = NSTextField::labelWithString(&ns(&timestamp(saved.saved_at)), m);
        date.setTextColor(Some(&crate::reader_header::muted()));
        date.setFrame(rect(12.0, 12.0, 230.0, 23.0));
        pane.addSubview(&date);
        let edit = button(
            owner,
            "编辑联系",
            sel!(editInlineConnection:),
            rect(266.0, 9.0, 105.0, 28.0),
        );
        appearance::toolbar_button(&edit);
        edit.setTag(id as isize);
        pane.addSubview(&edit);
        let content = NSViewController::new(m);
        content.setView(&pane);
        let popover = NSPopover::new(m);
        popover.setContentViewController(Some(&content));
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(NSSize::new(width, 397.0));
        popover.showRelativeToRect_ofView_preferredEdge(bounds, &self.editor, NSRectEdge::MinX);
        *owner.ivars().navigation.borrow_mut() = Some(popover);
        Ok(())
    }

    fn choose_inline_connection(&mut self, owner: &Controller) -> Result<()> {
        self.flush_connection_draft()?;
        if self.store.connection_draft()?.is_some() {
            self.end_inline_selection();
            return self.show_connection(owner, None);
        }
        if let Some(picks) = self.relation_picks.clone() {
            if picks.len() < 2 {
                self.end_inline_selection();
                return Ok(());
            }
            let current = board::reading_occurrences(self.editor.storage());
            let offset = picks
                .iter()
                .filter_map(|pick| {
                    current
                        .iter()
                        .find(|(citation, _)| {
                            citation.instance.as_ref() == Some(&pick.instance)
                                && citation.id == pick.mark
                        })
                        .map(|(_, offset)| offset + 1)
                })
                .collect::<Vec<_>>();
            if offset.len() != picks.len() {
                self.end_inline_selection();
                return Err("部分摘录已从正文移开，请重新选择。".into());
            }
            self.collect_flags(owner);
            self.flush_draft()?;
            let book = self.current.as_ref().ok_or("请先打开一本书。")?.id.clone();
            // Loading earlier notes assigns deterministic instance IDs to old
            // attachments. Persist those IDs before storing a relation draft.
            self.store
                .draft(&book, &board::encode(self.editor.storage())?)?;
            let note = crate::reading_boards::active(&self.store.db, &book)?;
            let sources = picks
                .iter()
                .map(|pick| pick.mark)
                .fold(Vec::new(), |mut seen, id| {
                    if !seen.contains(&id) {
                        seen.push(id);
                    }
                    seen
                });
            let draft = ConnectionDraft {
                book,
                sources,
                location: Some(crate::connections::BoardLocation { note }),
                occurrences: picks,
                ..ConnectionDraft::default()
            };
            let insertion = offset
                .into_iter()
                .max()
                .map(|offset| (offset, self.editor.edit_generation()));
            self.end_inline_selection();
            self.store.keep_connection_draft(&draft)?;
            return self.present_connection(owner, draft, insertion, false);
        }
        if board::reading_occurrences(self.editor.storage()).len() < 2 {
            return Err("先把至少两处原文引用放进这篇笔记。".into());
        }
        self.close_preview();
        self.relation_picks = Some(Vec::new());
        self.board_relation.setTitle(&ns("取消选文"));
        self.message("依次点击正文中要联系的摘录");
        Ok(())
    }

    fn pick_inline_excerpt(&mut self, cite: Citation, range: NSRange) -> Result<()> {
        let Some(instance) = cite.instance else {
            return Ok(());
        };
        let Some(picks) = &mut self.relation_picks else {
            return Ok(());
        };
        let Some(layout) = (unsafe { self.editor.layoutManager() }) else {
            return Ok(());
        };
        if let Some(index) = picks.iter().position(|pick| pick.instance == instance) {
            picks.remove(index);
            unsafe {
                layout.removeTemporaryAttribute_forCharacterRange(
                    NSBackgroundColorAttributeName,
                    range,
                );
            }
        } else if picks.len() < crate::connections::MAX_SOURCES {
            picks.push(crate::connections::Occurrence {
                instance,
                mark: cite.id,
            });
            unsafe {
                layout.addTemporaryAttribute_value_forCharacterRange(
                    NSBackgroundColorAttributeName,
                    &appearance::color(0xdcebdd, 0x426451),
                    range,
                );
            }
        }
        self.board_relation.setTitle(&ns(&if picks.len() < 2 {
            "取消选文".into()
        } else {
            format!("写联系 · {}", picks.len())
        }));
        Ok(())
    }

    fn end_inline_selection(&mut self) {
        if self.relation_picks.take().is_some() {
            if let Some(layout) = unsafe { self.editor.layoutManager() } {
                unsafe {
                    layout.removeTemporaryAttribute_forCharacterRange(
                        NSBackgroundColorAttributeName,
                        NSRange::new(0, self.editor.storage().length()),
                    );
                }
            }
            self.board_relation.setTitle(&ns("梳理联系"));
        }
    }

    fn show_connection(&mut self, owner: &Controller, id: Option<i64>) -> Result<()> {
        self.flush_connection_draft()?;
        let pending = self.store.connection_draft()?;
        if let Some(view) = &mut self.connection_editor {
            if pending.is_some() || view.read().is_ok_and(|draft| draft.id == id) {
                view.show();
                if pending.as_ref().is_some_and(|draft| draft.id != id) {
                    view.message("先继续上次的联系草稿。");
                }
                return Ok(());
            }
        }
        if let Some(editor) = self.connection_editor.take() {
            editor.close(owner);
        }
        if let Some(draft) = pending {
            return self.present_connection(owner, draft, None, true);
        }
        if let Some(id) = id {
            let mut draft = self.store.connection(id, None)?.draft;
            draft.reason.clear();
            return self.present_connection(owner, draft, None, false);
        }
        let book = self
            .current
            .as_ref()
            .ok_or("请先在笔记板插入要梳理的摘录。")?;
        let citations = board::reading_citations(self.editor.storage());
        if citations
            .iter()
            .map(|(id, _)| id)
            .collect::<HashSet<_>>()
            .len()
            < 2
        {
            return Err("先把至少两段原文摘录到这块笔记板。".into());
        }
        let selection = NSTextInputClient::selectedRange(self.editor.as_super());
        let end = selection
            .location
            .saturating_add(selection.length)
            .min(self.editor.storage().length());
        let mut selected = HashSet::new();
        let sources = citations
            .iter()
            .filter_map(|&(id, offset)| {
                (offset >= selection.location && offset < end && selected.insert(id)).then_some(id)
            })
            .take(crate::connections::MAX_SOURCES)
            .collect();
        let draft = ConnectionDraft {
            book: book.id.clone(),
            sources,
            location: Some(crate::connections::BoardLocation {
                note: crate::reading_boards::active(&self.store.db, &book.id)?,
            }),
            ..ConnectionDraft::default()
        };
        self.present_connection(
            owner,
            draft,
            Some((end, self.editor.edit_generation())),
            false,
        )
    }

    fn present_connection(
        &mut self,
        owner: &Controller,
        draft: ConnectionDraft,
        insertion: Option<(usize, u64)>,
        restored: bool,
    ) -> Result<()> {
        if !self
            .current
            .as_ref()
            .is_some_and(|book| book.id == draft.book)
        {
            self.open_library_book(owner, &draft.book)?;
        }
        if let Some(location) = &draft.location {
            self.switch_reading_board(owner.mtm(), location.note)?;
        }
        let sources = if draft.occurrences.is_empty() {
            let mut ordered = draft.sources.clone();
            ordered.extend(
                board::reading_citations(self.editor.storage())
                    .into_iter()
                    .map(|(id, _)| id),
            );
            if let Some(id) = draft.id {
                ordered.extend(self.store.connection_source_history(id)?);
            }
            let mut seen = HashSet::new();
            let mut sources = Vec::new();
            for id in ordered.into_iter().filter(|id| seen.insert(*id)) {
                if let Some(mark) = self.store.reading_mark(id)? {
                    let mut label = self.source_label(&mark);
                    if mark.book_id == draft.book
                        && let Some(book) = self.current.as_ref()
                    {
                        label = format!("《{}》 · {label}", book.title);
                    }
                    sources.push(connection_view::Source {
                        id,
                        label,
                        quote: mark.anchor.quote,
                    });
                }
            }
            sources
        } else {
            let mut sources = Vec::new();
            for (index, reference) in draft.occurrences.iter().enumerate() {
                if let Some(mark) = self.store.reading_mark(reference.mark)? {
                    sources.push(connection_view::Source {
                        id: mark.id,
                        label: format!("{}. {}", index + 1, self.source_label(&mark)),
                        quote: mark.anchor.quote,
                    });
                }
            }
            sources
        };
        let mut view = ConnectionView::new(owner, draft, sources, insertion, restored);
        view.metadata(&self.store)?;
        view.show();
        self.connection_editor = Some(view);
        Ok(())
    }

    fn save_open_connection(&mut self, owner: &Controller) -> Result<()> {
        let Some(editor) = &mut self.connection_editor else {
            return Ok(());
        };
        let insertion = editor.insertion;
        let draft = editor.read()?;
        editor.flush(&self.store)?;
        let id = if draft.id.is_some() {
            self.store.revise_connection(&draft)?
        } else {
            self.insert_board_connection(owner, &draft, insertion)?
        };
        if let Some(editor) = self.connection_editor.take() {
            editor.close(owner);
        }
        owner.ivars().connection_changed.set(false);
        let mut saved = self.store.connection(id, None)?.draft;
        saved.reason.clear();
        self.present_connection(owner, saved, None, false)?;
        if let Some(editor) = &self.connection_editor {
            editor.message("联系已保存");
        }
        Ok(())
    }

    fn insert_board_connection(
        &mut self,
        owner: &Controller,
        draft: &ConnectionDraft,
        insertion: Option<(usize, u64)>,
    ) -> Result<i64> {
        self.collect_flags(owner);
        if !self
            .current
            .as_ref()
            .is_some_and(|book| book.id == draft.book)
        {
            self.open_library_book(owner, &draft.book)?;
        }
        if NSTextInputClient::hasMarkedText(self.editor.as_super()) {
            return Err("请先完成笔记板里正在输入的文字。".into());
        }
        let current_note = crate::reading_boards::active(&self.store.db, &draft.book)?;
        if let Some(location) = &draft.location {
            if location.note != current_note {
                return Err("这条联系属于另一篇笔记。请重新打开联系草稿。".into());
            }
        } else if !draft.sources.iter().all(|id| {
            board::reading_citations(self.editor.storage())
                .iter()
                .any(|(candidate, _)| candidate == id)
        }) {
            return Err("旧草稿的所属笔记需要核对。请回到包含这些摘录的笔记再继续。".into());
        }
        let storage = self.editor.storage();
        let offset = if !draft.occurrences.is_empty() {
            let current = board::reading_occurrences(storage);
            draft
                .occurrences
                .iter()
                .map(|pick| {
                    current
                        .iter()
                        .find(|(cite, _)| {
                            cite.instance.as_ref() == Some(&pick.instance) && cite.id == pick.mark
                        })
                        .map(|(_, index)| index + 1)
                        .ok_or("摘录的位置已改变，请先核对正文。")
                })
                .collect::<std::result::Result<Vec<_>, _>>()?
                .into_iter()
                .max()
                .unwrap_or(0)
        } else {
            insertion
                .filter(|&(_, change)| change == self.editor.edit_generation())
                .map_or(storage.length(), |(offset, _)| offset.min(storage.length()))
        };
        let range = NSRange::new(offset, 0);
        if !self
            .editor
            .shouldChangeTextInRange_replacementString(range, Some(&ns("￼")))
        {
            return Err("无法在笔记板插入摘录联系。".into());
        }
        let label = draft.display_title().to_owned();
        let make_citation =
            |id| board::attachment(Citation::connection(id, label.clone()), owner.mtm());
        let id = self.store.create_connection(draft, |id| {
            board::proposed_edit(&storage, range, &make_citation(id))
        })?;
        storage.replaceCharactersInRange_withAttributedString(range, &make_citation(id));
        self.editor.setSelectedRange(NSRange::new(offset + 1, 0));
        self.editor.didChangeText();
        self.draft_due.clear();
        owner.ivars().text_changed.set(false);
        Ok(id)
    }

    fn choose_connection_question(&mut self, owner: &Controller) -> Result<()> {
        let Some((connection, question)) = self
            .connection_editor
            .as_ref()
            .and_then(ConnectionView::chosen_question)
        else {
            return Ok(());
        };
        if let Some(question)=question {
            return self.show_card_question(owner,question)
        }
        if !crate::cross_picker::choose_backlinks(owner.mtm(),&self.store,crate::backlinks::Owner::Connection(connection))? {
            return Ok(())
        }
        if let Some(editor) = &mut self.connection_editor {
            editor.metadata(&self.store)?;
            editor.message("已关联问题");
        }
        if let Some(questions) = &mut self.questions {
            questions.update_links(&self.store)?;
        }
        Ok(())
    }

    fn rehearsal_excerpts(&self) -> Result<Vec<Mark>> {
        let book = self.current.as_ref().ok_or("missing active book")?;
        let mut excerpts = self.store.excerpts(&book.id)?;
        let body = board::encode(self.editor.storage())?;
        let (_, references) =
            board::decode(&body, &NSFont::systemFontOfSize(16.0), self.editor.mtm())?;
        let mut known: HashSet<_> = excerpts.iter().map(|mark| mark.id).collect();
        for id in references {
            if known.insert(id)
                && let Some(mark) = self.store.excerpt(id)?
            {
                excerpts.push(mark);
            }
        }
        Ok(excerpts)
    }

    fn source_label(&self, mark: &Mark) -> String {
        let page = mark.anchor.page;
        let pdf_location = || {
            self.store
                .pdf_chapter_at(&mark.book_id, page)
                .ok()
                .flatten()
                .map_or_else(
                    || format!("第 {} 页", page + 1),
                    |chapter| format!("{} · 第 {} 页", chapter.title, page + 1),
                )
        };
        if self
            .current
            .as_ref()
            .is_some_and(|book| book.id == mark.book_id)
        {
            return self
                .epub
                .as_ref()
                .and_then(|session| session.book.chapters.get(page))
                .map(|chapter| chapter.title.clone())
                .unwrap_or_else(pdf_location);
        }
        let source = self.books.iter().find(|book| book.id == mark.book_id);
        let title = source.map_or("原文", |book| book.title.as_str());
        let location = if self
            .compare
            .book
            .as_ref()
            .is_some_and(|book| book.id == mark.book_id)
        {
            self.compare.chapter_title(page).map(str::to_owned)
        } else {
            None
        }
        .unwrap_or_else(|| {
            if source.is_some_and(|book| book.format == BookFormat::Epub) {
                format!("第 {} 节", page + 1)
            } else {
                pdf_location()
            }
        });
        format!("{title} · {location}")
    }

    fn open_search(&mut self, owner: &Controller) -> Result<()> {
        let book = if self.compare_active {
            self.compare.book.as_ref()
        } else {
            None
        }
        .or(self.current.as_ref())
        .ok_or("请先打开一本书。")?
        .clone();
        if self
            .search_panel
            .as_ref()
            .is_some_and(|panel| panel.book.id != book.id)
        {
            self.close_search();
        }
        let mtm = owner.mtm();
        let panel = self.search_panel.get_or_insert_with(|| {
            let is_pdf = book.format == BookFormat::Pdf;
            let scan_row = if is_pdf { 34.0 } else { 0.0 };
            let view = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 462.0, 322.0 + scan_row));
            let query =
                NSTextField::initWithFrame(mtm.alloc(), rect(12.0, 284.0 + scan_row, 358.0, 25.0));
            query.setPlaceholderString(Some(&ns(&format!("查找《{}》", book.title))));
            unsafe {
                query.setTarget(Some(owner));
                query.setAction(Some(sel!(submitBookSearch:)));
            }
            view.addSubview(&query);
            view.addSubview(&button(
                owner,
                "查找",
                sel!(submitBookSearch:),
                rect(375.0, 283.0 + scan_row, 76.0, 27.0),
            ));
            let status = NSTextField::labelWithString(
                &ns(if is_pdf {
                    "可查正文与已识别的扫描页。"
                } else {
                    ""
                }),
                mtm,
            );
            status.setFrame(rect(13.0, 254.0 + scan_row, 437.0, 21.0));
            status.setTextColor(Some(&NSColor::secondaryLabelColor()));
            view.addSubview(&status);
            let scan_controls = is_pdf.then(|| {
                let message = NSTextField::labelWithString(&ns(""), mtm);
                message.setFrame(rect(13.0, 257.0, 290.0, 22.0));
                message.setTextColor(Some(&NSColor::secondaryLabelColor()));
                view.addSubview(&message);
                let control = button(
                    owner,
                    "识别扫描页",
                    sel!(toggleBookScan:),
                    rect(309.0, 254.0, 142.0, 28.0),
                );
                view.addSubview(&control);
                (message, control)
            });
            let results = NSScrollView::initWithFrame(mtm.alloc(), rect(12.0, 12.0, 438.0, 238.0));
            results.setHasVerticalScroller(true);
            results.setAutohidesScrollers(true);
            view.addSubview(&results);
            let content = NSViewController::new(mtm);
            content.setView(&view);
            let popover = NSPopover::new(mtm);
            popover.setContentViewController(Some(&content));
            popover.setBehavior(NSPopoverBehavior::Transient);
            popover.setContentSize(view.frame().size);
            SearchPanel {
                popover,
                query,
                status,
                results,
                job: None,
                hits: Vec::new(),
                book,
                submitted: None,
                refresh_pending: false,
                scan_controls,
            }
        });
        panel.popover.showRelativeToRect_ofView_preferredEdge(
            self.search_button.bounds(),
            &self.search_button,
            NSRectEdge::MinY,
        );
        if let Some(window) = panel.query.window() {
            window.makeFirstResponder(Some(&panel.query));
        }
        self.update_book_scan_controls();
        Ok(())
    }

    fn submit_search(&mut self) -> Result<()> {
        let panel = self.search_panel.as_ref().ok_or("请先打开书内查找。")?;
        let text = panel
            .query
            .currentEditor()
            .map(|editor| editor.string())
            .unwrap_or_else(|| panel.query.stringValue())
            .to_string();
        self.start_book_search(text, false)
    }

    fn start_book_search(&mut self, text: String, refreshing: bool) -> Result<()> {
        let panel = self.search_panel.as_mut().ok_or("请先打开书内查找。")?;
        panel.job = None;
        panel.refresh_pending = false;
        if !refreshing {
            panel.hits.clear();
            panel.results.setDocumentView(None);
        }
        match search::Job::start(search::Request {
            path: self.store.book_path(&panel.book.id, panel.book.format)?,
            profile: self.root.clone(),
            book: panel.book.id.clone(),
            query: text.clone(),
        }) {
            Ok(job) => {
                panel.job = Some(job);
                panel.submitted = Some(text);
                panel.status.setStringValue(&ns(if refreshing {
                    "正在更新结果…"
                } else {
                    "正在查找…"
                }));
            }
            Err(error) => {
                if !refreshing {
                    panel.submitted = None;
                }
                panel.status.setStringValue(&ns(&error.to_string()));
            }
        }
        Ok(())
    }

    fn poll_search(&mut self, owner: &Controller) {
        let pending = self
            .search_panel
            .as_ref()
            .filter(|panel| panel.refresh_pending && panel.job.is_none())
            .and_then(|panel| panel.submitted.clone());
        if let Some(text) = pending
            && let Err(error) = self.start_book_search(text, true)
        {
            self.message(&error.to_string());
        }
        let Some(panel) = self.search_panel.as_mut() else {
            return;
        };
        let Some(result) = panel.job.as_ref().and_then(search::Job::poll) else {
            return;
        };
        panel.job = None;
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                panel.status.setStringValue(&ns(&error.to_string()));
                return;
            }
        };
        let mut message = if report.deadline_reached {
            format!("已查找部分内容 · 找到 {} 处", report.hits.len())
        } else if report.truncated {
            format!("显示前 {} 条结果", report.hits.len())
        } else if report.hits.is_empty() {
            "没有找到匹配的原文".into()
        } else {
            format!("找到 {} 处", report.hits.len())
        };
        if report.skipped > 0 {
            message.push_str(&if panel.book.format == BookFormat::Pdf {
                format!(" · {} 页未识别或无法读取", report.skipped)
            } else {
                format!(" · {} 章无法读取", report.skipped)
            });
        }
        panel.status.setStringValue(&ns(&message));
        let mtm = owner.mtm();
        let row_height = 31.0;
        let height = (report.hits.len() as f64 * row_height).max(238.0);
        let rows = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 420.0, height));
        let primary = self
            .current
            .as_ref()
            .is_some_and(|book| book.id == panel.book.id);
        for (index, hit) in report.hits.iter().enumerate() {
            let page = hit.anchor.page;
            let location = (if primary {
                self.epub
                    .as_ref()
                    .and_then(|session| session.book.chapters.get(page))
                    .map(|chapter| chapter.title.as_str())
            } else {
                self.compare.chapter_title(page)
            })
            .map(str::to_owned)
            .unwrap_or_else(|| format!("第 {} 页", page + 1));
            let label = format!("{location} · {}", hit.context);
            let row = button(
                owner,
                &label,
                sel!(openSearchResult:),
                rect(0.0, height - (index + 1) as f64 * row_height, 420.0, 28.0),
            );
            row.setAlignment(NSTextAlignment::Left);
            row.setToolTip(Some(&ns(&label)));
            row.setTag(index as isize);
            rows.addSubview(&row);
        }
        panel.hits = report.hits;
        panel.results.setDocumentView(Some(&rows));
        let clip = panel.results.contentView();
        clip.scrollToPoint(NSPoint::new(
            0.0,
            (height - clip.bounds().size.height).max(0.0),
        ));
        panel.results.reflectScrolledClipView(&clip);
    }

    fn toggle_book_scan(&mut self) -> Result<()> {
        if let Some(active) = self.book_scan.take() {
            let id = active.book.clone();
            drop(active);
            self.finish_book_scan(id, "已停止，完成的页面可以继续查找。".into());
            return Ok(());
        }
        let Some(panel) = &self.search_panel else {
            return Ok(());
        };
        if panel.book.format != BookFormat::Pdf {
            return Ok(());
        }
        match book_scan::Job::start(
            self.root.clone(),
            panel.book.id.clone(),
            panel.book.title.clone(),
        ) {
            Ok(job) => {
                self.book_scan = Some(job);
                self.scan_notice = None;
            }
            Err(error) => {
                self.scan_notice = Some((panel.book.id.clone(), error.to_string()));
            }
        }
        self.update_book_scan_controls();
        Ok(())
    }

    fn poll_book_scan(&mut self) {
        let Some(active) = &self.book_scan else {
            return;
        };
        if let Some(outcome) = active.outcome() {
            let id = active.book.clone();
            self.book_scan = None;
            self.finish_book_scan(
                id,
                outcome.map_or_else(|error| error, book_scan::Progress::completed),
            );
        } else {
            self.update_book_scan_controls();
        }
    }

    fn finish_book_scan(&mut self, id: String, message: String) {
        if let Some(panel) = &mut self.search_panel
            && panel.book.id == id
        {
            panel.refresh_pending = panel.submitted.is_some();
        }
        self.scan_notice = Some((id, message));
        self.update_book_scan_controls();
    }

    fn update_book_scan_controls(&self) {
        let Some(panel) = &self.search_panel else {
            return;
        };
        let Some((status, button)) = &panel.scan_controls else {
            return;
        };
        let (text, action) = if let Some(active) = &self.book_scan {
            let progress = active.progress().running();
            (
                if active.book == panel.book.id {
                    progress
                } else {
                    format!("《{}》 · {progress}", active.title)
                },
                "停止识别",
            )
        } else {
            (
                self.scan_notice
                    .as_ref()
                    .filter(|(id, _)| *id == panel.book.id)
                    .map_or_else(String::new, |(_, text)| text.clone()),
                "识别扫描页",
            )
        };
        let text = ns(&text);
        if status.stringValue() != text {
            status.setStringValue(&text);
            status.setToolTip(Some(&text));
        }
        let action = ns(action);
        if button.title() != action {
            button.setTitle(&action);
        }
    }

    fn open_search_result(&mut self, tag: isize) -> Result<()> {
        let panel = self.search_panel.as_ref().ok_or("请先打开书内查找。")?;
        let hit = panel.hits.get(tag as usize).ok_or("这条结果已不可用。")?;
        let anchor = hit.anchor.clone();
        let book = panel.book.id.clone();
        panel.popover.close();
        self.reveal_source(&book, &anchor)
    }

    fn close_search(&mut self) {
        if let Some(panel) = self.search_panel.take() {
            panel.popover.close();
        }
    }

    fn rehearsal_wait_for_search(&mut self, owner: &Controller) -> Result<()> {
        let start = Instant::now();
        loop {
            self.poll_search(owner);
            let panel = self.search_panel.as_ref().ok_or("missing search popover")?;
            if panel.job.is_none() {
                return Ok(());
            }
            if start.elapsed() > Duration::from_secs(7) {
                return Err("search worker did not finish within the smoke test budget".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.035));
        }
    }

    fn reveal(&mut self, mark: &Mark) -> Result<()> {
        if mark.anchor.start == i32::MAX as usize
            && self
                .current
                .as_ref()
                .is_some_and(|book| book.id == mark.book_id)
        {
            if self.epub.is_some() {
                self.load_epub_chapter(mark.anchor.page, None)?;
                self.message("已到原章节，原文范围需要核对。");
            } else {
                self.go_to_page(mark.anchor.page)?;
                self.message("已到原页，原文范围需要核对。");
            }
            return Ok(());
        }
        self.reveal_source(&mark.book_id, &mark.anchor)
    }

    fn reveal_source(&mut self, source: &str, anchor: &Anchor) -> Result<()> {
        if !self.current.as_ref().is_some_and(|book| book.id == source) {
            self.open_comparison(source)?;
            self.compare_active = true;
            return self.compare.reveal(&self.store, anchor);
        }
        self.compare_active = false;
        self.track_jump(|s|s.reveal_anchor(anchor))
    }

    fn reveal_anchor(&mut self, anchor: &Anchor) -> Result<()> {
        if let Some(session) = &self.epub {
            if session.chapter != anchor.page {
                self.load_epub_chapter(anchor.page, None)?;
            }
            self.epub_view.reveal(anchor)?;
            self.update_epub_page_field();
            return self.persist_position();
        }
        let doc = self.document.as_ref().ok_or("请先打开一本 PDF。")?;
        self.scan.reveal(doc, &self.reader, anchor)
    }

    fn reveal_at_insertion_point(&mut self, owner: &Controller) -> Result<()> {
        let offset = NSTextInputClient::selectedRange(self.editor.as_super()).location;
        let storage = self.editor.storage();
        let (cite, range) = board::citation_at(&storage, offset)
            .or_else(|| {
                offset
                    .checked_sub(1)
                    .and_then(|i| board::citation_at(&storage, i))
            })
            .ok_or("请把光标放在正文中的引用旁。")?;
        if let Some(FoundMaterial::Connection(id)) = cite.target {
            return self.show_connection(owner, Some(id));
        }
        self.show_citation(owner, cite, range, self.editor.visibleRect())
    }

    fn show_citation(
        &mut self,
        owner: &Controller,
        cite: Citation,
        range: NSRange,
        location: NSRect,
    ) -> Result<()> {
        self.show_reading_preview(owner, cite.id, Some((cite.label, range, location)))
    }

    fn show_reading_preview(
        &mut self,
        owner: &Controller,
        id: i64,
        inline: Option<(String, NSRange, NSRect)>,
    ) -> Result<()> {
        self.show_reading_preview_at(owner, id, inline, None)
    }

    fn show_reading_preview_at(
        &mut self,
        owner: &Controller,
        id: i64,
        inline: Option<(String, NSRange, NSRect)>,
        anchor: Option<&NSView>,
    ) -> Result<()> {
        self.close_preview();
        let mark = self.store.reading_mark(id)?.ok_or("找不到这条阅读记录。")?;
        let note = self.store.process_note(id)?;
        let zotero = self.store.zotero_annotation(id)?;
        let comment = note.as_ref().map(|note| note.body.as_str()).or_else(|| {
            zotero
                .as_ref()
                .map(|note| note.comment.as_str())
                .filter(|body| !body.trim().is_empty())
        });
        let mtm = owner.mtm();
        let height = if comment.is_some() {
            if inline.is_some() { 414.0 } else { 378.0 }
        } else if inline.is_some() {
            226.0
        } else {
            199.0
        };
        let related = if note.is_some() {
            self.store
                .process_note_places(id)?
                .into_iter()
                .filter(|mark| mark.id != id)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let height = height + if related.is_empty() { 0.0 } else { 31.0 };
        let keyword_space = if inline.is_some() { 30.0 } else { 0.0 };
        let height = height + keyword_space;
        let panel = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 458.0, height));
        let location = self.source_label(&mark);
        let heading = if zotero.is_some() {
            format!("Zotero · {location}")
        } else {
            location
        };
        let label = NSTextField::labelWithString(&ns(&heading), mtm);
        label.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        label.setFrame(rect(14.0, height - 32.0, 322.0, 20.0));
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        let destinations=button(owner,"引用去向",sel!(showDestinations:),rect(345.0,height-37.0,99.0,27.0));
        destinations.setTag(id as isize);
        appearance::toolbar_button(&destinations);
        destinations.setContentTintColor(Some(&appearance::color(0x526950,0xaac4ad)));
        panel.addSubview(&destinations);
        label.setToolTip(Some(&ns(&heading)));
        panel.addSubview(&label);
        let editor_space = if inline.is_some() && comment.is_some() {
            36.0
        } else {
            0.0
        };
        if !related.is_empty() {
            let menu = popup(
                owner,
                sel!(openOtherProcessPlace:),
                rect(14.0, height - 64.0, 430.0, 25.0),
            );
            menu.addItemWithTitle(&ns("另一些原文位置"));
            for (index, mark) in related.iter().enumerate() {
                let title = self
                    .books
                    .iter()
                    .find(|book| book.id == mark.book_id)
                    .map_or("", |book| book.title.as_str());
                menu.addItemWithTitle(&ns(&format!(
                    "{}  《{title}》 · {}",
                    index + 1,
                    self.source_label(mark)
                )));
            }
            panel.addSubview(&menu);
        }
        let quote_y = if comment.is_some() {
            227.0 + editor_space
        } else if inline.is_some() {
            85.0
        } else {
            55.0
        } + keyword_space;
        let passage = self.store.same_passage(id)?.map_or_else(
            || mark.anchor.quote.clone(),
            |marks| {
                marks
                    .into_iter()
                    .map(|mark| mark.anchor.quote)
                    .collect::<Vec<_>>()
                    .join("\n\n")
            },
        );
        let (source_scroll, passage_view) =
            reading_text(mtm, rect(14.0, quote_y, 430.0, 104.0), &passage, false);
        passage_view.setSelectable(true);
        panel.addSubview(&source_scroll);
        if let Some(comment) = comment {
            let chronology = note.as_ref().map_or_else(
                || "Zotero 批注".to_owned(),
                |note| {
                    if note.created_at == note.updated_at {
                        timestamp(note.created_at)
                    } else {
                        format!(
                            "{} · 更新 {}",
                            timestamp(note.created_at),
                            timestamp(note.updated_at)
                        )
                    }
                },
            );
            let date = NSTextField::labelWithString(&ns(&chronology), mtm);
            date.setTextColor(Some(&NSColor::secondaryLabelColor()));
            date.setFont(Some(&NSFont::systemFontOfSize(11.0)));
            date.setFrame(rect(
                14.0,
                198.0 + editor_space + keyword_space,
                430.0,
                20.0,
            ));
            panel.addSubview(&date);
            panel.addSubview(
                &reading_text(
                    mtm,
                    rect(14.0, 55.0 + editor_space + keyword_space, 430.0, 139.0),
                    comment,
                    false,
                )
                .0,
            );
            if note.is_some() {
                panel.addSubview(&button(
                    owner,
                    "编辑笔记",
                    sel!(editProcessNote:),
                    rect(255.0, 12.0, 91.0, 27.0),
                ));
            }
        }
        let edit = inline.as_ref().map(|(text, range, _)| {
            let field = NSTextField::initWithFrame(mtm.alloc(), rect(14.0, 48.0, 329.0, 25.0));
            field.setStringValue(&ns(text));
            field.setPlaceholderString(Some(&ns("正文显示词")));
            unsafe {
                field.setTarget(Some(owner));
                field.setAction(Some(sel!(renameCitation:)));
            }
            panel.addSubview(&field);
            panel.addSubview(&button(
                owner,
                "改显示词",
                sel!(renameCitation:),
                rect(350.0, 47.0, 94.0, 27.0),
            ));
            let use_selection = button(
                owner,
                "用选中的原文",
                sel!(renameCitation:),
                rect(288.0, 79.0, 154.0, 25.0),
            );
            appearance::toolbar_button(&use_selection);
            use_selection.setTag(1);
            panel.addSubview(&use_selection);
            let (nouns, verbs) = board::keyword_candidates(&passage);
            for (index, (label, words)) in [("名词候选", nouns), ("动词候选", verbs)]
                .into_iter()
                .enumerate()
            {
                let menu = popup(
                    owner,
                    sel!(useCitationKeyword:),
                    rect(14.0 + 126.0 * index as f64, 79.0, 119.0, 25.0),
                );
                menu.addItemWithTitle(&ns(label));
                for word in words {
                    menu.addItemWithTitle(&ns(&word));
                }
                menu.setEnabled(menu.numberOfItems() > 1);
                panel.addSubview(&menu);
            }
            (field, *range)
        });
        panel.addSubview(&button(
            owner,
            "回到原文",
            sel!(openCitationSource:),
            rect(351.0, 12.0, 93.0, 27.0),
        ));
        let allow_archive = crate::plugins::enabled(&self.root);
        if allow_archive {
            panel.addSubview(&button(
                owner,
                "删除",
                sel!(archiveReadingAnnotation:),
                rect(174.0, 12.0, 73.0, 27.0),
            ));
        }
        let links = popup(
            owner,
            sel!(linkReadingRecord:),
            rect(14.0, 12.0, if allow_archive { 153.0 } else { 233.0 }, 27.0),
        );
        panel.addSubview(&links);
        let content = NSViewController::new(mtm);
        content.setView(&panel);
        let popover = NSPopover::new(mtm);
        popover.setContentViewController(Some(&content));
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(NSSize::new(458.0, height));
        let mut preview = CitationPreview {
            popover,
            edit,
            passage: passage_view,
            links,
            link_ids: Vec::new(),
            other_places: related.iter().map(|mark| mark.id).collect(),
            id,
        };
        refresh_reading_links(&self.store, &mut preview)?;
        if let Some((_, _, location)) = inline {
            preview.popover.showRelativeToRect_ofView_preferredEdge(
                location,
                &self.editor,
                NSRectEdge::MinX,
            );
        } else if let Some(anchor) = anchor {
            preview.popover.showRelativeToRect_ofView_preferredEdge(
                anchor.bounds(),
                anchor,
                NSRectEdge::MinX,
            );
        } else {
            preview.popover.showRelativeToRect_ofView_preferredEdge(
                self.records_button.bounds(),
                &self.records_button,
                NSRectEdge::MinX,
            );
        }
        self.preview = Some(preview);
        Ok(())
    }

    fn rename_preview(&mut self, from_passage: bool) -> Result<()> {
        let preview = self.preview.as_ref().ok_or("请先打开一条引用。")?;
        let (field, range) = preview.edit.as_ref().ok_or("只能修改正文中的显示词。")?;
        let label = if from_passage {
            let selected = NSTextInputClient::selectedRange(&*preview.passage);
            let source = preview.passage.string();
            if selected.length == 0
                || selected.location.saturating_add(selected.length) > source.length()
            {
                return Err("请先在引文里选中要显示的文字。".into());
            }
            source.substringWithRange(selected).to_string()
        } else {
            field
                .currentEditor()
                .map_or_else(|| field.stringValue(), |editor| editor.string())
                .to_string()
        };
        let label = label.trim().to_owned();
        if label.is_empty()
            || (!from_passage
                && (label.chars().count() > 30 || label.chars().any(char::is_control)))
        {
            return Err("显示词须为 1 到 30 个字。".into());
        }
        let range = *range;
        let storage = self.editor.storage();
        let (cite, _) =
            board::citation_at(&storage, range.location).ok_or("这条引用已移动，请重新打开。")?;
        if cite.id != preview.id {
            return Err("这条引用已变动，请重新打开。".into());
        }
        if cite.label == label {
            self.close_preview();
            return Ok(());
        }
        let book = self.current.as_ref().ok_or("请先打开一本书。")?;
        if !self
            .editor
            .shouldChangeTextInRange_replacementString(range, Some(&ns("￼")))
        {
            return Err("当前无法修改这条引用。".into());
        }
        let updated = board::attachment(Citation { label, ..cite }, self.editor.mtm());
        self.store
            .draft(&book.id, &board::proposed_edit(&storage, range, &updated)?)?;
        storage.replaceCharactersInRange_withAttributedString(range, &updated);
        self.editor.didChangeText();
        self.close_preview();
        self.message("显示词已更新");
        Ok(())
    }

    fn show_destinations(&mut self,owner:&Controller,id:i64)->Result<()>{
        self.collect_flags(owner);
        self.flush_draft()?;
        self.flush_articles()?;
        self.flush_connection_draft()?;
        let mark = self.store.reading_mark(id)?.ok_or("这处原文已不可用。")?;
        let finder = self.finder.get_or_insert_with(|| Finder::new(owner));
        finder.destinations(&self.root, id, &mark.anchor.quote)?;
        self.article_insertion = None;
        finder.show();
        Ok(())
    }

    fn choose_reading_question(&mut self, owner: &Controller) -> Result<()> {
        let Some(preview) = self.preview.as_mut() else {
            return Ok(());
        };
        let index=preview.links.indexOfSelectedItem();
        preview.links.selectItemAtIndex(0);
        if index==1 {
            if crate::cross_picker::choose_backlinks(owner.mtm(), &self.store, crate::backlinks::Owner::Mark(preview.id))? {
                refresh_reading_links(&self.store,preview)?;
                if let Some(view)=&mut self.questions {view.update_links(&self.store)?;}
                self.message("已更新关联问题");
            }
        } else if let Some(&q)=preview.link_ids.get(index.saturating_sub(2) as usize) {
            self.close_preview();
            self.show_card_question(owner,q)?;
        }
        Ok(())
    }

    fn revise_process_note(&mut self, owner: &Controller) -> Result<()> {
        if self.show_pending_process_note(owner)? {
            return Ok(());
        }
        let id = self.preview.as_ref().ok_or("请先打开过程笔记。")?.id;
        let id = self.store.process_note_root(id)?;
        let extra = self
            .store
            .process_note_places(id)?
            .into_iter()
            .skip(1)
            .map(|mark| crate::reading_notes::Placement {
                book: mark.book_id,
                anchor: mark.anchor,
            })
            .collect();
        let note = self
            .store
            .process_note(id)?
            .ok_or("这条记录不是过程笔记。")?;
        let mark = self
            .store
            .reading_mark(id)?
            .ok_or("找不到过程笔记的原文。")?;
        self.close_preview();
        self.show_process_editor(
            owner,
            NoteDraft {
                continuous_passage: false,
                extra,
                reason: String::new(),
                source: mark.book_id,
                anchor: mark.anchor,
                mark_id: Some(id),
                body: note.body,
            },
            false,
        );
        Ok(())
    }

    fn open_reading_record(&mut self, owner: &Controller, id: i64) -> Result<()> {
        let mark = self.store.reading_mark(id)?.ok_or("没有找到阅读记录。")?;
        let loaded = self
            .current
            .iter()
            .chain(self.compare.book.iter())
            .any(|book| book.id == mark.book_id);
        if !loaded {
            self.open_library_book(owner, &mark.book_id)?;
        }
        self.present_reader(owner)?;
        self.reveal(&mark)?;
        self.show_reading_preview(owner, id, None)
    }

    fn reader_visible(&self) -> bool {
        self.reader_overlay
            .as_ref()
            .is_some_and(|overlay| !overlay.isHidden())
    }

    fn zotero_visible(&self) -> bool {
        self.zotero_overlay
            .as_ref()
            .is_some_and(|overlay| !overlay.isHidden())
    }

    fn reader_host(&self) -> &NSWindow {
        if self.reader_visible()
            && let Some(questions) = &self.questions
        {
            return &questions.window;
        }
        self.window.as_super()
    }

    fn resume_reader(&mut self, owner: &Controller) -> Result<()> {
        self.present_reader(owner)?;
        if self.current.is_none()
            && let Some(id) = crate::last_reading::load(&self.root)
            && self.books.iter().any(|book| book.id == id)
            && self.open_library_book(owner, &id).is_err()
        {
            self.message("上次阅读的书暂时无法打开，请从书架选择。");
        }
        Ok(())
    }

    fn refresh_retained_board(&mut self, owner: &Controller) -> Result<()> {
        self.collect_flags(owner);
        self.flush_draft()?;
        let Some(book) = self.current.as_ref() else { return Ok(()) };
        let body = self.store.board(&book.id)?.body;
        if board::encode(self.editor.storage())? != body {
            let id = crate::reading_boards::active(&self.store.db, &book.id)?;
            let caret = NSTextInputClient::selectedRange(self.editor.as_super()).location;
            self.load_reading_board(owner.mtm(), id)?;
            let range = NSRange::new(caret.min(self.editor.string().length()), 0);
            self.editor.setSelectedRange(range);
            self.editor.scrollRangeToVisible(range);
        } else {
            self.reload_board_menu()?;
        }
        Ok(())
    }

    fn present_reader(&mut self, owner: &Controller) -> Result<()> {
        if !self.reader_visible() {
            if self.articles.as_ref().is_some_and(|v| v.window.isVisible()) {
                self.close_articles(owner)?;
            }
            self.refresh_retained_board(owner)?;
            // Search, citations and the shelf can all open a hidden reader.
            self.refresh_shelf_rail(owner)?;
            if self.zotero_visible() {
                self.close_zotero();
            }
            let questions = self.questions.get_or_insert_with(|| Questions::new(owner));
            questions.show(owner, &self.store)?;
            questions.close_editor(&self.store)?;
            questions.close_settings();
            questions.close_history();
            let host = questions.window.contentView().ok_or("找不到主界面。")?;
            if self.reader_overlay.is_none() {
                self.window.setContentView(None);
                self.reader_overlay = Some(crate::workspace_overlay::Overlay::workspace(
                    owner.mtm(),
                    &host,
                    &self.reader_workspace,
                ));
            }
            if let Some(overlay) = &self.reader_overlay {
                overlay.setHidden(false);
                self.reader_workspace.layoutSubtreeIfNeeded();
            }
        }
        if let Some(page) = self.reader_page() {
            self.layout_pdf_view(page);
        }
        self.reader_host().makeKeyAndOrderFront(None);
        Ok(())
    }

    fn finish_reading(&mut self, owner: &Controller) -> Result<()> {
        self.collect_flags(owner);
        self.flush_draft()?;
        self.flush_process_draft()?;
        self.flush_connection_draft()?;
        self.persist_position()?;
        self.remember_pdf();
        self.remember_board_position();
        self.compare.persist(&self.store)?;
        self.close_search();
        self.close_board_lookup();
        self.end_inline_selection();
        self.paired_placements.clear();
        self.close_pinned_notes();
        self.close_preview();
        self.hide_selection_actions();
        self.set_focus(false);
        self.margin.close();
        self.compare_margin.close();
        self.margin_hover.hide();
        self.close_reading_folders();
        self.close_epub_toc();
        owner.close_navigation();
        // Let a running OCR job complete and cache its own page. The tick
        // loop keeps further requests paused until the reader is visible.
        self.reader_host().makeFirstResponder(None);
        if let Some(overlay) = &self.reader_overlay {
            overlay.setHidden(true);
        }
        self.window.orderOut(None);
        let questions = self.questions.get_or_insert_with(|| Questions::new(owner));
        questions.show(owner, &self.store)
    }

    fn open_library_book(&mut self, owner: &Controller, id: &str) -> Result<()> {
        self.collect_flags(owner);
        self.close_reading_folders();
        self.flush_question_draft()?;
        self.flush_cards(owner)?;
        let book = self
            .books
            .iter()
            .find(|book| book.id == id)
            .ok_or("资料库里没有找到这本书。")?
            .clone();
        self.open_book(book, owner.mtm())?;
        self.select_current();
        self.reading_shelf.mark_selected(Some(id));
        self.present_reader(owner)?;
        self.refresh_process_margins(owner)?;
        self.refresh_following_process_notes(owner)
    }

    fn open_found_material(
        &mut self,
        owner: &Controller,
        hit: FoundMaterial,
        query: &str,
    ) -> Result<()> {
        match hit {
            FoundMaterial::Book(id) => self.open_library_book(owner, &id),
            FoundMaterial::Reading(id) => self.open_reading_record(owner, id),
            FoundMaterial::Connection(id) => self.show_connection(owner, Some(id)),
            FoundMaterial::Question(id) => {
                self.show_card_question(owner, id)?;
                if let Some(view) = &self.questions {
                    view.show_match(query);
                }
                Ok(())
            }
            FoundMaterial::Card(id) => self.show_cards(owner, Some(id)),
            FoundMaterial::Article(id) => {
                self.show_articles(owner, Some(id))?;
                if let Some(view) = &self.articles {
                    view.find(query);
                }
                Ok(())
            }
            FoundMaterial::Board(_) | FoundMaterial::ReadingBoard(_) => {
                let (book, id) = match hit {
                    FoundMaterial::Board(book) => (book, None),
                    FoundMaterial::ReadingBoard(id) => {
                        (crate::reading_boards::read(&self.store.db, id)?.0, Some(id))
                    }
                    _ => unreachable!(),
                };
                self.open_library_book(owner, &book)?;
                self.switch_reading_board(owner.mtm(), id)?;
                self.set_board_visible(true)?;
                if let Some(range) = crate::library_search::match_range(&self.editor.string(), query) {
                    self.reader_host().makeFirstResponder(Some(&self.editor));
                    self.editor.setSelectedRange(range);
                    self.editor.scrollRangeToVisible(range);
                }
                Ok(())
            }
        }
    }

    fn close_preview(&mut self) {
        if let Some(preview) = self.preview.take() {
            preview.popover.close();
        }
    }

    fn collect_flags(&mut self, c: &Controller) {
        if c.ivars().text_changed.replace(false) && self.current.is_some() {
            self.draft_due.changed(Instant::now());
        }
        if c.ivars().page_changed.replace(false) {
            self.page_due = Some(Instant::now() + Duration::from_millis(180));
        }
        if c.ivars().compare_changed.replace(false) {
            self.compare_due = Some(Instant::now() + Duration::from_millis(180));
        }
        if c.ivars().question_changed.replace(false)
            && let Some(questions) = &mut self.questions
        {
            questions.changed();
        }
        if c.ivars().card_changed.replace(false)
            && let Some(cards) = &mut self.cards
        {
            cards.changed();
        }
        if c.ivars().writing_note_changed.replace(false)
            && let Some(articles) = &mut self.articles
        {
            articles.notes.changed();
        }
        if c.ivars().article_changed.replace(false)
            && let Some(articles) = &mut self.articles
        {
            articles.changed();
        }
        if c.ivars().process_changed.replace(false)
            && let Some(editor) = &mut self.process_editor
        {
            editor.changed();
        }
        if c.ivars().connection_changed.replace(false)
            && let Some(editor) = &mut self.connection_editor
        {
            editor.changed();
        }
    }

    fn flush_question_draft(&mut self) -> Result<()> {
        if let Some(questions) = &mut self.questions {
            questions.flush(&self.store)?;
        }
        Ok(())
    }

    fn flush_cards(&mut self, owner: &Controller) -> Result<()> {
        if let Some(cards) = &mut self.cards {
            cards.flush(owner, &mut self.store)?;
        }
        Ok(())
    }

    fn flush_articles(&mut self) -> Result<()> {
        if let Some(articles) = &mut self.articles {
            articles.flush(&self.store)?;
            articles.notes.flush(&mut self.store)?;
        }
        Ok(())
    }

    fn flush_process_draft(&mut self) -> Result<()> {
        if let Some(editor) = &mut self.process_editor {
            editor.flush(&self.store)?;
        }
        Ok(())
    }

    fn flush_connection_draft(&mut self) -> Result<()> {
        if let Some(editor) = &mut self.connection_editor {
            editor.flush(&self.store)?;
        }
        Ok(())
    }

    fn show_articles(&mut self, owner: &Controller, id: Option<i64>) -> Result<()> {
        self.collect_flags(owner);
        self.flush_draft()?;
        self.flush_question_draft()?;
        self.flush_cards(owner)?;
        if self.reader_visible() {
            self.finish_reading(owner)?;
        }
        let questions = self.questions.get_or_insert_with(|| Questions::new(owner));
        questions.show(owner, &self.store)?;
        questions.close_editor(&self.store)?;
        let articles = self.articles.get_or_insert_with(|| Articles::new(owner));
        articles.flush(&self.store)?;
        articles.notes.flush(&mut self.store)?;
        if articles.window.parentWindow().is_none() {
            let frame = questions.window.frame();
            articles.window.setFrame_display(
                rect(
                    frame.origin.x + 20.0,
                    frame.origin.y + 22.0,
                    frame.size.width - 40.0,
                    frame.size.height - 44.0,
                ),
                true,
            );
            unsafe {
                questions
                    .window
                    .addChildWindow_ordered(&articles.window, NSWindowOrderingMode::Above);
            }
        }
        questions.reader_shade(true);
        articles.reopen(owner,&mut self.store,id)
    }

    fn close_articles(&mut self, owner: &Controller) -> Result<()> {
        self.collect_flags(owner);
        if let Some(articles) = &mut self.articles {
            articles.flush(&self.store)?;
            articles.notes.flush(&mut self.store)?;
            articles.remember(&self.store);
            if let Some(parent) = articles.window.parentWindow() {
                parent.removeChildWindow(&articles.window);
            }
            articles.window.orderOut(None);
        }
        if let Some(questions) = &mut self.questions {
            questions.reader_shade(false);
            questions.window.makeKeyAndOrderFront(None);
        }
        Ok(())
    }

    fn prepare_article_finder(&mut self, owner: &Controller, request: Insertion) -> Result<()> {
        self.collect_flags(owner);
        self.flush_draft()?;
        self.flush_question_draft()?;
        self.flush_cards(owner)?;
        let finder = self.finder.get_or_insert_with(|| Finder::new(owner));
        finder.set_picking(true);
        finder.submit_text(&self.root, "")?;
        self.article_insertion = Some(request);
        finder.show();
        Ok(())
    }

    fn accept_article_material(&mut self, request: Insertion, target: FoundMaterial) -> Result<()> {
        let articles = self.articles.as_mut().ok_or("请先打开文稿。")?;
        articles.insert(&self.store, request, target)?;
        self.article_insertion = None;
        if let Some(finder) = &mut self.finder {
            finder.set_picking(false);
            finder.window.orderOut(None);
        }
        Ok(())
    }

    fn show_cards(&mut self, owner: &Controller, card: Option<i64>) -> Result<()> {
        self.flush_question_draft()?;
        self.cards
            .get_or_insert_with(|| Cards::new(owner))
            .show(owner, &mut self.store, card)
    }

    fn show_card_question(&mut self, owner: &Controller, question: i64) -> Result<()> {
        self.flush_cards(owner)?;
        if self.reader_visible() {
            self.finish_reading(owner)?;
        }
        self.questions
            .get_or_insert_with(|| Questions::new(owner))
            .show_question(owner, &self.store, question)
    }

    fn composing_reading_note(&self) -> bool {
        NSTextInputClient::hasMarkedText(self.editor.as_super())
            || self
                .board_title
                .currentEditor()
                .and_then(|editor| editor.downcast::<NSTextView>().ok())
                .is_some_and(|editor| NSTextInputClient::hasMarkedText(&*editor))
    }

    fn update_reading_board_label(&self, title: &str) {
        if let Some(item) = self
            .board_menu
            .itemArray()
            .iter()
            .skip(1)
            .find(|item| item.state() == NSControlStateValueOn)
        {
            let label = title.trim();
            let label = if label.is_empty() {
                if item.tag() == 0 {
                    "随读笔记"
                } else {
                    "未命名笔记"
                }
            } else {
                label
            };
            item.setTitle(&ns(label));
        }
    }

    fn flush_draft(&mut self) -> Result<()> {
        if !self.draft_due.pending() {
            return Ok(());
        }
        if self.composing_reading_note() {
            return Err("请先完成当前选词。".into());
        }
        let Some(book) = &self.current else {
            return Ok(());
        };
        let title = self
            .board_title
            .currentEditor()
            .map(|editor| editor.string())
            .unwrap_or_else(|| self.board_title.stringValue());
        let active = crate::reading_boards::active(&self.store.db, &book.id)?;
        let text = board::encode(self.editor.storage())?;
        self.store.save_reading_note_draft(&book.id, active, &title.to_string(), &text)?;
        self.update_reading_board_label(&title.to_string());
        self.draft_due.clear();

        Ok(())
    }

    fn save_board(&mut self) -> Result<()> {
        if self.composing_reading_note() {
            return Err("请先完成当前选词。".into());
        }
        let book = self.current.as_ref().ok_or("请先打开一本 PDF。")?;
        let title = self
            .board_title
            .currentEditor()
            .map(|editor| editor.string())
            .unwrap_or_else(|| self.board_title.stringValue());
        let text = board::encode(self.editor.storage())?;
        self.store.commit_board(&book.id,Some(&title.to_string()),&text)?;
        self.update_reading_board_label(&title.to_string());
        self.draft_due.clear();
        self.message("笔记板已保存");
        Ok(())
    }
}

fn refresh_reading_links(store: &Store, preview: &mut CitationPreview) -> Result<()> {
    let linked: HashSet<_> = store.reading_questions(preview.id)?.into_iter().collect();
    preview.links.removeAllItems();
    preview.link_ids.clear();
    preview.links.addItemWithTitle(&ns(&if linked.is_empty() {
        "关联问题".into()
    } else {
        format!("关联问题（{}）", linked.len())
    }));
    let questions = store.questions()?;
    preview.links.addItemWithTitle(&ns("选择关联问题…"));
    for node in crate::questions::tree(&questions) {
        if !linked.contains(&node.question.id) {continue}
        let number = if node.number.is_empty() {
            "核心"
        } else {
            &node.number
        };
        let tick = if linked.contains(&node.question.id) {
            "✓  "
        } else {
            ""
        };
        preview
            .links
            .addItemWithTitle(&ns(&format!("{tick}{number}  {}", node.question.title)));
        preview.link_ids.push(node.question.id);
    }
    preview.links.selectItemAtIndex(0);
    preview.links.setEnabled(!questions.is_empty());
    preview.links.setToolTip(Some(&ns(if questions.is_empty() {"先在问题图写下一个问题。"} else {"选择关联问题，或打开已勾选的问题。"})));
    Ok(())
}

pub(crate) fn reading_text(
    mtm: MainThreadMarker,
    frame: NSRect,
    text: &str,
    edit: bool,
) -> (Retained<NSScrollView>, Retained<NSTextView>) {
    let scroll = NSTextView::scrollableTextView(mtm);
    scroll.setFrame(frame);
    scroll.setBorderType(NSBorderType::BezelBorder);
    let view = scroll
        .documentView()
        .and_then(|view| view.downcast::<NSTextView>().ok())
        .expect("reading note scroll contains a text view");
    view.setRichText(false);
    view.setEditable(edit);
    view.setAllowsUndo(edit);
    view.setTextContainerInset(NSSize::new(8.0, 7.0));
    view.setString(&ns(text));
    view.setFont(Some(&NSFont::systemFontOfSize(if edit {
        15.0
    } else {
        13.0
    })));
    (scroll, view)
}

fn set_menu(app: &NSApplication, c: &Controller) {
    let m = c.mtm();
    let bar = NSMenu::new(m);
    for (name, actions) in [
        ("问间", vec![("退出问间", sel!(terminate:), "q", false)]),
        (
            "文件",
            vec![
                ("导入书籍…", sel!(importBook:), "o", true),
                ("保存", sel!(saveCurrentWriting:), "s", true),
                ("导出本地备份文件夹…", sel!(exportBackup:), "", true),
                ("恢复资料库…", sel!(restoreDatabase:), "", true),
                ("打开本地资料库…", sel!(openLocalLibrary:), "", true),
            ],
        ),
        (
            "工作区",
            vec![
                ("问题图", sel!(openQuestions:), "1", true),
                ("阅读", sel!(openReadingWindow:), "2", true),
                ("阅读记录", sel!(openReadingRecords:), "", true),
                ("梳理摘录", sel!(openBoardConnection:), "", true),
                ("打开当前引用", sel!(returnToExcerpt:), "", true),
                ("书库", sel!(openShelf:), "l", true),
                ("Zotero", sel!(openZotero:), "", true),
                ("继续过程笔记草稿", sel!(resumeProcessDraft:), "", true),
                ("卡片集", sel!(openCards:), "3", true),
                ("文稿", sel!(openArticles:), "4", true),
                ("资料查找", sel!(openLibrarySearch:), "k", true),
            ],
        ),
        (
            "编辑",
            vec![
                ("撤销", sel!(undo:), "z", false),
                ("剪切", sel!(cut:), "x", false),
                ("复制", sel!(copyReaderSelection:), "c", true),
                ("粘贴", sel!(paste:), "v", false),
                ("全选", sel!(selectAll:), "a", false),
                ("书内查找", sel!(openBookSearch:), "f", true),
                ("沉浸阅读", sel!(toggleFocusMode:), "i", true),
                ("回到上一处", sel!(readBack:), "[", true),
                ("前进到下一处", sel!(readForward:), "]", true),
                ("对照阅读", sel!(toggleComparison:), "", true),
                ("加入共同选文", sel!(collectCommonExcerpt:), "", true),
                ("写共同过程笔记", sel!(writeCommonProcess:), "", true),
            ],
        ),
    ] {
        let menu = NSMenu::initWithTitle(m.alloc(), &ns(name));
        let entry = NSMenuItem::new(m);
        entry.setTitle(&ns(name));
        entry.setSubmenu(Some(&menu));
        bar.addItem(&entry);
        for (label, action, key, target) in actions {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    m.alloc(),
                    &ns(label),
                    Some(action),
                    &ns(key),
                )
            };
            if target {
                unsafe { item.setTarget(Some(c)) };
            }
            menu.addItem(&item);
        }
    }
    app.setMainMenu(Some(&bar));
}

fn choose_folder(mtm: MainThreadMarker, message: &str) -> Option<PathBuf> {
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setMessage(Some(&ns(message)));
    panel.setCanChooseFiles(false);
    panel.setCanChooseDirectories(true);
    panel.setAllowsMultipleSelection(false);
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    panel
        .URL()?
        .path()
        .map(|value| PathBuf::from(value.to_string()))
}

pub fn startup_error(message: &str, mtm: MainThreadMarker) {
    let _app = NSApplication::sharedApplication(mtm);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&ns("问间本地版无法启动"));
    alert.setInformativeText(&ns(message));
    alert.runModal();
}

pub fn run(
    root: &Path,
    mtm: MainThreadMarker,
    smoke: Option<Smoke>,
    library_name: Option<&str>,
) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join(".window-lock"))?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let reason = std::io::Error::last_os_error();
        return if reason.kind() == std::io::ErrorKind::WouldBlock {
            Err("问间本地版已经运行，请切回原来的窗口。".into())
        } else {
            Err(reason.into())
        };
    }

    let app = NSApplication::sharedApplication(mtm);
    let is_smoke = smoke.is_some();
    app.setActivationPolicy(if is_smoke {
        NSApplicationActivationPolicy::Accessory
    } else {
        NSApplicationActivationPolicy::Regular
    });
    let c: Retained<Controller> = unsafe {
        msg_send![
            super(
                mtm.alloc::<Controller>()
                    .set_ivars(ControllerState::default())
            ),
            init
        ]
    };
    let mut state = State::new(root, &c)?;
    state.reload_books()?;
    if state.store.process_draft()?.is_some() {
        state.message("有一份未完成的过程笔记，可从「工作区」继续。");
    }
    if !is_smoke {
        state.set_board_visible(false)?;
        let questions = Questions::new(&c);
        if let Some(screen) = NSScreen::mainScreen(mtm) {
            let available = screen.visibleFrame().size;
            questions.window.setContentSize(NSSize::new(
                available.width.min(1440.0),
                available.height.min(920.0),
            ));
            questions.window.center();
        }
        if let Some(name) = library_name {
            questions.window.setTitle(&ns(&format!("问间 · {name}")));
        }
        state.questions = Some(questions);
    }
    c.ivars()
        .state
        .set(RefCell::new(state))
        .map_err(|_| "窗口状态已经初始化。")?;
    *c.ivars().smoke.borrow_mut() = smoke;
    set_menu(&app, &c);
    app.setDelegate(Some(ProtocolObject::from_ref(&*c)));
    if !is_smoke {
        let mut state = c
            .ivars()
            .state
            .get()
            .ok_or("首页没有初始化。")?
            .borrow_mut();
        let State {
            questions, store, ..
        } = &mut *state;
        let questions = questions.as_mut().ok_or("问题图没有初始化。")?;
        questions.show(&c, store)?;
        if store.questions()?.is_empty() && !crate::first_run::read_letter(store)? {
            questions.author_letter(&c)?;
        }
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    } else {
        app.finishLaunching();
    }
    let timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            0.10,
            &c,
            sel!(tick:),
            None,
            true,
        )
    };
    timer.setTolerance(0.018);
    app.run();
    timer.invalidate();
    unsafe { NSNotificationCenter::defaultCenter().removeObserver(&c) };
    drop(lock);
    Ok(())
}

pub(crate) fn capture_test_view(view: &NSView, path: &Path) -> Result<()> {
    view.layoutSubtreeIfNeeded();
    let bounds = view.bounds();
    let bitmap = view
        .bitmapImageRepForCachingDisplayInRect(bounds)
        .ok_or("cannot capture AppKit view")?;
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &bitmap);
    let bytes = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or("cannot encode AppKit view")?;
    if !bytes.writeToFile_atomically(&ns(&path.to_string_lossy()), true) {
        return Err("cannot write AppKit view image".into());
    }
    Ok(())
}

impl Controller {
    fn smoke_reading_boards(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let id = state.store.import_book(fixture)?;
        state.reload_books()?;
        state.open_library_book(self, &id)?;
        state.editor.setString(&ns("这是本书原有的随读记录。"));
        state.draft_due.changed(Instant::now());
        let one = state.store.create_reading_board(&id, "读书时想到的语言")?;
        let two = state.store.create_reading_board(&id, "后来想到的经验")?;
        state.switch_reading_board(self.mtm(), Some(one))?;
        state.editor.setString(&ns("我可以再次找到这一段经历。"));
        state.save_board()?;
        state.switch_reading_board(self.mtm(), Some(two))?;
        state.editor.setString(&ns("这个草稿需要单独留下。"));
        state.draft_due.changed(Instant::now());
        state.switch_reading_board(self.mtm(), None)?;
        assert_eq!(
            state.editor.string().to_string(),
            "这是本书原有的随读记录。"
        );
        state.switch_reading_board(self.mtm(), Some(two))?;
        assert_eq!(state.editor.string().to_string(), "这个草稿需要单独留下。");
        let reopened = Store::open(&state.root)?;
        assert_eq!(reopened.reading_boards(&id)?.len(), 3);
        assert_eq!(
            board::searchable_text(&reopened.board(&id)?.body),
            "这个草稿需要单独留下。"
        );
        let search = crate::library_search::search(
            &state.root,
            &crate::library_search::Query::new("再次找到")?,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        assert!(
            search
                .hits
                .iter()
                .any(|hit| hit.target == FoundMaterial::ReadingBoard(one))
        );
        state.open_found_material(self, FoundMaterial::ReadingBoard(one), "再次找到")?;
        assert_eq!(
            state.editor.string().to_string(),
            "我可以再次找到这一段经历。"
        );
        let button =
            Self::workspace_test_button(&state.reader_workspace, sel!(openBoardNotesLookup:), None)
                .ok_or("missing book note lookup button")?;
        state.show_board_lookup(self, &button, crate::board_lookup::Mode::Notes)?;
        let lookup = state
            .board_lookup
            .as_ref()
            .ok_or("missing book notes list")?;
        let tag = (0..3)
            .find(|&tag| lookup.entry(tag).is_some_and(|(_, id)| id == Some(two)))
            .ok_or("second book note missing from lookup")?;
        let list = lookup
            .popover
            .contentViewController()
            .ok_or("missing lookup view")?
            .view();
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            capture_test_view(
                &list,
                &PathBuf::from(directory).join("book-note-lookup.png"),
            )?;
        }
        drop(state);
        let open = Self::workspace_test_button(&list, sel!(chooseBoardLookup:), Some(tag))
            .ok_or("missing second note action")?;
        unsafe { open.performClick(None) };
        let state = self.ivars().state.get().unwrap().borrow();
        assert_eq!(state.editor.string().to_string(), "这个草稿需要单独留下。");
        Ok(vec![
            "the same book retained multiple titled notes and independent drafts",
            "global search opened the matching note, not simply the book's last open note",
            "opening a separate titled note from the book chooser restored its complete text",
        ])
    }

    fn workspace_test_button(
        view: &NSView,
        action: Sel,
        tag: Option<isize>,
    ) -> Option<Retained<NSButton>> {
        if view.isHidden() {
            return None;
        }
        for child in view.subviews().iter() {
            if let Ok(button) = child.clone().downcast::<NSButton>()
                && button.action() == Some(action)
                && tag.is_none_or(|tag| button.tag() == tag)
            {
                return Some(button);
            }
            if let Some(button) = Self::workspace_test_button(&child, action, tag) {
                return Some(button);
            }
        }
        None
    }

    fn smoke_reader_polish(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        fn count_columns(view: &NSView, counts: &mut Vec<f64>) {
            if view
                .identifier()
                .is_some_and(|id| id.to_string() == "folder-book-count")
            {
                counts.push(view.frame().origin.x);
            }
            for child in view.subviews().iter() {
                count_columns(&child, counts);
            }
        }
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing test state")?
            .borrow_mut();
        let pdf_book = state.store.import_book(fixture)?;
        let epub_book = state.store.import_book(&fixture.with_extension("epub"))?;
        let folder = state.store.create_book_folder("阅读资料")?;
        let long_title = "新教伦理与资本主义精神——阅读样书 Anna’s Archive";
        state
            .store
            .edit_book(&pdf_book, long_title, "", Some(folder))?;
        for name in [
            "哲学",
            "理论",
            "心理学",
            "历史",
            "经济学",
            "社会学",
            "随笔",
            "未阅读",
            "文学",
        ] {
            state.store.create_book_folder(name)?;
        }
        state.reload_books()?;
        state.set_board_visible(false)?;
        state.set_shelf_rail_visible(true);
        state.refresh_shelf_rail(self)?;
        state.present_reader(self)?;
        let window = state
            .questions
            .as_ref()
            .ok_or("missing main reader window")?
            .window
            .clone();
        let workspace = window
            .contentView()
            .ok_or("missing main reader workspace")?;
        let snapshot = |view: &NSView, name: &str| -> Result<()> {
            if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
                capture_test_view(
                    view,
                    &PathBuf::from(dir).join(format!("reader-polish-{name}.png")),
                )?;
            }
            Ok(())
        };
        assert!(state.reading_shelf.rehearsed_first_card_visible());
        snapshot(&workspace, "shelf")?;
        let arrow = |key, character| {
            let text = ns(&char::from_u32(character)
                .expect("valid key character")
                .to_string());
            NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown,NSPoint::ZERO,NSEventModifierFlags::empty(),0.0,window.windowNumber(),None,&text,&text,false,key,
            ).expect("create native key-down event")
        };
        let cell = self.ivars().state.get().ok_or("missing test state")?;
        let open_folders = Self::workspace_test_button(&workspace, sel!(openReadingFolders:), None)
            .ok_or("missing folder drawer action")?;
        assert!(state.reading_shelf.rehearsed_scroll().hasVerticalScroller());
        drop(state);
        for selection in [folder, 0] {
            unsafe { open_folders.performClick(None) };
            let drawer = {
                let state = cell.borrow();
                let drawer = state
                    .reading_folders
                    .as_ref()
                    .ok_or("folder drawer did not open")?;
                let anchor = state
                    .reading_shelf
                    .folder_anchor(Some(&state.reader_workspace));
                assert_eq!(drawer.view.frame().origin.x, anchor.origin.x);
                assert!(
                    (drawer.view.frame().origin.y + drawer.view.frame().size.height
                        - anchor.origin.y
                        + 5.0)
                        .abs()
                        < 0.01
                );
                let mut aligned = Vec::new();
                count_columns(&drawer.view, &mut aligned);
                assert!(aligned.len() > 4);
                assert!(aligned.windows(2).all(|pair| pair[0] == pair[1]));
                drawer.view.clone()
            };
            if selection == folder {
                snapshot(&drawer, "folder-drawer")?;
            }
            let target = Self::workspace_test_button(
                &drawer,
                sel!(chooseReadingCollection:),
                Some(selection as isize),
            )
            .ok_or("missing folder selection")?;
            unsafe { target.performClick(None) };
            let state = cell.borrow();
            assert!(state.reading_folders.is_none());
            assert_eq!(state.reading_shelf.filter().0, selection);
            if selection == folder {
                assert_eq!(state.reading_shelf.book(0), Some(pdf_book.as_str()));
                assert!(state.reading_shelf.book(1).is_none());
            }
        }
        let mut state = cell.borrow_mut();
        for id in [&epub_book, &pdf_book] {
            let index = (0..2)
                .find(|&index| state.reading_shelf.book(index) == Some(id.as_str()))
                .ok_or("missing fixture in the shelf")?;
            let card = Self::workspace_test_button(
                &workspace,
                sel!(openReadingShelfBook:),
                Some(index as isize),
            )
            .ok_or("missing book card action")?;
            drop(state);
            unsafe { card.performClick(None) };
            state = self
                .ivars()
                .state
                .get()
                .ok_or("missing test state")?
                .borrow_mut();
            assert!(!state.reading_shelf.view.isHidden());
            assert_eq!(state.current.as_ref().map(|book| &book.id), Some(id));
            assert_eq!(state.reading_shelf.rehearsed_selected(), Some(id.as_str()));
            state.set_board_visible(true)?;
        }
        workspace.layoutSubtreeIfNeeded();
        snapshot(&workspace, "shelf-and-notes")?;
        state.set_board_visible(false)?;
        workspace.layoutSubtreeIfNeeded();
        state.go_to_page(0)?;
        snapshot(&state.reading_shelf.view, "shelf-titles")?;
        drop(state);
        unsafe { open_folders.performClick(None) };
        snapshot(&workspace, "reader-with-folder-drawer")?;
        self.dismiss_reading_folders_outside(
            &window,
            workspace.convertPoint_toView(
                NSPoint::new(workspace.bounds().size.width - 40.0, 45.0),
                None,
            ),
        );
        let mut state = cell.borrow_mut();
        assert!(
            state.reading_folders.is_none(),
            "outside click must dismiss folder drawer"
        );
        state.set_board_visible(true)?;
        let original_size = workspace.bounds().size;
        window.setContentSize(NSSize::new(826.0, original_size.height));
        workspace.layoutSubtreeIfNeeded();
        let page = state.reader_page().ok_or("missing compact reader page")?;
        state.layout_pdf_view(page);
        assert_eq!(
            unsafe { state.reader.displayMode() },
            PDFDisplayMode::SinglePage
        );
        let title_frame = state.books_menu.frame();
        assert!(
            (state.page_field.frame().origin.y - state.pdf_page_total.frame().origin.y).abs()
                < 0.01
        );
        snapshot(&workspace, "shelf-compact")?;
        assert!(
            title_frame.size.width > 100.0,
            "compact title width {} at {}",
            title_frame.size.width,
            state.reader_header.frame().size.width
        );
        assert!(
            title_frame.origin.x + title_frame.size.width <= state.search_button.frame().origin.x
        );
        assert!(!state.reading_shelf.view.isHidden());
        window.setContentSize(original_size);
        let shelf_toggle = Self::workspace_test_button(&workspace, sel!(toggleReadingShelf:), None)
            .ok_or("missing shelf toggle")?;
        drop(state);
        unsafe { shelf_toggle.performClick(None) };
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing test state")?
            .borrow_mut();
        assert!(state.reading_shelf.view.isHidden());
        state.set_board_visible(false)?;
        workspace.layoutSubtreeIfNeeded();
        state.go_to_page(0)?;
        workspace.layoutSubtreeIfNeeded();
        let pdf = state.document.clone().ok_or("missing PDF fixture")?;
        assert_eq!(unsafe { state.reader.displayMode() }, PDFDisplayMode::TwoUp);
        let spread = |reader: &PDFView| {
            unsafe { reader.visiblePages() }
                .iter()
                .map(|page| unsafe { pdf.indexForPage(&page) })
                .collect::<Vec<_>>()
        };
        assert_eq!(spread(&state.reader), [0, 1]);
        let mut areas = unsafe { state.reader.visiblePages() }
            .iter()
            .map(|page| unsafe {
                state.reader.convertRect_fromPage(
                    page.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox),
                    &page,
                )
            })
            .collect::<Vec<_>>()
            .into_iter();
        let left = areas.next().ok_or("missing left paper")?;
        let right = areas.next().ok_or("missing right paper")?;
        assert!(left.origin.x + left.size.width <= right.origin.x);
        let fitted = state.reader.bounds();
        assert!(left.origin.x >= fitted.origin.x - 1.0);
        assert!(right.origin.x + right.size.width <= fitted.origin.x + fitted.size.width + 1.0);
        snapshot(&workspace, "pdf-facing-pages")?;
        state.set_focus(true);
        assert!(!state.focus_page.isHidden());
        assert!(state.focus_page.stringValue().to_string().contains("1–2"));
        snapshot(&workspace,"focus-pdf")?;
        state.set_focus(false);
        assert!(state.focus_page.isHidden());
        state.turn(1)?;
        assert_eq!(spread(&state.reader), [2, 3]);
        state.go_to_page(3)?;
        assert_eq!(spread(&state.reader), [2, 3]);
        assert_eq!(state.reader_page(), Some(3));
        state.turn(-1)?;
        assert_eq!(spread(&state.reader), [0, 1]);
        drop(state);
        let single = Self::workspace_test_button(&workspace, sel!(selectPdfLayout:), Some(0))
            .ok_or("missing single-page choice")?;
        unsafe { single.performClick(None) };
        let mut state = cell.borrow_mut();
        assert_eq!(
            unsafe { state.reader.displayMode() },
            PDFDisplayMode::SinglePage
        );
        state.set_board_visible(true)?;
        let page = unsafe { pdf.pageAtIndex(0) }.ok_or("missing source page")?;
        let selection =
            unsafe { page.selectionForRange(NSRange::new(8, 30)) }.ok_or("PDF selection failed")?;
        let original = pdf::anchor(&pdf, &selection)?;
        state
            .store
            .add_mark(&pdf_book, MarkKind::Highlight, original.clone())?;
        let full_body = format!(
            "同一行的一条过程笔记。\n\n{}结尾也应显示。",
            "这段过程思考可以继续阅读。".repeat(25)
        );
        let first = state
            .store
            .create_process_note(&pdf_book, original.clone(), &full_body)?;
        let second = state.store.create_process_note(
            &pdf_book,
            original.clone(),
            "同一行的另一条，仍可分别打开。",
        )?;
        let other_notes = [2.0, 12.0, 25.0]
            .into_iter()
            .map(|y| {
                state.store.create_process_note(
                    &pdf_book,
                    crate::store::Anchor {
                        page: 0,
                        start: 0,
                        len: 4,
                        quote: format!("页尾原话 {y}"),
                        rects: vec![crate::ocr::PageRect::from_rect(rect(60.0, y, 180.0, 10.0))],
                    },
                    &format!("独立页尾注解 {y}"),
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let old_mark = state.store.create_process_note(
            &pdf_book,
            crate::store::Anchor {
                page: 0,
                start: i32::MAX as usize,
                len: 4,
                quote: "此词在原页中无可用的行坐标".into(),
                rects: vec![],
            },
            "这是一条只有页码的旧过程笔记。",
        )?;
        state.refresh_saved_mark(&second)?;
        state.refresh_process_margins(self)?;
        let group = (0..state.margin.count())
            .find(|&index| state.margin.ids(index).contains(&first.id))
            .ok_or("missing PDF margin group")?;
        assert!(state.margin.ids(group).contains(&second.id));
        assert!(
            (0..state.margin.count()).any(|index| state.margin.ids(index).contains(&old_mark.id))
        );
        let margin = state.margin.view.frame();
        let stage = state
            .primary_pane
            .convertRect_toView(state.primary_pane.bounds(), Some(&state.reader_workspace));
        assert!(margin.origin.x + margin.size.width <= stage.origin.x + stage.size.width);
        let rect = state
            .source_rects(&pdf_book, &original)
            .into_iter()
            .next()
            .ok_or("missing PDF anchor geometry")?;
        let point = NSPoint::new(
            rect.origin.x + rect.size.width / 2.0,
            rect.origin.y + rect.size.height / 2.0,
        );
        let before = state.reader_page();
        let scroll = unsafe { state.reader.documentView() }
            .and_then(|v| v.enclosingScrollView())
            .map(|v| v.contentView());
        let old_offset = scroll.as_ref().map(|v| v.bounds().origin);
        assert!(state.select_saved_mark_at(point)?);
        assert_eq!(state.selected_quote()?.anchor, original);
        assert_eq!(state.reader_page(), before);
        assert_eq!(scroll.as_ref().map(|v| v.bounds().origin), old_offset);
        assert!(state.selection_delete.isHidden());
        let tray = state.selection_actions.frame();
        let source_rect = state.reader_workspace.convertRect_fromView(rect, None);
        assert!(!crate::reader_controls::intersects(tray, source_rect));
        snapshot(&workspace, "selected-pdf")?;
        let process_button = Self::workspace_test_button(
            &workspace,
            sel!(openMarginNotes:),
            Some(group as isize + 1),
        )
        .ok_or("missing margin marker")?;
        let event = |kind| {
            unsafe {NSEvent::enterExitEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_trackingNumber_userData(
            kind,NSPoint::ZERO,NSEventModifierFlags::empty(),0.0,window.windowNumber(),None,1,1,std::ptr::null_mut(),
        )}.ok_or("missing hover test event")
        };
        let entered = event(NSEventType::MouseEntered)?;
        let exited = event(NSEventType::MouseExited)?;
        drop(state);
        window.makeKeyWindow();
        process_button.mouseEntered(&entered);
        assert!(
            cell.borrow().margin_hover.presented(),
            "hover did not show a note preview"
        );
        fn note_labels(view: &NSView) -> Vec<String> {
            if let Some(label) = view.downcast_ref::<NSTextField>() {
                return vec![label.stringValue().to_string()];
            }
            view.subviews()
                .iter()
                .flat_map(|child| note_labels(&child))
                .collect()
        }
        let quote_before_note = |view: &NSView| {
            let fields = note_labels(view);
            let quote = fields.iter().position(|label| label == &original.quote);
            let note = fields
                .iter()
                .position(|label| label.contains("同一行的一条过程笔记"));
            quote.zip(note).is_some_and(|(quote, note)| quote < note)
        };
        assert!(
            cell.borrow()
                .margin_hover
                .preview()
                .is_some_and(quote_before_note)
        );
        snapshot(&workspace, "process-hover")?;
        process_button.mouseExited(&exited);
        {
            let mut state = cell.borrow_mut();
            let departed = Instant::now() + std::time::Duration::from_secs(1);
            state.margin_hover.update_pointer(departed, true);
            assert!(state.margin_hover.presented());
            state.margin_hover.update_pointer(departed, false);
            assert!(!state.margin_hover.presented());
        }
        process_button.mouseEntered(&entered);
        unsafe { process_button.performClick(None) };
        process_button.mouseExited(&exited);
        assert!(!cell.borrow().margin_hover.presented());
        let pinned = cell
            .borrow()
            .pinned_notes
            .as_ref()
            .map(|panel| panel.view.clone())
            .ok_or("the marker did not open pinned notes")?;
        let view: &NSView = &pinned;
        let fields = note_labels(view);
        assert!(fields.iter().any(|text| text.contains("结尾也应显示。")));
        assert!(fields.iter().any(|text| text.contains("同一行的另一条")));
        assert!(
            fields
                .iter()
                .any(|text| text.contains("只有页码的旧过程笔记"))
        );
        assert!(fields.iter().any(|text| text == "第 1 页过程笔记 · 6"));
        for note in &other_notes {
            assert!(
                Self::workspace_test_button(
                    view,
                    sel!(openMarginNoteDetail:),
                    Some(note.id as isize)
                )
                .is_some()
            );
        }
        assert!(quote_before_note(view));
        snapshot(view, "process-list")?;

        // Drive the actual ReaderWindow event route, including all four
        // direction keys and focus inside an editable note.
        window.makeFirstResponder(None);
        for (key, character, page) in [
            (124, NSRightArrowFunctionKey, 1),
            (125, NSDownArrowFunctionKey, 2),
            (123, NSLeftArrowFunctionKey, 1),
            (126, NSUpArrowFunctionKey, 0),
        ] {
            window.sendEvent(&arrow(key, character));
            assert_eq!(cell.borrow().reader_page(), Some(page));
            assert!(
                cell.borrow()
                    .pinned_notes
                    .as_ref()
                    .is_some_and(|note| std::ptr::eq(&*note.view, &*pinned))
            );
        }
        let first_responder = cell.borrow().editor.clone();
        assert!(window.makeFirstResponder(Some(&first_responder)));
        window.sendEvent(&arrow(124, NSRightArrowFunctionKey));
        assert_eq!(cell.borrow().reader_page(), Some(0));
        // Turning pages, moving away and closing an unrelated menu leave
        // the same in-window panel open until the user explicitly closes it.
        self.close_navigation();
        assert!(cell.borrow().pinned_notes.is_some());
        let all_notes = Self::workspace_test_button(view, sel!(openBookProcessNotes:), None)
            .ok_or("missing all-book notes action")?;
        unsafe { all_notes.performClick(None) };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let ready = {
                let mut state = cell.borrow_mut();
                let State {
                    reading_records,
                    root,
                    ..
                } = &mut *state;
                let records = reading_records
                    .as_mut()
                    .ok_or("missing book-wide process notes")?;
                records.poll(self, root);
                records.rehearsed_ready()
            };
            if ready {
                break;
            }
            if Instant::now() >= deadline {
                return Err("book notes search timed out".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
        }
        assert_eq!(
            cell.borrow()
                .reading_records
                .as_ref()
                .unwrap()
                .rehearsed_ids()
                .len(),
            6
        );
        cell.borrow()
            .reading_records
            .as_ref()
            .unwrap()
            .window
            .orderOut(None);
        let close = Self::workspace_test_button(view, sel!(closePinnedProcessNotes:), None)
            .ok_or("missing close button")?;
        unsafe { close.performClick(None) };
        assert!(cell.borrow().pinned_notes.is_none());
        let follow = Self::workspace_test_button(&workspace, sel!(togglePageProcessNotes:), None)
            .ok_or("missing process-notes toolbar control")?;
        let previous = Self::workspace_test_button(&workspace, sel!(previousPage:), None)
            .ok_or("missing previous-page control")?;
        {
            let mut state = cell.borrow_mut();
            state.go_to_page(0)?;
            let page = unsafe { pdf.pageAtIndex(1) }.ok_or("missing second fixture page")?;
            for (offset, len, body) in [
                (0, 15, "第二页的笔记跟随工具栏面板。"),
                (15, 10, "相邻的第二条笔记保持分开。"),
                (25, 9, "第三条的线只连到自己的原句。"),
            ] {
                let passage = unsafe { page.selectionForRange(NSRange::new(offset, len)) }
                    .ok_or("missing second-page paragraph")?;
                state
                    .store
                    .create_process_note(&pdf_book, pdf::anchor(&pdf, &passage)?, body)?;
            }
        }
        unsafe { follow.performClick(None) };
        assert_eq!(follow.state(), NSControlStateValueOn);
        assert_eq!(cell.borrow().pinned_notes.as_ref().unwrap().pages, [0]);
        snapshot(&workspace, "process-dense")?;
        let compact = Self::workspace_test_button(&workspace,sel!(toggleMarginLength:),Some(first.id as isize))
            .ok_or("long process note has no local folding control")?;
        unsafe { compact.performClick(None) };
        assert_eq!(compact.title().to_string(), "展开全文");
        assert!(cell.borrow().pinned_notes.as_ref().unwrap().column.as_ref().unwrap().rows_are_separate());
        snapshot(&workspace, "process-folded")?;
        unsafe { compact.performClick(None) };
        assert_eq!(compact.title().to_string(), "收起");
        {
            let state = cell.borrow();
            let column = state
                .pinned_notes
                .as_ref()
                .unwrap()
                .column
                .as_ref()
                .unwrap();
            let pdf_scroll = unsafe { state.reader.documentView() }
                .and_then(|view| view.enclosingScrollView())
                .map(|scroll| scroll.contentView());
            let book_offset = pdf_scroll.as_ref().map(|clip| clip.bounds().origin);
            let note_offset = column.scroll_offset();
            column.reveal(old_mark.id);
            assert!(column.scroll_offset() > note_offset);
            assert_eq!(
                pdf_scroll.as_ref().map(|clip| clip.bounds().origin),
                book_offset
            );
        }
        window.sendEvent(&arrow(124, NSRightArrowFunctionKey));
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            let state = cell.borrow();
            state.place_pinned_notes();
            if state
                .pinned_notes
                .as_ref()
                .and_then(|notes| notes.column.as_ref())
                .is_some_and(|column| column.line_count() == 3)
            {
                break;
            }
            drop(state);
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.025));
        }
        {
            let state = cell.borrow();
            let panel = state
                .pinned_notes
                .as_ref()
                .ok_or("followed panel closed on page two")?;
            assert_eq!(panel.pages, [1]);
            let fields = note_labels(&panel.view);
            assert!(fields.iter().any(|s| s == "第二页的笔记跟随工具栏面板。"));
            assert!(!fields.iter().any(|s| s.contains("同一行的另一条")));
            assert_eq!(
                fields.len(),
                3,
                "compact annotation must only show the comment"
            );
            snapshot(&workspace, "process-follow-page-two")?;
            assert!(panel.column.as_ref().unwrap().rows_are_separate());
            assert_eq!(
                panel.column.as_ref().unwrap().line_count(),
                3,
                "source viewport {:?}, anchor geometry {:?}, column {:?}",
                state.margin_snapshot(false).map(|(_, _, _, _, area)| area),
                state
                    .store
                    .margin_notes(&pdf_book, 1)?
                    .iter()
                    .map(|(mark, _)| state.pane_anchor_rects(false, &mark.anchor))
                    .collect::<Vec<_>>(),
                panel.view.frame(),
            );
        }
        window.sendEvent(&arrow(125, NSDownArrowFunctionKey));
        {
            let state = cell.borrow();
            let panel = state
                .pinned_notes
                .as_ref()
                .ok_or("followed panel closed on an empty page")?;
            assert_eq!(panel.pages, [2]);
            assert!(
                note_labels(&panel.view)
                    .iter()
                    .any(|s| s == "这里还没有过程笔记")
            );
        }
        unsafe { previous.performClick(None) };
        assert_eq!(cell.borrow().pinned_notes.as_ref().unwrap().pages, [1]);
        unsafe { follow.performClick(None) };
        assert_eq!(follow.state(), NSControlStateValueOff);
        assert!(cell.borrow().pinned_notes.is_none());
        cell.borrow_mut().go_to_page(0)?;
        for (tag, expected) in [
            (1, PDFDisplayMode::SinglePageContinuous),
            (2, PDFDisplayMode::TwoUp),
            (0, PDFDisplayMode::SinglePage),
        ] {
            let option = Self::workspace_test_button(&workspace, sel!(selectPdfLayout:), Some(tag))
                .ok_or("missing PDF layout choice")?;
            unsafe { option.performClick(None) };
            assert_eq!(unsafe { cell.borrow().reader.displayMode() }, expected);
            assert_eq!(option.state(), NSControlStateValueOn);
            if tag == 2 {
                unsafe { follow.performClick(None) };
                {
                    let s = cell.borrow();
                    let pinned = s.pinned_notes.as_ref().unwrap();
                    assert_eq!(pinned.pages, [0, 1]);
                    let labels = note_labels(&pinned.view);
                    assert!(labels.iter().any(|v| v == "第二页的笔记跟随工具栏面板。"));
                    assert!(pinned.column.as_ref().unwrap().rows_are_separate());
                }
                unsafe { follow.performClick(None) };
            }
        }
        let excerpt_button =
            Self::workspace_test_button(&workspace, sel!(openBoardExcerpts:), None)
                .ok_or("missing existing excerpt button")?;
        let note_id = {
            let mut state = cell.borrow_mut();
            let note_id = state
                .store
                .create_reading_board(&pdf_book, "测试插入位置")?;
            state.switch_reading_board(self.mtm(), Some(note_id))?;
            state.editor.setString(&ns("前后"));
            state.editor.didChangeText();
            state.editor.setSelectedRange(NSRange::new(1, 0));
            note_id
        };
        unsafe { excerpt_button.performClick(None) };
        let chosen = cell
            .borrow()
            .board_lookup
            .as_ref()
            .and_then(|lookup| {
                let index = (0..48).find(|&index| {
                    lookup
                        .entry(index)
                        .is_some_and(|(_, id)| id == Some(old_mark.id))
                })?;
                let view = lookup.popover.contentViewController()?.view();
                Self::workspace_test_button(&view, sel!(chooseBoardLookup:), Some(index))
            })
            .ok_or("missing selectable existing excerpt")?;
        unsafe { chosen.performClick(None) };
        {
            let state = cell.borrow();
            let saved = crate::reading_boards::read(&state.store.db, note_id)?
                .2
                .body;
            assert_eq!(state.editor.string().to_string(), "前￼后");
            let cites = board::stored_reading_citations(&saved);
            assert_eq!(cites.len(), 1);
            assert_eq!(cites[0].id, old_mark.id);
            assert!(state.board_lookup.is_none());
        }

        let relation = Self::workspace_test_button(&workspace, sel!(openBoardConnection:), None)
            .ok_or("missing inline relation action")?;
        let (same_source, ids) = {
            let mut state = cell.borrow_mut();
            let mark = state
                .store
                .reading_mark(old_mark.id)?
                .ok_or("missing inserted source")?;
            let offset = state.editor.storage().length();
            state.insert_existing_excerpt(&pdf_book, &mark, offset)?;
            let selected = board::reading_occurrences(state.editor.storage());
            let ids = selected
                .iter()
                .map(|(cite, _)| cite.instance.clone())
                .collect::<Vec<_>>();
            assert_eq!(selected.len(), 2);
            assert_ne!(ids[0], ids[1]);
            (selected, ids)
        };
        unsafe {
            relation.performClick(None);
        }
        for (citation, offset) in same_source {
            self.inspect_citation(citation, NSRange::new(offset, 1), NSRect::ZERO);
        }
        unsafe {
            relation.performClick(None);
        }
        {
            let mut state = cell.borrow_mut();
            let connection = state
                .connection_editor
                .as_ref()
                .ok_or("missing selected relation draft")?;
            connection.rehearse_text("反复引用", "同一来源在两句话里用途不同。", "");
            state.save_open_connection(self)?;
            let current = state
                .connection_editor
                .as_ref()
                .ok_or("missing saved relation")?
                .read()?;
            assert_eq!(current.location.unwrap().note, Some(note_id));
            assert_eq!(current.sources, vec![old_mark.id]);
            assert_eq!(
                current
                    .occurrences
                    .iter()
                    .map(|o| Some(o.instance.clone()))
                    .collect::<Vec<_>>(),
                ids
            );
        }
        {
            let state = cell.borrow();
            let source = state.store.book_path(&pdf_book, BookFormat::Pdf)?;
            let original_pdf = std::fs::read(&source)?;
            let output = state.root.join("批注版测试.pdf");
            let skipped = pdf::export_annotated(&state.root, &pdf_book, &output)?;
            assert_eq!(skipped, 0);
            let exported = pdf::open(&output, self.mtm())?;
            let page = unsafe { exported.pageAtIndex(0) }.ok_or("missing exported page")?;
            assert!(unsafe { page.annotations() }.iter().any(|annotation| {
                unsafe { annotation.contents() }
                    .is_some_and(|comment| comment.to_string().contains("结尾也应显示。"))
            }));
            assert_eq!(std::fs::read(&source)?, original_pdf);
        }
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing test state")?
            .borrow_mut();
        {
            let document = state
                .document
                .clone()
                .ok_or("missing PDF for two-page selection")?;
            let first = unsafe { document.pageAtIndex(0) }.ok_or("first page missing")?;
            let second = unsafe { document.pageAtIndex(1) }.ok_or("second page missing")?;
            let first_start = unsafe { first.numberOfCharacters() }.saturating_sub(14);
            let selection = unsafe {
                document.selectionFromPage_atCharacterIndex_toPage_atCharacterIndex(
                    &first,
                    first_start,
                    &second,
                    8,
                )
            }
            .ok_or("could not build a spanning PDF selection")?;
            unsafe {
                state
                    .reader
                    .setDisplayMode(PDFDisplayMode::SinglePageContinuous);
                state.reader.setCurrentSelection(Some(&selection));
            }
            state.hide_selection_actions();
            let picked = state.selected_quote()?;
            assert_eq!(picked.anchor.page, 0);
            assert_eq!(picked.extra.first().map(|anchor| anchor.page), Some(1));
            let exact = picked.text();
            state.mark(MarkKind::Highlight)?;
            let end = state
                .store
                .marks(&pdf_book, 1)?
                .pop()
                .ok_or("missing second highlighted page")?;
            let whole = state
                .store
                .same_passage(end.id)?
                .ok_or("missing shared highlight identity")?;
            assert_eq!(whole.len(), 2);
            assert_eq!(
                Quote::from_segments(
                    pdf_book.clone(),
                    whole.into_iter().map(|m| m.anchor).collect()
                )
                .unwrap()
                .text(),
                exact
            );
            let caret = state.editor.storage().length();
            state.insert_excerpt_segments(&pdf_book, picked.anchor, picked.extra, caret)?;
            let last = board::stored_reading_citations(&state.store.board(&pdf_book)?.body)
                .pop()
                .unwrap();
            assert_eq!(state.store.same_passage(last.id)?.unwrap().len(), 2);
            assert_eq!(last.label, exact);
            unsafe {
                state.reader.setDisplayMode(PDFDisplayMode::SinglePage);
            }
        }
        state.open_library_book(self, &epub_book)?;
        state.load_epub_chapter(0, None)?;
        let before = (
            state.epub.as_ref().unwrap().chapter,
            state.epub_view.scroll_offset(),
        );
        let prior_shelf = state.reading_shelf.view.isHidden();
        let prior_height = state.reading_split.frame().size.height;
        state.set_focus(true);
        assert!(state.reading_shelf.view.isHidden() && state.reader_header.isHidden());
        assert!(state.reading_split.frame().size.height > prior_height);
        snapshot(&workspace,"focus-epub")?;
        state.set_focus(false);
        assert_eq!(state.reading_shelf.view.isHidden(),prior_shelf);
        assert!(!state.reader_header.isHidden());
        assert!((state.reading_split.frame().size.height-prior_height).abs() < 1.);
        assert_eq!(state.epub_view.scroll_offset(),before.1);
        let epub_text = state.epub_view.left.text.clone();
        drop(state);
        assert!(window.makeFirstResponder(Some(&epub_text)));
        window.sendEvent(&arrow(124, NSRightArrowFunctionKey));
        let mut state = cell.borrow_mut();
        assert_ne!(
            (
                state.epub.as_ref().unwrap().chapter,
                state.epub_view.scroll_offset()
            ),
            before
        );
        state.load_epub_chapter(1, None)?;
        let text = state.epub_view.left.text.string().to_string();
        let sample = "经验发生在我们和世界的关系中";
        let range = epub_test_range(&text, sample).ok_or("missing EPUB fixture words")?;
        state.epub_view.left.text.setSelectedRange(range);
        let anchor = state.epub_view.selected(1)?;
        let mark =
            state
                .store
                .create_process_note(&epub_book, anchor.clone(), "EPUB 页边批注。")?;
        state.refresh_saved_mark(&mark)?;
        state.epub_view.reveal(&anchor)?;
        state.refresh_process_margins(self)?;
        assert!(state.margin.ids(0).contains(&mark.id));
        let position = state.epub_view.rehearsal_point(range);
        assert!(state.select_saved_mark_at(position)?);
        assert_eq!(state.selected_quote()?.anchor.quote, sample);
        snapshot(&workspace, "selected-epub")?;
        let plugin_state = state.root.join("rust-plugin-state.json");
        std::fs::write(&plugin_state, br#"{"maintenance":true,"packages":[]}"#)?;
        state.hide_selection_actions();
        assert!(state.select_saved_mark_at(position)?);
        assert!(!state.selection_delete.isHidden());
        assert_eq!(
            state.selected_saved.as_ref().map(|(_, id)| *id),
            Some(mark.id)
        );
        assert!(state.selection_actions.bounds().size.width > 207.0);
        snapshot(&workspace, "selected-epub-delete")?;
        std::fs::remove_file(plugin_state)?;
        state.hide_selection_actions();
        state.move_epub(0, EpubTarget::Offset(0))?;
        let next = Self::workspace_test_button(&workspace, sel!(nextPage:), None)
            .ok_or("missing next-page control")?;
        drop(state);
        unsafe { follow.performClick(None) };
        assert_eq!(cell.borrow().pinned_notes.as_ref().unwrap().pages, [0]);
        unsafe { next.performClick(None) };
        {
            let state = cell.borrow();
            let panel = state
                .pinned_notes
                .as_ref()
                .ok_or("followed panel closed when changing EPUB chapter")?;
            assert_eq!(panel.pages, [1]);
            // The fixture places the annotation several screens into chapter 2.
            assert!(panel.text_bounds.unwrap().1 < anchor.start);
            assert!(!note_labels(&panel.view).iter().any(|s| s == "EPUB 页边批注。"));
        }
        for _ in 0..80 {
            if cell.borrow().epub_view.visible_text_bounds().unwrap().1 >= anchor.start {break;}
            unsafe { next.performClick(None) };
        }
        {
            let s = cell.borrow();
            let panel = s.pinned_notes.as_ref().unwrap();
            assert_eq!(panel.pages,[1]);
            assert_eq!(panel.text_bounds,s.epub_view.visible_text_bounds());
            assert!(note_labels(&panel.view).iter().any(|s| s == "EPUB 页边批注。"));
        }
        unsafe { follow.performClick(None) };
        let mut state = cell.borrow_mut();
        state.epub_view.left.text.setSelectedRange(range);
        state.open_comparison(&pdf_book)?;
        state.compare.go_to_pdf_page(0)?;
        let comparison = state.compare.pdf.clone();
        let main_chapter = state.epub.as_ref().unwrap().chapter;
        drop(state);
        assert!(window.makeFirstResponder(Some(&comparison)));
        window.sendEvent(&arrow(125, NSDownArrowFunctionKey));
        let mut state = cell.borrow_mut();
        assert_eq!(state.compare.pdf_page(), Some(1));
        assert_eq!(state.epub.as_ref().unwrap().chapter, main_chapter);

        {
            let selected = state
                .epub_view
                .selected(state.epub.as_ref().ok_or("missing EPUB session")?.chapter)?;
            state.open_comparison(&pdf_book)?;
            state.shown_quote = Some(Quote {
                book_id: epub_book.clone(),
                anchor: selected,
                extra: Vec::new(),
            });
            state.collect_common_excerpt()?;
            state.shown_quote = Some(Quote {
                book_id: pdf_book.clone(),
                anchor: original.clone(),
                extra: Vec::new(),
            });
            state.collect_common_excerpt()?;
            state.write_common_process(self)?;
            state
                .process_editor
                .as_ref()
                .ok_or("missing shared process editor")?
                .rehearse_typing("这份注解应由两本书共用。");
            let note = {
                let State {
                    process_editor,
                    store,
                    ..
                } = &mut *state;
                process_editor.as_ref().unwrap().commit(store)?
            };
            let places = state.store.process_note_places(note)?;
            assert_eq!(places.len(), 2);
            for place in &places {
                state.refresh_saved_mark(place)?;
                assert!(
                    state
                        .store
                        .margin_notes(&place.book_id, place.anchor.page)?
                        .iter()
                        .any(|(mark, body)| mark.id == place.id
                            && body == "这份注解应由两本书共用。")
                );
            }
            let question = state.store.create_question(None, "关联共同注解")?;
            assert!(state.store.link_reading(places[1].id, question)?);
            assert_eq!(state.store.reading_questions(note)?, vec![question]);
            assert_eq!(state.store.reading_questions(places[1].id)?, vec![question]);
        }
        Ok(vec![
            "opened the in-window folder drawer under its control, selected folders, and dismissed it from the reader",
            "opening two books through the shelf kept it visible, selected the current book and allowed manual collapse",
            "reading title and search fit with the shelf and notes open at the minimum window width",
            "selected an entire existing PDF and EPUB highlight from its rendered position",
            "kept PDF page and scroll location fixed while selecting a saved highlight",
            "kept the selection toolbar outside the quoted line",
            "grouped overlapping PDF notes and showed the EPUB note in the page margin",
            "showed a page-only legacy note in the margin even without text geometry",
            "showed all six page notes from a two-note badge, kept the same panel open during page turns, and showed the complete book notes filter",
            "kept the toolbar panel open while following notes across two annotated PDF pages and an empty page",
            "updated the toolbar panel on EPUB chapter navigation with the expected chapter note",
            "routed native direction keys to the PDF, EPUB, or focused comparison book and kept writing fields editable",
            "displayed the exact passage before the commentary in both the hover and opened note",
            "inserted an existing excerpt into a second note at the saved caret through the actual chooser without creating another source",
            "selected two occurrences of the same original passage directly from the note and saved the ordered relation",
            "exported readable PDF annotations and preserved the exact source file bytes",
            "saved one two-page PDF highlight and inserted the complete two-page quote as a single citation",
            "saved one process note from PDF and EPUB and found the same comment and question from each book",
        ])
    }

    fn smoke_migrated_library(&self) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("试用库没有打开。")?
            .borrow_mut();
        let all = state.store.books()?;
        for (index, book) in all.iter().enumerate() {
            objc2::rc::autoreleasepool(|_| -> Result<()> {
                let path = state.store.book_path(&book.id, book.format)?;
                match book.format {
                    BookFormat::Pdf => {
                        crate::pdf::open(&path, self.mtm())?;
                    }
                    BookFormat::Epub => {
                        let mut document = crate::epub::Publication::open(&path)?;
                        document
                            .chapter(book.page)
                            .map_err(|e| format!("第 {} 本书的起始章节无法打开：{e}", index + 1))?;
                    }
                }
                Ok(())
            })?;
        }
        let sample = {
            let mut q=state.store.db.prepare(
                "WITH samples AS (
                    SELECT m.id,a.quality,dense_rank() OVER(PARTITION BY a.quality ORDER BY m.book_id) AS book,
                        row_number() OVER(PARTITION BY a.quality,m.book_id ORDER BY m.page,m.id) AS record
                    FROM legacy_migration_anchors a JOIN marks m ON m.id=a.mark_id
                    WHERE a.quality IN ('epub_matched_text','pdf_saved_geometry','pdf_matched_text','pdf_ocr_matched_lines','page_only','chapter_only','zotero_saved_geometry')
                ) SELECT id,quality FROM samples WHERE book<=3 AND record=1 ORDER BY quality,id"
            )?;
            q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        if sample.len() < 12 {
            return Err("未找到足够的真实 PDF、EPUB 和 Zotero 抽查项目。".into());
        }
        for (id, quality) in &sample {
            let mark = state
                .store
                .reading_mark(*id)?
                .ok_or("抽查的迁移记录缺失。")?;
            state
                .open_reading_record(self, *id)
                .map_err(|e| format!("旧记录定位检查（{quality}）失败：{e}"))?;
            if !state.reader_visible()
                || state.preview.as_ref().map(|preview| preview.id) != Some(*id)
            {
                return Err("阅读记录无法在原文中打开。".into());
            }
            if quality.starts_with("epub") || quality == "chapter_only" {
                if state.epub.as_ref().map(|e| e.chapter) != Some(mark.anchor.page) {
                    return Err("旧 EPUB 引用跳转到了不同章节。".into());
                }
                if quality == "epub_matched_text"
                    && state.epub_view.selected(mark.anchor.page)?.quote != mark.anchor.quote
                {
                    return Err("旧 EPUB 高亮选中了不同的文字。".into());
                }
            } else if state.reader_page() != Some(mark.anchor.page) {
                return Err("旧 PDF 标记跳转到了不同页面。".into());
            }
            state.close_preview();
        }
        let page_only_notes = {
            let mut query = state.store.db.prepare(
                "SELECT m.id,m.book_id,m.page FROM legacy_migration_anchors a
                 JOIN process_notes p ON p.mark_id=a.mark_id JOIN marks m ON m.id=p.mark_id
                 WHERE a.quality='page_only' ORDER BY m.book_id,m.page,m.id",
            )?;
            query
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, usize>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (id, book, page) in page_only_notes {
            state.open_library_book(self, &book)?;
            state.go_to_page(page)?;
            state.reader_workspace.layoutSubtreeIfNeeded();
            state.refresh_process_margins(self)?;
            if state.margin.marker_for(id).is_none() {
                return Err("一条只有页码的旧过程笔记没有出现在页边。".into());
            }
        }
        let links = {
            let mut q=state.store.db.prepare("SELECT question_id,mark_id FROM question_reading_links ORDER BY question_id,mark_id")?;
            q.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        if links.is_empty() {
            return Err("原版问题回链未迁入。".into());
        }
        for (question, mark) in &links {
            if !state
                .store
                .question_reading_links(*question)?
                .iter()
                .any(|v| v.id == *mark)
                || !state.store.reading_questions(*mark)?.contains(question)
            {
                return Err("问题与阅读笔记未能双向对应。".into());
            }
        }
        let (question, mark) = links[0];
        state.show_card_question(self, question)?;
        if !state
            .questions
            .as_ref()
            .is_some_and(|q| q.rehearsed_question_editor(question))
        {
            return Err("阅读笔记无法打开原问题。".into());
        }
        state.open_reading_record(self, mark)?;
        state.close_preview();
        let linked_boards = {
            let mut q = state
                .store
                .db
                .prepare("SELECT book_id,board_id,question_id FROM reading_note_questions")?;
            q.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (book, board, question) in linked_boards {
            if !state
                .store
                .linked_reading_notes(question)?
                .iter()
                .any(|r| r.id == Some(board))
                || !state
                    .store
                    .reading_note_questions(&book, Some(board))?
                    .contains(&question)
            {
                return Err("笔记板和问题未能双向对应。".into());
            }
            state.open_library_book(self, &book)?;
            state.switch_reading_board(self.mtm(), Some(board))?;
        }
        let history = crate::workspace_history::entries(&state.store)?;
        if history
            .iter()
            .filter(|row| {
                matches!(
                    row.target,
                    crate::workspace_history::Target::ReadingBoard(..)
                )
            })
            .count()
            < 273
        {
            return Err("原版笔记板版本未出现在修改记录。".into());
        }
        let mut source_version = None;
        for entry in &history {
            let crate::workspace_history::Target::ReadingBoard(board_id, version) = entry.target
            else {
                continue;
            };
            let (body, at): (String, i64) = state.store.db.query_row(
                "SELECT body,saved_at FROM reading_board_history WHERE id=?1",
                [version],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if crate::legacy_migration::archived_board_revision(
                &state.store.db,
                board_id,
                version,
                &body,
                at,
            )?
            .is_some_and(|revision| {
                !crate::legacy_migration::historical_sources(&revision).is_empty()
            }) {
                source_version = Some((board_id, version));
                break;
            }
        }
        let (note, version) = source_version.ok_or("旧阅读笔记的历史原文未找到。")?;
        let (book, _, _) = crate::reading_boards::read(&state.store.db, note)?;
        state.open_library_book(self, &book)?;
        state.set_board_visible(true)?;
        state.switch_reading_board(self.mtm(), Some(note))?;
        state.show_board_history(self, note, version)?;
        assert!(!state.historical_sources.is_empty());
        self.close_navigation();
        println!(
            "Opened {} physical books and {} located records; verified {} reading-to-question links in both directions.",
            all.len(),
            sample.len(),
            links.len()
        );
        Ok(vec![
            "all migrated book files opened with the native PDF or EPUB parser",
            "opened samples of migrated PDF, EPUB, OCR and Zotero marks from the actual reader",
            "verified reading note backlinks in both directions and opened both endpoints",
            "reopened the migrated reading boards and opened an archived revision with its original quoted passages",
        ])
    }

    fn smoke_interface(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let capture = |view: &NSView, name: &str| -> Result<()> {
            if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
                capture_test_view(view, &PathBuf::from(dir).join(format!("parity-{name}.png")))?;
            }
            Ok(())
        };
        let root = state.root.clone();
        let State {
            questions, store, ..
        } = &mut *state;
        let view = questions.get_or_insert_with(|| Questions::new(self));
        let workspace = view.window.contentView().ok_or("missing graph workspace")?;
        view.show(self, store)?;
        view.author_letter(self)?;
        capture(&workspace, "letter")?;
        view.finish_author_letter(store)?;
        assert!(crate::first_run::read_letter(&Store::open(&root)?)?);
        view.hide_first_run_for_test();
        let page = view.create_page(self, store, "阅读如何改变判断？")?;
        let first = store.create_question_record(
            page,
            &crate::questions::NewRecord {
                title: "经验变化的条件".into(),
                body: "原始判断。".into(),
                is_answer: false,
                origin: "自己的思考".into(),
                source: String::new(),
            },
        )?;
        let second = store.create_question(Some(page), "语言和经验的关系")?;
        let saved = store.create_question(Some(second), "暂时收起的子问题")?;
        store.link_questions(first, saved, "启发")?;
        assert_eq!(store.manual_question_links(first)?[0].other, saved);
        store.archive_question_branch(saved)?;
        assert!(store.manual_question_links(first)?.is_empty());
        assert!(store.question_children(second)?.is_empty());
        assert_eq!(store.question_history(saved)?.len(), 1);
        store.restore_question_branch(saved)?;
        assert_eq!(store.manual_question_links(first)?[0].other, saved);
        store.archive_question_branch(saved)?;
        view.show(self, store)?;
        view.open_canvas_question(store, first)?;
        capture(&workspace, "question")?;
        view.close_editor(store)?;
        store.create_cross("语言作用于判断的时刻", &[first, second])?;
        view.show(self, store)?;
        capture(&workspace, "graph")?;
        store.create_card(&crate::cards::Content {
            thought: "还没决定放到哪里的一张卡片。".into(),
            ..Default::default()
        })?;
        view.toggle_cards(self, store)?;
        capture(&workspace, "cards")?;
        view.toggle_cards(self, store)?;
        let alternate = view.create_page(self, store, "另一本问题页")?;
        let alternate_child = store.create_question_record(
            alternate,
            &crate::questions::NewRecord {
                title: "同一段文字在不同的阅读阶段，为什么会产生不同的理解？".into(),
                body: "第一次读这段话时，我留意的是作者如何定义经验。再读时，我想知道的是，自己的经历为什么会改变对这句话的判断。".into(),
                origin: "自己的思考".into(),
                source: "阅读札记 · 第三章".into(),
                is_answer: false,
            },
        )?;
        view.show(self, store)?;
        capture(&workspace, "long-title")?;
        view.open_canvas_question(store, alternate_child)?;
        capture(&workspace, "source-detail")?;
        view.close_editor(store)?;
        let collection = store.create_question_collection("汇总阅读问题", &[page, alternate])?;
        view.switch_page(self, store, collection)?;
        assert!(view.rehearsal_node_frame(first).is_some());
        assert!(
            store
                .place_collection_question(collection, first, alternate_child)
                .is_ok()
        );
        assert!(
            store
                .place_collection_question(collection, alternate_child, first)
                .is_err()
        );
        assert_eq!(store.question_parent(first)?.unwrap().0, page);
        let local = store.create_collection_record(
            collection,
            first,
            &crate::questions::NewRecord {
                title: "汇总页中的观察".into(),
                body: "只调整汇总页的排列。".into(),
                origin: "自己的思考".into(),
                source: String::new(),
                is_answer: false,
            },
        )?;
        assert_eq!(store.question_root(local)?, collection);
        let projected = store
            .collection_projection(collection, &store.questions()?)?
            .unwrap();
        assert_eq!(
            projected
                .iter()
                .find(|item| item.id == local)
                .unwrap()
                .parent,
            Some(first)
        );
        store.hide_collection_question(collection, first)?;
        assert!(
            store
                .question_children(page)?
                .iter()
                .any(|(id, _)| *id == first)
        );
        let projected = store
            .collection_projection(collection, &store.questions()?)?
            .unwrap();
        assert!(
            !projected
                .iter()
                .any(|item| item.id == first || item.id == local)
        );
        view.switch_page(self, store, page)?;
        let normal = view
            .window
            .contentView()
            .ok_or("missing toolbar window")?
            .bounds()
            .size;
        assert!(
            view.window
                .styleMask()
                .contains(NSWindowStyleMask::FullSizeContentView)
        );
        assert_eq!(
            view.window.titleVisibility(),
            NSWindowTitleVisibility::Hidden
        );
        let inset = view.rehearsed_toolbar_right_inset();
        assert!(inset.0 > inset.1 && inset.1 < 30.0);
        view.window.setContentSize(NSSize::new(854.0, 640.0));
        let resized = view.rehearsed_toolbar_right_inset();
        assert!((resized.0 - inset.0).abs() <= 1.0 && (resized.1 - inset.1).abs() <= 1.0);
        view.window.setContentSize(normal);
        view.show_settings(self)?;
        let close = Self::workspace_test_button(&workspace, sel!(closeWorkspaceSettings:), None)
            .ok_or("missing settings close button")?;
        let heading = std::iter::successors(unsafe { close.superview() }, |parent| unsafe {
            parent.superview()
        })
        .find(|parent| {
            parent
                .identifier()
                .is_some_and(|name| *name == *ns("workspace-settings-heading"))
        })
        .ok_or("missing settings heading")?;
        let settings = unsafe { heading.superview() }.ok_or("missing settings content")?;
        for height in [640.0, 878.0, normal.height] {
            view.window
                .setContentSize(NSSize::new(normal.width, height));
            workspace.layoutSubtreeIfNeeded();
            let frame = heading.frame();
            let top = frame.origin.y + frame.size.height;
            assert!(
                (settings.bounds().size.height - top).abs() < 1.0,
                "settings header has a gap at height {height}: {top} vs {:?}",
                settings.bounds()
            );
            let scroll = settings.subviews().iter()
                .find_map(|v| v.downcast::<NSScrollView>().ok())
                .ok_or("missing settings scroll area")?;
            assert!(scroll.contentView().bounds().origin.y.abs() < 1.0,
                    "top settings row slipped under the header at {height}");
            if height == 878.0 {
                capture(&workspace, "settings-tall")?;
            }
        }
        capture(&workspace, "settings")?;
        view.close_settings();
        use crate::plugins::{FIRST_PACKAGE, IMPORT, INSTALL, MANAGE_BUILTIN, Tile};
        view.show_preference(self, store, crate::workspace_settings::Preference::Plugins)?;
        for (tag, label) in [(INSTALL, "从文件安装"), (IMPORT, "导入原版")] {
            let control =
                Self::workspace_test_button(&workspace, sel!(openNativePlugins:), Some(tag))
                    .ok_or("missing native plugin action")?;
            assert_eq!(control.title().to_string(), label);
        }
        let builtin =
            Self::workspace_test_button(&workspace, sel!(openNativePlugins:), Some(MANAGE_BUILTIN))
                .ok_or("missing native maintenance tile")?;
        assert_eq!(
            NSAccessibility::accessibilityLabel(&*builtin)
                .unwrap()
                .to_string(),
            "万用删除，已停用"
        );
        capture(&workspace, "plugins")?;
        view.close_preference();

        let mut sample = crate::plugins::tiles(store.root())?;
        for (index, (name, author)) in [
            ("关键词索引", "阅读辅助"),
            ("摘录整理", "外部工具"),
            ("文献地图", "阅读辅助"),
            ("文本比较", "外部工具"),
            ("引用核对", "外部工具"),
            ("来源检查", "阅读辅助"),
        ]
        .into_iter()
        .enumerate()
        {
            sample.push(Tile {
                title: name.into(),
                detail: author.into(),
                enabled: index % 2 == 0,
                action: FIRST_PACKAGE + index as isize,
            });
        }
        view.window
            .setContentSize(NSSize::new(1050.0, normal.height));
        let sample_grid = crate::plugin_hub::show(self, &workspace, &sample);
        sample_grid.setHidden(false);
        for (width, columns) in [(1050.0, 4), (800.0, 3)] {
            view.window
                .setContentSize(NSSize::new(width, normal.height));
            workspace.layoutSubtreeIfNeeded();
            let positions = sample
                .iter()
                .map(|tile| {
                    Self::workspace_test_button(
                        &sample_grid,
                        sel!(openNativePlugins:),
                        Some(tile.action),
                    )
                    .map(|button| button.convertPoint_toView(NSPoint::ZERO, Some(&workspace)))
                    .ok_or("plugin tile is missing after resizing")
                })
                .collect::<std::result::Result<Vec<_>, _>>()?;
            assert!(
                positions[..columns]
                    .windows(2)
                    .all(|pair| pair[0].y == pair[1].y && pair[0].x < pair[1].x)
            );
            assert!(
                positions[columns].y < positions[0].y && positions[columns].x == positions[0].x
            );
            capture(&workspace, &format!("plugins-grid-{columns}"))?;
        }
        sample_grid.removeFromSuperview();
        view.window.setContentSize(normal);
        view.show_zotero_consent(self)?;
        capture(&workspace, "zotero")?;
        view.close_zotero_consent();
        let mut revision = store.question_revision(first, None)?;
        revision.body = "修订后的判断。".into();
        revision.reason = "核对了两段证据。".into();
        store.save_question(first, &revision)?;
        let mut history_position = 0;
        for i in 0..16 {
            let mut revision = store.question_revision(second, None)?;
            revision.body = format!("另一个问题的第 {} 次修订。", i + 1);
            revision.reason = "补充证据。".into();
            store.save_question(second, &revision)?;
        }
        let main_window = view.window.clone();
        let library_button = view.library_picker().clone();
        drop(state);
        let click = |root: &NSView, action: Sel, tag: Option<isize>| -> Result<()> {
            let button =
                Self::workspace_test_button(root, action, tag).ok_or("missing workspace action")?;
            unsafe { button.performClick(None) };
            Ok(())
        };
        click(&workspace, sel!(openWorkspaceSync:), None)?;
        let menu = self
            .ivars()
            .navigation
            .borrow()
            .as_ref()
            .and_then(|menu| {
                if menu.isShown() {
                    menu.contentViewController().map(|view| view.view())
                } else {
                    None
                }
            })
            .ok_or("sync menu did not open")?;
        capture(&menu, "sync-menu")?;
        use crate::native_sync::Operation;
        let check_sync_actions = |pane: &NSView| -> Result<()> {
            for action in [Operation::Check, Operation::Upload, Operation::Download] {
                let button = Self::workspace_test_button(
                    pane,
                    sel!(openNativeDataSync:),
                    Some(action as isize),
                )
                .ok_or("missing visible cloud action")?;
                assert_eq!(button.title().to_string(), action.title());
                assert!(button.isEnabled());
            }
            Ok(())
        };
        check_sync_actions(&menu)?;
        click(&menu, sel!(openWorkspacePreference:), Some(0))?;
        check_sync_actions(&workspace)?;
        capture(&workspace, "sync-settings")?;
        click(&workspace, sel!(closeWorkspacePreference:), None)?;

        click(&workspace, sel!(showWorkspaceHistory:), None)?;
        {
            let state = self.ivars().state.get().ok_or("missing state")?.borrow();
            let questions = state.questions.as_ref().ok_or("missing question graph")?;
            while let Some(target) = questions.history_target(history_position) {
                if target == crate::workspace_history::Target::Question(first) {
                    break;
                }
                history_position += 1;
            }
            assert!(questions.history_target(16).is_some());
            assert_eq!(
                questions.history_target(history_position),
                Some(crate::workspace_history::Target::Question(first))
            );
        }
        capture(&workspace, "history")?;
        let target = Self::workspace_test_button(
            &workspace,
            sel!(openWorkspaceHistoryEntry:),
            Some(history_position as isize),
        )
        .ok_or("missing history record control")?;
        let scroll = target
            .enclosingScrollView()
            .ok_or("history has no scroll view")?;
        let clip = scroll.contentView();
        let initial = clip.bounds().origin;
        target.scrollRectToVisible(target.bounds());
        assert_ne!(clip.bounds().origin, initial);
        unsafe { target.performClick(None) };
        {
            let mut state = self
                .ivars()
                .state
                .get()
                .ok_or("missing state")?
                .borrow_mut();
            let State {
                questions, store, ..
            } = &mut *state;
            let questions = questions.as_mut().ok_or("missing graph")?;
            assert!(questions.rehearsed_question_editor(first));
            questions.close_editor(store)?;
        }

        unsafe { library_button.performClick(None) };
        let picker = self
            .ivars()
            .navigation
            .borrow()
            .as_ref()
            .and_then(|menu| {
                if menu.isShown() {
                    menu.contentViewController().map(|view| view.view())
                } else {
                    None
                }
            })
            .ok_or("library picker did not open")?;
        assert!(Self::workspace_test_button(&picker, sel!(openZotero:), None).is_some());
        click(&picker, sel!(openShelf:), None)?;
        assert!(self.ivars().navigation.borrow().is_none());
        let cell = self
            .ivars()
            .state
            .get()
            .ok_or("missing application state")?;
        let state = cell.borrow();
        assert!(state.reader_visible());
        assert!(!state.window.isVisible());
        assert!(
            state
                .reader_workspace
                .window()
                .is_some_and(|window| std::ptr::eq(&*window, &*main_window))
        );
        capture(&workspace, "shelf")?;
        drop(state);

        self.back_to_library_picker(sel!(backToLibraryPicker:), &library_button);
        assert!(!cell.borrow().reader_visible());
        assert!(
            self.ivars()
                .navigation
                .borrow()
                .as_ref()
                .is_some_and(|menu| menu.isShown())
        );
        self.close_navigation();
        self.open_shelf(sel!(openShelf:), &library_button);
        let mut state = cell.borrow_mut();
        let book = state.store.import_book(fixture)?;
        state.reload_books()?;
        state.open_library_book(self, &book)?;
        state.set_shelf_rail_visible(false);
        state.set_board_visible(true)?;
        state.pdf_layout_choice=Some(crate::reader_header::PdfLayout::Single);
        state.go_to_page(0)?;
        state.track_jump(|s| s.go_to_page(2))?;
        assert_eq!(state.reader_page(),Some(2));
        state.navigate(self,false)?;
        assert_eq!(state.reader_page(),Some(0));
        state.navigate(self,true)?;
        assert_eq!(state.reader_page(),Some(2));
        state.navigate(self,false)?;
        state.zoom_pdf(1)?;
        let zoom=unsafe{state.reader.scaleFactor()};
        state.persist_position()?;
        state.remember_pdf();
        state.set_pdf_zoom_mode(PdfZoomMode::Width)?;
        let current=state.current.clone().unwrap();
        state.resume_pdf(&current);
        assert!((unsafe{state.reader.scaleFactor()}-zoom).abs()<0.01);
        assert!(state.pdf_zoom_mode==PdfZoomMode::Custom);
        state.set_pdf_zoom_mode(PdfZoomMode::Width)?;
        let note = state.store.blank_reading_board(&book)?;
        state.switch_reading_board(self.mtm(), Some(note))?;
        state.board_title.setStringValue(&ns("读书记下的判断"));
        state
            .editor
            .setString(&ns("把第一页留下的判断与后面遇到的问题联系起来。"));
        state.draft_due.changed(Instant::now());
        state.flush_draft()?;
        capture(&workspace, "reader")?;
        assert_eq!(
            crate::reading_boards::read(&state.store.db, note)?.1,
            "读书记下的判断"
        );
        state
            .store
            .add_reading_note_topic(&book, Some(note), "判断")?;
        state.store.link_reading_note(&book, Some(note), first)?;
        assert_eq!(state.store.linked_reading_notes(first)?[0].id, Some(note));
        assert_eq!(
            state.store.reading_note_topics(&book, Some(note))?,
            ["判断"]
        );
        crate::mark_colors::set_preference(&state.store.db, false, 2)?;
        crate::mark_colors::set_preference(&state.store.db, true, 1)?;
        let document = state.document.as_ref().ok_or("missing reading fixture")?;
        let selection = unsafe { document.pageAtIndex(0) }
            .and_then(|page| unsafe { page.selectionForRange(NSRange::new(0, 4)) })
            .ok_or("missing sample text for color")?;
        let anchor = pdf::anchor(document, &selection)?;
        let high = state
            .store
            .add_mark(&book, MarkKind::Highlight, anchor.clone())?;
        let process = state
            .store
            .create_process_note(&book, anchor, "过程笔记颜色单独保留。")?;
        let reopened = Store::open(&root)?;
        assert_eq!(reopened.reading_mark(high.id)?.unwrap().color, 2);
        assert_eq!(reopened.reading_mark(process.id)?.unwrap().color, 1);
        let second_note = state.store.blank_reading_board(&book)?;
        state.switch_reading_board(self.mtm(), Some(second_note))?;
        state.board_title.setStringValue(&ns("另一个独立的想法"));
        state.editor.setString(&ns("这篇没有引用，也要独立保留。"));
        state.draft_due.changed(Instant::now());
        state.flush_draft()?;
        state.finish_reading(self)?;
        assert!(!state.reader_visible());
        assert!(main_window.isVisible());
        state.show_articles(self, None)?;
        let State {
            articles, store, ..
        } = &mut *state;
        let articles = articles.as_mut().ok_or("missing writing workspace")?;
        let workspace = articles
            .window
            .contentView()
            .ok_or("missing writing panel")?;
        capture(&workspace, "writing")?;
        articles.set_view_mode(true);
        articles.ready_for_writing(store)?;
        capture(&workspace, "my-writing")?;
        articles.rehearse_long_list(store)?;
        capture(&workspace, "long-writing-list")?;
        articles.set_view_mode(false);
        articles.notes.select(store, 0)?;
        articles
            .notes
            .rehearse_edit("第二篇笔记换个标题", "在文稿入口接着写。");
        articles.notes.flush(store)?;
        let saved = crate::reading_boards::read(&store.db, second_note)?;
        assert_eq!(saved.1, "第二篇笔记换个标题");
        assert_eq!(board::searchable_text(&saved.2.body), "在文稿入口接着写。");
        assert!(
            matches!(articles.notes.source(), Some(crate::writing_notes::Target::Note(_, Some(id))) if id == second_note)
        );
        state.close_articles(self)?;
        state.resume_reader(self)?;
        assert_eq!(state.editor.string().to_string(),"在文稿入口接着写。");
        assert_eq!(state.board_title.stringValue().to_string(),"第二篇笔记换个标题");
        state.editor.setString(&ns("再回到书中继续写。"));
        state.draft_due.changed(Instant::now());
        state.show_articles(self,None)?;
        assert_eq!(state.articles.as_ref().unwrap().notes.rehearse_body(),"再回到书中继续写。");
        state.close_articles(self)?;
        state.articles=None;
        state.show_articles(self,None)?;
        assert_eq!(state.articles.as_ref().unwrap().notes.rehearse_body(),"再回到书中继续写。");
        Ok(vec![
            "round-tripped the active draft through both editors and a recreated writing window",
            "opened the first-run letter, graph, question overlay, card collection and compact book shelf",
            "opened the library picker, shelf and reader in one host window and returned from the shelf to the picker",
            "kept toolbar actions pinned at two widths, exposed three cloud actions in the menu and settings, and opened an older revision after scrolling",
            "saved inline note titles and separate contents, then edited and reopened them through the writing workspace",
            "reorganized a question collection, rejected a cyclic move, and preserved the original page hierarchy",
            "restored an archived subtree and verified separate ordinary and process note colors",
        ])
    }

    fn smoke_question_pages(&self) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let State {
            questions,
            store,
            root,
            ..
        } = &mut *state;
        let view = questions.get_or_insert_with(|| Questions::new(self));
        let first = view.create_page(self, store, "阅读如何改变判断？")?;
        let first_child = store.create_question_record(
            first,
            &crate::questions::NewRecord {
                title: "经验变化的条件".into(),
                body: "原始判断。".into(),
                is_answer: false,
                origin: "自己的思考".into(),
                source: String::new(),
            },
        )?;
        view.show_question(self, store, first_child)?;
        assert_eq!(view.rehearsal_editor_state(), (true, false));
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            let editor = view.editor_content().ok_or("missing question editor")?;
            capture_test_view(
                &editor,
                &PathBuf::from(directory).join("question-reading.png"),
            )?;
        }
        view.rehearse_question_detail(self, store, first, first_child)?;
        let reopened = Store::open(root)?;
        let thoughts = reopened.question_thoughts(first_child)?;
        let response = thoughts[0].reply.as_ref().ok_or("missing restored reply")?;
        assert_eq!(response.0, "我现在的回答。");
        assert!(response.1 >= thoughts[0].created_at);
        assert_eq!(reopened.question_excerpts(first_child)?.len(), 2);
        assert_eq!(
            reopened.question_thought_draft(first_child)?,
            Default::default()
        );
        drop(reopened);
        view.begin_revision();
        assert_eq!(view.rehearsal_editor_state(), (true, true));
        view.rehearsal_text("经验变化的条件", "这份草稿属于第一个问题页。", "");
        let second = view.create_page(self, store, "如何理解书中原话？")?;
        let second_child = view.create(self, store, "记录不同解释")?;
        let cross = view.create_cross(self, store, "阅读连接判断", &[first_child, second_child])?;
        assert_eq!(store.question_root(cross)?, second);
        assert_eq!(
            view.rehearsal_label(second_child).as_deref(),
            Some("1  记录不同解释")
        );
        assert_eq!(
            view.rehearsal_label(cross).as_deref(),
            Some("X1  阅读连接判断")
        );
        assert!(view.rehearsal_node_frame(first_child).is_none());
        assert_eq!(
            store.question_detail(first_child)?.draft.body,
            "这份草稿属于第一个问题页。"
        );
        view.switch_page(self, store, first)?;
        assert!(view.rehearsal_node_frame(second_child).is_none());
        assert_eq!(
            view.rehearsal_label(first_child).as_deref(),
            Some("1  经验变化的条件")
        );
        view.switch_page(self, store, second)?;
        assert_eq!(Store::open(root)?.active_question_page()?, Some(second));
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            let content = view.window.contentView().ok_or("missing graph window")?;
            capture_test_view(&content, &PathBuf::from(directory).join("homepage.png"))?;
        }
        view.show_question(self, store, first_child)?;
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            let editor = view.editor_content().ok_or("missing question editor")?;
            capture_test_view(
                &editor,
                &PathBuf::from(directory).join("question-editor.png"),
            )?;
        }
        view.close_editor(store)?;
        assert!(!view.rehearsal_editor_state().0);
        view.rehearse_card_drawer(self, store)?;
        assert!(
            store
                .card_list(&crate::cards::Filter::default(), None)?
                .iter()
                .any(|card| card.preview.contains("还没有归位"))
        );
        let long_card = crate::cards::Content {
            thought: format!(
                "{}\n这段结束语需要在打开卡片时完整出现。",
                "我想把阅读时来不及写清楚的念头先记在这里。".repeat(9)
            ),
            ..Default::default()
        };
        let oldest = store.create_card(&long_card)?;
        for index in 0..crate::cards::PAGE_SIZE {
            store.create_card(&crate::cards::Content {
                thought: format!("第 {} 张卡片", index + 1),
                ..Default::default()
            })?;
        }
        let latest = store.create_card(&long_card)?;
        view.filter_cards(self, store, false)?;
        assert_eq!(view.rehearsal_card_ids().len(), crate::cards::PAGE_SIZE);
        assert!(!view.rehearsal_card_ids().contains(&oldest));
        view.filter_cards(self, store, true)?;
        assert_eq!(view.rehearsal_card_ids().len(), crate::cards::PAGE_SIZE + 3);
        assert!(view.rehearsal_card_ids().contains(&oldest));
        assert_eq!(store.card(latest)?.content.thought, long_card.thought);
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            let content = view.window.contentView().ok_or("missing graph window")?;
            capture_test_view(&content, &PathBuf::from(directory).join("card-drawer.png"))?;
        }
        view.toggle_cards(self, store)?;
        Ok(vec![
            "independent question pages restarted numbering, retained unsaved text, and reopened the selected page",
            "cross-page sources did not change the owning page and the native editor returned to the graph",
            "answers kept their own identity and did not change sibling numbering",
            "question excerpts and later thoughts survived reopening, including the reason, origin and one timestamped reply",
            "loaded older cards past the first 60 and kept the full body of a multi-line card",
        ])
    }

    fn smoke(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let root = state.root.clone();
        let mut checks = Vec::new();
        let id = state.store.import_book(fixture)?;
        state.reload_books()?;
        let book = state
            .books
            .iter()
            .find(|b| b.id == id)
            .ok_or("book unavailable")?
            .clone();
        state.open_book(book, self.mtm())?;
        let document = state.document.clone().ok_or("document unavailable")?;
        let reader = state.reader.clone();
        let content = state
            .window
            .contentView()
            .ok_or("reading window unavailable")?;
        let original_size = content.frame().size;
        state.window.setContentSize(state.window.contentMinSize());
        content.layoutSubtreeIfNeeded();
        let books = state.books_menu.frame();
        let search = state.search_button.frame();
        if books.origin.x + books.size.width + 8.0 > search.origin.x {
            return Err("book picker overlaps the reading actions at minimum window width".into());
        }
        state.window.setContentSize(original_size);
        content.layoutSubtreeIfNeeded();
        state.go_to_page(1)?;
        let initial_width = state.primary_pane.frame().size.width;
        state.editor.setString(&ns("尚未保存的笔记板文字"));
        state.draft_due.changed(Instant::now());
        state.set_board_visible(false)?;
        content.layoutSubtreeIfNeeded();
        if !state.board_panel.isHidden()
            || state.primary_pane.frame().size.width <= initial_width + 200.0
            || !state.store.board(&id)?.is_draft
            || state.reader_page() != Some(1)
        {
            return Err(
                "closing the board didn't keep the PDF page and draft while expanding the reader"
                    .into(),
            );
        }
        state.set_board_visible(true)?;
        content.layoutSubtreeIfNeeded();
        if state.board_panel.isHidden()
            || (state.primary_pane.frame().size.width - initial_width).abs() > 3.0
            || state.editor.string().to_string() != "尚未保存的笔记板文字"
        {
            return Err("the board didn't restore its previous width and editor contents".into());
        }
        let scale = unsafe { reader.scaleFactor() };
        state.zoom_pdf(1)?;
        if unsafe { reader.scaleFactor() } <= scale || state.reader_page() != Some(1) {
            return Err("zooming didn't keep the same PDF page".into());
        }
        state.zoom_pdf(0)?;
        let pdf_page = unsafe { document.pageAtIndex(1) }.ok_or("missing test page")?;
        let full_width = unsafe { pdf_page.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox) }
            .size
            .width;
        if state.pdf_zoom_mode != PdfZoomMode::Width
            || state.reader_page() != Some(1)
            || (unsafe { reader.scaleFactor() } * full_width - (reader.bounds().size.width - 2.0))
                .abs()
                > 2.0
        {
            return Err("resetting PDF zoom did not restore width fitting on the same page".into());
        }
        state.set_pdf_zoom_mode(PdfZoomMode::Page)?;
        let paper = unsafe { pdf_page.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox) }.size;
        let scale = unsafe { reader.scaleFactor() };
        let viewport = reader.bounds().size;
        assert!(paper.width * scale <= viewport.width + 2.0);
        assert!(paper.height * scale <= viewport.height + 2.0);
        assert_eq!(state.pdf_zoom_menu.indexOfSelectedItem(), 1);
        assert_eq!(state.reader_page(), Some(1));
        state.set_pdf_zoom_mode(PdfZoomMode::Width)?;
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            state.go_to_page(0)?;
            capture_test_view(&content, &PathBuf::from(directory).join("reader.png"))?;
        }
        state.editor.setString(&ns(""));
        checks.push("verified minimum-width toolbar, board collapse and restoration, draft safety, and PDF zoom");
        state.open_search(self)?;
        state
            .search_panel
            .as_ref()
            .unwrap()
            .query
            .setStringValue(&ns("question changes"));
        state.submit_search()?;
        state.go_to_page(1)?;
        state.rehearsal_wait_for_search(self)?;
        let searched = &state.search_panel.as_ref().unwrap().hits;
        if searched.len() != 1 || searched[0].anchor.page != 2 {
            return Err("native PDF search did not find the phrase on page three".into());
        }
        state.open_search_result(0)?;
        if unsafe { reader.currentSelection().and_then(|s| s.string()) }
            .is_none_or(|text| text.to_string() != "question changes")
        {
            return Err("native PDF search did not select the exact result".into());
        }
        checks.push("searched PDF in a worker while navigating and selected the exact match");
        state.go_to_page(0)?;
        let page = unsafe { document.pageAtIndex(0) }.ok_or("fixture page missing")?;
        let selection = unsafe { page.selectionForRange(NSRange::new(0, 6)) }
            .ok_or("fixture selection missing")?;
        unsafe { reader.setCurrentSelection(Some(&selection)) };
        state.mark(MarkKind::Highlight)?;
        unsafe { reader.setCurrentSelection(Some(&selection)) };
        state.mark(MarkKind::Excerpt)?;

        let editor = state.editor.clone();
        let window = state.window.clone();
        let storage = editor.storage();
        storage.replaceCharactersInRange_withString(NSRange::new(1, 0), &ns("🙂另外一页"));
        state.go_to_page(2)?;
        let third = unsafe { document.pageAtIndex(2) }.ok_or("fixture third page missing")?;
        let third_text = unsafe { third.selectionForRange(NSRange::new(0, 6)) }
            .ok_or("fixture third selection missing")?;
        let point = unsafe {
            let bounds = third_text.boundsForPage(&third);
            reader.goToRect_onPage(bounds, &third);
            reader.setCurrentSelection(Some(&third_text));
            reader.layoutSubtreeIfNeeded();
            let local = reader.convertRect_fromPage(bounds, &third);
            reader.convertPoint_toView(
                NSPoint::new(
                    local.origin.x + local.size.width / 2.0,
                    local.origin.y + local.size.height / 2.0,
                ),
                None,
            )
        };
        let anchor =
            drag::selection_at(&reader, point).ok_or("无法从选中文本的显示位置开始拖放。")?;
        assert_eq!(anchor, vec![pdf::anchor(&document, &third_text)?]);
        let payload = window
            .offer_quote(Quote::from_segments(id.clone(), anchor).ok_or("缺少选文")?)
            .ok_or("拖放没有产生有效载荷。")?;
        let token = payload
            .stringForType(&drag::pasteboard_type())
            .ok_or("拖放缺少引用标记。")?;
        drop(state);
        let insert_at = ns("￼🙂另外一页").length();
        assert!(!editor.accept_excerpt(&window, &ns("invalid-drop-token"), insert_at));
        assert!(editor.accept_excerpt(&window, &token, insert_at));
        assert!(!editor.accept_excerpt(&window, &token, insert_at));
        checks.push(
            "PDFKit selections arrived through both the toolbar and the one-use drag payload",
        );

        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let saved = state.rehearsal_excerpts()?.clone();
        assert_eq!(saved.len(), 2);
        assert_eq!(
            board::citation_at(storage, 0).map(|(cite, _)| cite.id),
            Some(saved[0].id)
        );
        assert_eq!(
            board::citation_at(storage, insert_at).map(|(cite, _)| cite.id),
            Some(saved[1].id)
        );
        assert_eq!(storage.string().to_string(), "￼🙂另外一页￼");
        let first = board::attachment(
            Citation::reading(saved[0].id, "阅读问题".to_owned()),
            self.mtm(),
        );
        storage.replaceCharactersInRange_withAttributedString(NSRange::new(0, 1), &first);
        storage.replaceCharactersInRange_withString(
            NSRange::new(1, insert_at - 1),
            &ns("和另一页相比，"),
        );
        state.save_board()?;
        storage.replaceCharactersInRange_withString(
            NSRange::new(storage.length(), 0),
            &ns(" 第二个观点。"),
        );
        state.draft_due.changed(Instant::now());
        state.flush_draft()?;
        state.go_to_page(2)?;
        state.persist_position()?;
        checks.push("AppKit editor saved a Chinese board and a separate draft");
        let reopened = Store::open(&root)?;
        let board = reopened.board(&id)?;
        let marks = reopened.marks(&id, 0)?;
        if !board.is_draft
            || board.body != board::encode(state.editor.storage())?
            || marks.len() != 1
            || reopened.excerpts(&id)?.len() != 2
            || reopened.books()?[0].page != 2
        {
            return Err("书库重新打开后记录不一致。".into());
        }
        let new_doc = pdf::open(&reopened.pdf_path(&id)?, self.mtm())?;
        unsafe { reader.setDocument(Some(&new_doc)) };
        pdf::reveal(&reader, &new_doc, &saved[1].anchor)?;
        if unsafe { reader.currentSelection() }
            .and_then(|s| unsafe { s.string() })
            .is_none()
        {
            return Err("没找到原文选区。".into());
        }
        checks.push("reopened database and returned to the exact PDF selection on page 3");
        let parent = root.parent().ok_or("missing test parent")?;
        let archived = parent.join("backup");
        let recovered = parent.join("restored");
        assert_eq!(backup::export(&root, &archived)?, 1);
        assert!(backup::export(&root, &archived).is_err());
        assert_eq!(backup::restore_new(&archived, &recovered)?, 1);
        let archive_store = Store::open(&recovered)?;
        assert_eq!(archive_store.board(&id)?.body, board.body);
        assert_eq!(archive_store.excerpts(&id)?.len(), 2);
        assert_eq!(archive_store.marks(&id, 0)?.len(), 1);
        assert!(backup::restore_new(&archived, &recovered).is_err());
        let damaged = archived.join("library").join(format!("{id}.pdf"));
        std::fs::write(damaged, b"corrupted PDF")?;
        let bad_target = parent.join("damaged-restore");
        assert!(backup::restore_new(&archived, &bad_target).is_err());
        assert!(!bad_target.exists());
        checks.push(
            "verified backup restored offline and rejected existing targets and a corrupted book",
        );
        Ok(checks)
    }

    fn smoke_reopen(&self) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let book = state
            .books
            .first()
            .ok_or("restored bookshelf is empty")?
            .clone();
        state.open_book(book, self.mtm())?;
        let content = state.editor.storage();
        if content.string().to_string() != "￼和另一页相比，￼ 第二个观点。"
            || !board::citation_at(&content, 0).is_some_and(|(cite, _)| cite.label == "阅读问题")
            || state.rehearsal_excerpts()?.len() != 2
            || state.reader_page() != Some(2)
            || state
                .overlays
                .get(&0)
                .is_none_or(pdf::PageHighlights::is_empty)
        {
            return Err("恢复副本启动后没有加载完整的阅读状态。".into());
        }
        let mark = state.rehearsal_excerpts()?[0].clone();
        state.reveal(&mark)?;
        let quote = unsafe {
            state
                .reader
                .currentSelection()
                .and_then(|selection| selection.string())
        };
        if quote.is_none_or(|quote| quote.to_string() != mark.anchor.quote) {
            return Err("恢复副本无法定位摘录原话。".into());
        }
        Ok(vec![
            "a fresh AppKit process opened the restored PDF, draft, highlight, page and quote",
        ])
    }
}

impl Controller {
    fn smoke_connections(&self, fixture: &Path, reopen: bool) -> Result<Vec<&'static str>> {
        use crate::library_search::{Query, search};
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let pdf = state.store.import_book(fixture)?;
        state.reload_books()?;
        state.open_library_book(self, &pdf)?;
        if reopen {
            state.show_connection(self, None)?;
            let draft = state
                .connection_editor
                .as_ref()
                .ok_or("missing restored connection editor")?
                .read()?;
            let id = draft
                .id
                .ok_or("draft did not preserve its saved relation")?;
            if draft.body != "下次继续时还要加的草稿"
                || state.store.connection(id, None)?.draft.body != "更新后的对照理由"
                || state.store.connection_versions(id)?.len() != 2
                || !state.store.board(&pdf)?.is_draft
            {
                return Err(
                    "reopening the connection lost the draft or overwrote a saved version".into(),
                );
            }
            return Ok(vec![
                "a fresh app restored the unsaved relation draft separately from its two saved versions",
            ]);
        }
        let epub = state.store.import_book(&fixture.with_extension("epub"))?;
        state.reload_books()?;
        state.open_comparison(&epub)?;
        let question = state
            .store
            .create_question(None, "两本书的思路如何联系？")?;
        state.show_card_question(self, question)?;
        let doc = state.document.clone().ok_or("missing PDF")?;
        let page = unsafe { doc.pageAtIndex(0) }.ok_or("missing PDF page")?;
        let selection = unsafe { page.selectionForRange(NSRange::new(8, 16)) }
            .ok_or("missing sample PDF words")?;
        let first = pdf::anchor(&doc, &selection)?;
        state.editor.setString(&ns("两段原话放在这里"));
        let offset = state.editor.storage().length();
        state.insert_source_excerpt(&pdf, first.clone(), offset)?;
        let first_id = board::reading_citations(state.editor.storage())[0].0;
        {
            let State { compare, store, .. } = &mut *state;
            compare.turn(1, store)?;
        }
        let phrase = "经验发生在我们和世界的关系中";
        let selection = epub_test_range(&state.compare.epub.left.text.string().to_string(), phrase)
            .ok_or("missing EPUB passage")?;
        state.compare.epub.left.text.setSelectedRange(selection);
        let second = state.compare.selected()?;
        let offset = state.editor.storage().length();
        state.insert_source_excerpt(&epub, second.clone(), offset)?;
        let second_id = board::reading_citations(state.editor.storage())[1].0;
        let insertion = state.editor.storage().length();
        state
            .editor
            .storage()
            .appendAttributedString(&NSAttributedString::initWithString(
                NSAttributedString::alloc(),
                &ns("原来的后续正文。"),
            ));
        state.editor.didChangeText();
        state.editor.setSelectedRange(NSRange::new(0, insertion));
        state.show_connection(self, None)?;
        let editor = state.connection_editor.as_ref().unwrap();
        if editor.read()?.sources != [first_id, second_id] {
            return Err(
                "selecting board text did not preselect its two cross-book excerpts".into(),
            );
        }
        editor.rehearse_text("共同用词", "第一次写下两段之间的联系", "");
        state.save_open_connection(self)?;
        let marker = board::citation_at(state.editor.storage(), insertion)
            .ok_or("missing inline connection marker")?
            .0;
        let Some(FoundMaterial::Connection(id)) = marker.target else {
            return Err("inline marker used the wrong source type".into());
        };
        if state.editor.string().to_string() != "两段原话放在这里￼￼￼原来的后续正文。"
            || state
                .store
                .reading_mark(first_id)?
                .is_none_or(|mark| mark.anchor != first || mark.book_id != pdf)
            || state
                .store
                .reading_mark(second_id)?
                .is_none_or(|mark| mark.anchor != second || mark.book_id != epub)
        {
            return Err("inserting the relation overwrote existing board text or changed either original passage".into());
        }
        crate::backlinks::Owner::Connection(id).replace(&state.store,&[question])?;
        let State {connection_editor,store,questions,..}=&mut *state;
        let editor = connection_editor.as_mut().unwrap();
        editor.metadata(store)?;
        editor.rehearse_question(question)?;
        assert_eq!(editor.chosen_question(),Some((id,Some(question))));
        questions.as_mut().unwrap().update_links(store)?;
        if !state
            .questions
            .as_ref()
            .unwrap()
            .rehearsal_materials()
            .contains(&Material::Connection(id))
        {
            return Err("the linked question was missing its reverse connection".into());
        }
        state
            .connection_editor
            .as_ref()
            .unwrap()
            .rehearse_text("共同用词", "更新后的对照理由", "");
        if state.save_open_connection(self).is_ok() {
            return Err("revising did not require a reason".into());
        }
        state.connection_editor.as_ref().unwrap().rehearse_text(
            "共同用词",
            "更新后的对照理由",
            "阅读后重新判断",
        );
        state.save_open_connection(self)?;
        {
            let State {
                connection_editor,
                store,
                ..
            } = &mut *state;
            let view = connection_editor.as_mut().unwrap();
            if view.rehearse_version(store, 1)? != "第一次写下两段之间的联系" {
                return Err("the original reason was unavailable from the history menu".into());
            }
            view.rehearse_current(store)?;
            if view.read()?.body != "更新后的对照理由" {
                return Err(
                    "returning from the history did not restore the current version".into(),
                );
            }
        }
        let versions = state.store.connection_versions(id)?;
        if versions.len() != 2
            || versions[0].2 != "阅读后重新判断"
            || state.store.connection(id, Some(1))?.draft.sources != [first_id, second_id]
        {
            return Err(
                "saving the revision did not preserve its reason or the initial sources".into(),
            );
        }
        if !search(
            &state.root,
            &Query::new("更新后的对照理由")?,
            &std::sync::atomic::AtomicBool::new(false),
        )?
        .hits
        .iter()
        .any(|hit| hit.target == FoundMaterial::Connection(id))
        {
            return Err("global search could not find the saved relation".into());
        }
        state.connection_editor.as_ref().unwrap().rehearse_text(
            "共同用词",
            "下次继续时还要加的草稿",
            "准备再校对",
        );
        state.flush_connection_draft()?;
        let parent = state
            .root
            .parent()
            .ok_or("missing connection test directory")?;
        let snapshot = parent.join("connection-backup");
        let restored = parent.join("connection-restored");
        backup::export(&state.root, &snapshot)?;
        backup::restore_new(&snapshot, &restored)?;
        let store = Store::open(&restored)?;
        if store.connection(id, None)?.draft.sources != [first_id, second_id]
            || store.connection_questions(id)? != [question]
            || store
                .connection_draft()?
                .is_none_or(|draft| draft.body != "下次继续时还要加的草稿")
        {
            return Err(
                "backup did not restore the cited sources, question, and unsaved connection draft"
                    .into(),
            );
        }
        Ok(vec![
            "connected PDF and EPUB excerpts with an inline board marker while preserving the surrounding draft",
            "revised the relation with a reason, opened its old version, searched it, and linked the question in both directions",
            "recovered the connection, excerpt anchors, linked question and unfinished draft from a backup",
        ])
    }

    fn smoke_pdf_chapters(&self, fixture: &Path, reopening: bool) -> Result<Vec<&'static str>> {
        use crate::reading_records::Kind;
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let id = state.store.import_book(fixture)?;
        state.reload_books()?;
        state.open_library_book(self, &id)?;
        if reopening {
            let chapters = state.store.pdf_chapters(&id)?;
            if chapters.len() != 2
                || chapters[0].start != 2
                || chapters[0].title != "阅读与世界"
                || state.reader_page() != Some(2)
                || state.pdf_chapters.display_title() != "阅读与世界"
                || state.store.process_notes(&id)?.len() != 1
            {
                return Err("fresh application did not restore PDF chapter names, notes, and reading position".into());
            }
            return Ok(vec![
                "reopened the PDF at its saved chapter with the original note intact",
            ]);
        }

        state.go_to_page(1)?;
        state.update_page()?;
        let edit = state
            .pdf_chapter_edit(false, false)?
            .ok_or("no current PDF page for a chapter")?;
        if edit.page != 1 {
            return Err("chapter did not default to the current PDF page".into());
        }
        state.save_pdf_chapter(&edit, "最初章名", "2")?;
        if state.pdf_chapters.display_title() != "最初章名" {
            return Err("reader did not show its current chapter".into());
        }
        state.go_to_page(4)?;
        state.update_page()?;
        let later = state
            .pdf_chapter_edit(false, false)?
            .ok_or("no second PDF chapter")?;
        state.save_pdf_chapter(&later, "后续", "5")?;
        state.go_to_page(2)?;
        state.update_page()?;
        let change = state
            .pdf_chapter_edit(false, true)?
            .ok_or("missing chapter to edit")?;
        let chapter_id = change
            .existing
            .as_ref()
            .ok_or("missing stable chapter ID")?
            .id;
        if state.save_pdf_chapter(&change, "会冲突的章名", "5").is_ok() {
            return Err("moving over another chapter silently replaced it".into());
        }
        state.save_pdf_chapter(&change, "阅读与世界", "３")?;
        if !matches!(
            state.pdf_chapters.rehearsed_pick_first(),
            PdfChapterAction::Go(2)
        ) || state
            .store
            .pdf_chapter_at(&id, 2)?
            .is_none_or(|value| value.id != chapter_id)
            || state.store.pdf_chapter_at(&id, 1)?.is_some()
        {
            return Err(
                "editing the chapter changed its identity or kept its previous boundary".into(),
            );
        }
        let doc = state.document.clone().ok_or("no source PDF")?;
        let page = unsafe { doc.pageAtIndex(2) }.ok_or("chapter PDF page was unavailable")?;
        let selection =
            unsafe { page.selectionForRange(NSRange::new(8, 16)) }.ok_or("missing sample quote")?;
        unsafe { state.reader.setCurrentSelection(Some(&selection)) };
        let anchor = state.selected_quote()?.anchor;
        state.write_process_note(self)?;
        let editor = state
            .process_editor
            .take()
            .ok_or("process note did not open")?;
        if !editor.window.title().to_string().contains("阅读与世界") {
            return Err("process note did not inherit the chapter from its source page".into());
        }
        editor.rehearse_typing("跟着章节读时记下的想法");
        let note = editor.commit(&mut state.store)?;
        editor.close(self);

        let other = state
            .store
            .import_book(&fixture.with_file_name("scan.pdf"))?;
        state.reload_books()?;
        state.open_comparison(&other)?;
        let edit_other = state
            .pdf_chapter_edit(true, false)?
            .ok_or("missing comparison PDF chapter position")?;
        state.save_pdf_chapter(&edit_other, "对照书第一章", "1")?;
        if edit_other.book != other
            || state.compare.pdf_chapters.display_title() != "对照书第一章"
            || state.pdf_chapters.display_title() != "阅读与世界"
        {
            return Err("comparison chapter was filed under the wrong book".into());
        }
        state.compare_active = false;
        state.show_reading_records(self)?;
        let root = state.root.clone();
        let await_results = |state: &mut State| -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(7);
            while Instant::now() < deadline {
                let view = state
                    .reading_records
                    .as_mut()
                    .ok_or("missing reading records view")?;
                view.poll(self, &root);
                if view.rehearsed_ready() {
                    return Ok(());
                }
                NSRunLoop::currentRunLoop()
                    .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
            }
            Err("checking chapter records timed out".into())
        };
        await_results(&mut state)?;
        let view = state.reading_records.as_mut().unwrap();
        view.rehearsed_filter(&root, Kind::Note, "3", 2, "章节读时")?;
        await_results(&mut state)?;
        let view = state.reading_records.as_mut().unwrap();
        if view.rehearsed_ids() != [note] {
            return Err("the correct PDF chapter filter did not include the note".into());
        }
        view.rehearsed_filter(&root, Kind::Note, "5", 2, "")?;
        await_results(&mut state)?;
        if !state
            .reading_records
            .as_ref()
            .unwrap()
            .rehearsed_ids()
            .is_empty()
        {
            return Err("chapter filtering did not respect the entered page range".into());
        }
        state.open_reading_record(self, note)?;
        state.persist_position()?;
        if state
            .store
            .reading_mark(note)?
            .is_none_or(|record| record.anchor != anchor)
        {
            return Err(
                "the original PDF anchor was altered while changing chapter metadata".into(),
            );
        }
        let parent = root.parent().ok_or("missing chapter test directory")?;
        let exported = parent.join("chapter-backup");
        let restored = parent.join("chapter-restored");
        backup::export(&root, &exported)?;
        backup::restore_new(&exported, &restored)?;
        let store = Store::open(&restored)?;
        if store.pdf_chapters(&id)? != state.store.pdf_chapters(&id)?
            || store.pdf_chapters(&other)? != state.store.pdf_chapters(&other)?
            || store
                .reading_mark(note)?
                .is_none_or(|record| record.anchor != anchor)
        {
            return Err(
                "backup recovery omitted PDF chapter boundaries or the original anchor".into(),
            );
        }
        Ok(vec![
            "recorded and edited chapter boundaries without replacing another chapter or changing original note anchors",
            "saved independent chapters for both PDF readers and inherited the source chapter in a process note",
            "filtered by chapter and PDF page together and restored both books' chapter boundaries from backup",
        ])
    }

    fn smoke_reading_records(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        use crate::reading_records::{Kind, PAGE_SIZE};
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let pdf = state.store.import_book(fixture)?;
        let epub = state.store.import_book(&fixture.with_extension("epub"))?;
        state.reload_books()?;
        state.open_library_book(self, &pdf)?;
        let pdf_anchor = |state: &State, page_index| -> Result<Anchor> {
            let document = state.document.as_ref().ok_or("missing PDF")?;
            let page = unsafe { document.pageAtIndex(page_index) }.ok_or("missing PDF page")?;
            let selection = unsafe { page.selectionForRange(NSRange::new(8, 16)) }
                .ok_or("can't select PDF words")?;
            pdf::anchor(document, &selection)
        };
        let first = pdf_anchor(&state, 0)?;
        for _ in 0..PAGE_SIZE + 8 {
            state
                .store
                .add_mark(&pdf, MarkKind::Highlight, first.clone())?;
        }
        let target = pdf_anchor(&state, 2)?;
        let selected =
            state
                .store
                .create_process_note(&pdf, target.clone(), "保留 100% 这条过程笔记")?;
        state
            .store
            .create_process_note(&pdf, target.clone(), "另一条 1000 的说明")?;
        state.show_reading_records(self)?;
        let wait = |state: &mut State| -> Result<()> {
            let deadline = Instant::now() + Duration::from_secs(7);
            loop {
                let view = state
                    .reading_records
                    .as_mut()
                    .ok_or("missing reading records window")?;
                view.poll(self, &state.root);
                if view.rehearsed_ready() {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err("reading record query timed out".into());
                }
                NSRunLoop::currentRunLoop()
                    .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
            }
        };
        wait(&mut state)?;
        let profile = state.root.clone();
        let records = state.reading_records.as_mut().unwrap();
        let initial = records.rehearsed_ids();
        if initial.len() != PAGE_SIZE {
            return Err("reading records did not paginate the first page".into());
        }
        records.turn(&profile, true)?;
        wait(&mut state)?;
        let records = state.reading_records.as_mut().unwrap();
        let second = records.rehearsed_ids();
        if second.len() != 10
            || !second.contains(&selected.id)
            || second.iter().any(|id| initial.contains(id))
        {
            return Err("same-page records disappeared or were repeated between groups".into());
        }
        records.turn(&profile, false)?;
        wait(&mut state)?;
        let records = state.reading_records.as_mut().unwrap();
        if records.rehearsed_ids() != initial {
            return Err("going back did not recover the same group".into());
        }
        records.rehearsed_filter(&profile, Kind::Note, "３", 0, "100%")?;
        wait(&mut state)?;
        {
            let State {
                reading_records,
                store,
                ..
            } = &mut *state;
            let records = reading_records.as_mut().unwrap();
            if records.rehearsed_ids() != [selected.id] {
                return Err("PDF page, record type, or literal percent filter failed".into());
            }
            records.select(store, 0)?;
            if records.rehearsed_text() != (target.quote.clone(), "保留 100% 这条过程笔记".into())
            {
                return Err(
                    "native detail preview did not separate the original words and note".into(),
                );
            }
        }
        state.open_reading_record(self, selected.id)?;
        if state.reader_page() != Some(2)
            || state
                .preview
                .as_ref()
                .is_none_or(|view| view.id != selected.id)
        {
            return Err("PDF record did not return to its original page".into());
        }
        state.close_preview();
        state.open_library_book(self, &epub)?;
        state.load_epub_chapter(1, None)?;
        let phrase = "经验发生在我们和世界的关系中";
        let range = epub_test_range(&state.epub_view.left.text.string().to_string(), phrase)
            .ok_or("missing EPUB quote")?;
        state.epub_view.left.text.setSelectedRange(range);
        let anchor = state.epub_view.selected(1)?;
        let note = state
            .store
            .create_process_note(&epub, anchor, "章节里的单独想法")?;
        state.show_reading_records(self)?;
        wait(&mut state)?;
        let records = state.reading_records.as_mut().unwrap();
        records.rehearsed_filter(&profile, Kind::Note, "", 2, "单独想法")?;
        wait(&mut state)?;
        if state.reading_records.as_ref().unwrap().rehearsed_ids() != [note.id] {
            return Err(
                "EPUB chapter and note filters did not identify the correct original record".into(),
            );
        }
        state.open_reading_record(self, note.id)?;
        if state.epub_view.selected(1)?.quote != phrase {
            return Err("EPUB note returned to a different quote".into());
        }
        Ok(vec![
            "paged through marks in original page order without losing records on the same page",
            "filtered PDF notes by page, type and literal query, previewed quote and comment, and opened their original page",
            "switched to the EPUB and found a separate note through the official chapter titles",
        ])
    }

    fn smoke_zotero(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let port: u16 = std::env::var("WENJIAN_TEST_ZOTERO_PORT")?.parse()?;
        let client = crate::zotero::Client::fixture(port);
        state.zotero = Some(zotero_view::View::new(self, client));
        state.present_zotero(self)?;
        let main_window = state.questions.as_ref().unwrap().window.clone();
        assert!(state.zotero_visible());
        assert!(
            state
                .zotero
                .as_ref()
                .unwrap()
                .content
                .window()
                .is_some_and(|window| std::ptr::eq(&*window, &*main_window))
        );

        let wait = |state: &mut State| -> Result<()> {
            let started = Instant::now();
            while state.zotero.as_ref().is_some_and(zotero_view::View::busy) {
                state.poll_zotero(self)?;
                if started.elapsed() > Duration::from_secs(12) {
                    return Err("Zotero view did not finish the request".into());
                }
                NSRunLoop::currentRunLoop()
                    .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
            }
            Ok(())
        };
        wait(&mut state)?;
        let category = state
            .zotero
            .as_ref()
            .and_then(|view| view.rehearsed_folder_index("项目资料 / 阅读"))
            .ok_or("nested Zotero collection was not loaded")?;
        let open = Self::workspace_test_button(
            &state.zotero.as_ref().ok_or("missing Zotero view")?.content,
            sel!(openZoteroFolders:),
            None,
        )
        .ok_or("missing Zotero drawer opener")?;
        drop(state);
        unsafe { open.performClick(None) };
        let drawer = self
            .ivars()
            .navigation
            .borrow()
            .as_ref()
            .filter(|popover| popover.isShown())
            .and_then(|popover| popover.contentViewController())
            .map(|vc| vc.view())
            .ok_or("Zotero drawer did not open")?;
        let entry =
            Self::workspace_test_button(&drawer, sel!(chooseZoteroCategory:), Some(category))
                .ok_or("missing Zotero category action")?;
        unsafe { entry.performClick(None) };
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        wait(&mut state)?;
        let profile = state.root.clone();
        if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR")
            && let Some(content) = main_window.contentView()
        {
            capture_test_view(
                &content,
                &PathBuf::from(dir).join("parity-zotero-library.png"),
            )?;
        }
        let view = state.zotero.as_mut().unwrap();
        if view.rehearsed_titles() != ["思路与书籍"] {
            return Err("Zotero collection did not filter the view".into());
        }
        view.choose(&profile, 0)?;
        wait(&mut state)?;
        let view = state.zotero.as_mut().unwrap();
        if view.rehearsed_titles() != ["正文 PDF", "附录 PDF"] {
            return Err(
                "Zotero entries with multiple PDFs did not show the attachment choice".into(),
            );
        }
        view.choose(&profile, 0)?;
        wait(&mut state)?;
        assert!(!state.zotero_visible());
        assert!(state.reader_visible());
        assert!(
            state
                .reader_workspace
                .window()
                .is_some_and(|window| std::ptr::eq(&*window, &*main_window))
        );
        let id = crate::store::digest_file(fixture)?;
        if state
            .current
            .as_ref()
            .is_none_or(|book| book.id != id || book.title != "思路与书籍" || book.author != "西林")
        {
            return Err(
                "Zotero selection did not open the copied PDF with its parent metadata".into(),
            );
        }
        let entries = state.store.zotero_annotations(&id)?;
        let highlight = entries.first().ok_or("missing Zotero highlight")?;
        if entries.len() != 2
            || highlight.page != 1
            || highlight.comment != "应在问间找到的批注"
            || state.store.marks(&id, 1)?.len() != 1
        {
            return Err("original Zotero highlights or reading record did not appear".into());
        }
        state.open_reading_record(self, highlight.id)?;
        if state.reader_page() != Some(1)
            || state
                .preview
                .as_ref()
                .is_none_or(|view| view.id != highlight.id)
        {
            return Err("Zotero annotation did not return to its source PDF page".into());
        }
        state.close_preview();
        state.editor.setString(&ns("保留我自己的读书笔记"));
        state.save_board()?;
        state.store.edit_book(&id, "我的书名", "本地作者", None)?;
        state.zotero_overlay.as_ref().unwrap().setHidden(false);
        state.zotero.as_mut().unwrap().choose(&profile, 0)?;
        wait(&mut state)?;
        let refreshed = state.store.zotero_annotations(&id)?;
        if refreshed.len() != 2
            || refreshed[0].id != highlight.id
            || refreshed[0].comment != "Zotero 回传的新批注"
            || state.current.as_ref().unwrap().title != "我的书名"
            || state.editor.string().to_string() != "保留我自己的读书笔记"
            || crate::store::digest_file(&state.store.pdf_path(&id)?)? != id
        {
            return Err(
                "refreshing Zotero duplicated an annotation or overwrote local edits".into(),
            );
        }
        let matches = crate::library_search::search(
            &profile,
            &crate::library_search::Query::new("Zotero 回传")?,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        if !matches
            .hits
            .iter()
            .any(|hit| hit.target == FoundMaterial::Reading(highlight.id))
        {
            return Err("Zotero comments were omitted from local search".into());
        }
        Ok(vec![
            "loaded nested Zotero collections and selected one of multiple PDF attachments through the native view",
            "imported original Zotero highlights and comments, jumped to their PDF page, and searched a refreshed comment",
            "reopening did not duplicate annotations or overwrite the local title, PDF bytes, and note board",
        ])
    }

    fn smoke_book_scan(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let id = state.store.import_book(fixture)?;
        state.store.position(&id, 20, 0)?;
        state.reload_books()?;
        state.open_library_book(self, &id)?;
        if state.reader_page() != Some(20) || state.scan.busy() {
            return Err("book scan fixture did not open on its selectable page".into());
        }
        state.open_search(self)?;
        let word = "语言影响";
        state.start_book_search(word.into(), false)?;
        state.rehearsal_wait_for_search(self)?;
        if !state.search_panel.as_ref().unwrap().hits.is_empty() {
            return Err("sample already had a cached scanned-page match".into());
        }
        state.toggle_book_scan()?;
        state.search_panel.as_ref().unwrap().popover.close();
        let count = |store: &Store| -> Result<usize> {
            let Some(cache)=store.page_cache(false)? else {return Ok(0)};
            Ok(cache.query_row(
                "SELECT count(*) FROM ocr_pages WHERE book_id=?1",
                [&id],
                |row| row.get(0),
            )?)
        };
        let started = Instant::now();
        while count(&state.store)? == 0 {
            state.poll_book_scan();
            if state.book_scan.is_none() || started.elapsed() > Duration::from_secs(12) {
                return Err("the book scanner did not cache its first page".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
        }
        state.editor.setString(&ns("整本识别时继续写下来的笔记"));
        state.editor.didChangeText();
        state.collect_flags(self);
        state.flush_draft()?;
        state.toggle_book_scan()?;
        let partly = count(&state.store)?;
        if !(1..20).contains(&partly)
            || state.book_scan.is_some()
            || !state.store.board(&id)?.is_draft
        {
            return Err("cancelling lost earlier pages or prevented saving the board".into());
        }
        state.rehearsal_wait_for_search(self)?;
        if state.search_panel.as_ref().unwrap().hits.is_empty() {
            return Err("stopping did not refresh the query with the pages already cached".into());
        }
        state.toggle_book_scan()?;
        let started = Instant::now();
        loop {
            state.poll_book_scan();
            state.poll_search(self);
            if state.book_scan.is_none()
                && state
                    .search_panel
                    .as_ref()
                    .is_some_and(|panel| panel.job.is_none() && !panel.refresh_pending)
            {
                break;
            }
            if started.elapsed() > Duration::from_secs(22) {
                return Err("the restarted book scan did not finish".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.025));
        }
        let panel = state.search_panel.as_ref().unwrap();
        let found = panel
            .hits
            .iter()
            .find(|hit| hit.anchor.page == 19)
            .ok_or("last scanned page was not added to results")?;
        if count(&state.store)? != 20
            || state.store.cached_ocr(&id, 20)?.is_some()
            || panel.hits.len() != 20
            || found.anchor.rects.is_empty()
        {
            return Err("resume failed to index the exact scanned pages or OCR was applied to selectable text".into());
        }
        let last = panel
            .hits
            .iter()
            .position(|hit| hit.anchor.page == 19)
            .unwrap();
        state.open_search_result(last as isize)?;
        if state.reader_page() != Some(19) {
            return Err(
                "opening a book scan search result did not return to its source page".into(),
            );
        }
        Ok(vec![
            "indexed scanned pages in the background after dismissing the search popover while writing",
            "stopped and resumed a partial scan, skipped the selectable-text page and refreshed the original query",
            "opened the exact source page of a match found only after book OCR",
        ])
    }

    fn smoke_scan(&self, fixture: &Path, fallback: bool) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let root = state.root.clone();
        let id = state.store.import_book(fixture)?;
        state.reload_books()?;
        let book = state.books.first().ok_or("scanned PDF missing")?.clone();
        state.open_book(book, self.mtm())?;
        let document = state.document.clone().ok_or("scanned PDF didn't load")?;
        if unsafe {
            document
                .pageAtIndex(0)
                .map(|page| page.numberOfCharacters())
        } != Some(0)
        {
            return Err("OCR fixture must contain only a page image".into());
        }
        if fallback {
            let State { scan, store, .. } = &mut *state;
            scan.rehearse_vision_timeout(store, &id, 0)?;
        }
        state.open_search(self)?;
        state
            .search_panel
            .as_ref()
            .unwrap()
            .query
            .setStringValue(&ns("语言影响"));
        state.submit_search()?;
        state.rehearsal_wait_for_search(self)?;
        let pre_cache = state.search_panel.as_ref().unwrap();
        if !pre_cache.hits.is_empty()
            || !pre_cache
                .status
                .stringValue()
                .to_string()
                .contains("2 页未识别")
        {
            return Err("search failed to report pages with no OCR cache".into());
        }
        state.close_search();
        let rotated = unsafe { document.pageAtIndex(1) }.ok_or("rotated fixture page missing")?;
        if fallback {
            // Both pages should be recognized without navigation, starting with the offline retry.
            state.pdf_layout_choice = Some(crate::reader_header::PdfLayout::Facing);
            state.go_to_page(0)?;
            assert_eq!(unsafe { state.reader.visiblePages() }.count(), 2);
        } else {
            // Request page two while the single-page reader is still recognizing page one.
            state.pdf_layout_choice = Some(crate::reader_header::PdfLayout::Single);
            state.go_to_page(1)?;
            unsafe {
                state.reader.goToRect_onPage(
                    rotated.boundsForBox(objc2_pdf_kit::PDFDisplayBox::CropBox),
                    &rotated,
                );
            }
        }
        state.update_page()?;
        if state.reader_page() != Some(usize::from(!fallback)) {
            return Err("could not change pages during OCR".into());
        }
        let started = Instant::now();
        let mut revisited = false;
        loop {
            let need_first = state.store.cached_ocr(&id, 0)?.is_none();
            let need_second = state.store.cached_ocr(&id, 1)?.is_none();
            if !need_first && !need_second {
                break;
            }
            // The reader avoids retrying an off-screen page after a failed
            // recognition. Returning to that page should schedule it again.
            if !fallback && need_first && !need_second && !state.scan.busy() && !revisited {
                state.go_to_page(0)?;
                state.update_page()?;
                revisited = true;
            }
            state.poll_pdf_scan()?;
            if started.elapsed() > Duration::from_secs(34) {
                return Err("OCR did not cache both pages".into());
            }
            // Match the visible app: Vision may use a service that expects the
            // main AppKit loop to keep processing events during recognition.
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.04));
        }
        let first = state
            .store
            .cached_ocr(&id, 0)?
            .ok_or("first cache missing")?;
        let second = state
            .store
            .cached_ocr(&id, 1)?
            .ok_or("second cache missing")?;
        if !first.usable()
            || !second.usable()
            || first.rehearsal_line("语言影响").is_none()
            || second.rehearsal_line("语言影响").is_none()
        {
            return Err("Chinese fixture line not recognized in both rotations".into());
        }
        state.go_to_page(1)?;
        state.update_page()?;
        state.open_search(self)?;
        state
            .search_panel
            .as_ref()
            .unwrap()
            .query
            .setStringValue(&ns("语言影响"));
        state.submit_search()?;
        state.rehearsal_wait_for_search(self)?;
        let searched = &state.search_panel.as_ref().unwrap().hits;
        if ![0, 1].into_iter().all(|page| {
            searched.iter().any(|hit| {
                hit.anchor.page == page
                    && hit.anchor.quote == "语言影响"
                    && !hit.anchor.rects.is_empty()
            })
        }) {
            return Err("search did not match cached Chinese OCR on both pages".into());
        }
        state.search_panel.as_ref().unwrap().popover.close();
        let (from, to) = second
            .rehearsal_line("Reading connects")
            .ok_or("English fixture line not recognized")?;
        let reader = state.reader.clone();
        let center = |bounds: crate::ocr::PageRect| {
            let rect = unsafe { reader.convertRect_fromPage(bounds.rect(), &rotated) };
            reader.convertPoint_toView(
                NSPoint::new(
                    rect.origin.x + rect.size.width / 2.0,
                    rect.origin.y + rect.size.height / 2.0,
                ),
                None,
            )
        };
        unsafe {
            reader.goToRect_onPage(from.union(to).rect(), &rotated);
        }
        reader.layoutSubtreeIfNeeded();
        let annotations_before = unsafe { rotated.annotations() }.count();
        let clip = unsafe { reader.documentView() }
            .and_then(|view| view.enclosingScrollView())
            .map(|scroll| scroll.contentView());
        let offset_before = clip.as_ref().map(|clip| clip.bounds().origin);
        if !state.scan.begin(&document, &reader, center(from), |_| None) {
            return Err("OCR hit test didn't start on the scanned text".into());
        }
        state.scan.extend(&document, &reader, center(to));
        let anchor = state.scan.anchor().ok_or("OCR selection missing")?.clone();
        let span = state.scan.selected_line().ok_or("missing OCR line")?;
        reader.layoutSubtreeIfNeeded();
        if unsafe { rotated.annotations() }.count() != annotations_before
            || clip.as_ref().map(|clip| clip.bounds().origin) != offset_before
        {
            return Err(
                "dragging over scanned text changed PDF annotations or the visible page position"
                    .into(),
            );
        }
        if !anchor
            .quote
            .contains("Reading connects questions and ideas")
            || anchor.rects.len() != 1
        {
            return Err("OCR selection did not preserve sentence and spaces".into());
        }
        state.mark(MarkKind::Highlight)?;
        assert!(state.scan.begin(&document, &reader, center(from), |_| None));
        state.scan.extend(&document, &reader, center(to));
        let (editor, window) = (state.editor.clone(), state.window.clone());
        drop(state);

        let (_, offered) = self
            .drag_source_at(center(from))
            .ok_or("OCR selection cannot be dragged")?;
        let transfer = window
            .offer_quote(offered)
            .ok_or("OCR drag payload unavailable")?;
        let token = transfer
            .stringForType(&drag::pasteboard_type())
            .ok_or("OCR drag token missing")?;
        if !editor.accept_excerpt(&window, &token, 0) {
            return Err("OCR excerpt could not be saved in the board".into());
        }

        let reopened = Store::open(&root)?;
        let saved = reopened.excerpts(&id)?;
        if saved.len() != 1
            || saved[0].anchor != anchor
            || reopened.marks(&id, 1)?.len() != 1
            || !reopened.board(&id)?.is_draft
            || !reopened.cached_ocr(&id, 1)?.is_some_and(|p| p.usable())
        {
            return Err(
                "OCR anchor, highlight, cache or draft failed to survive a new database connection"
                    .into(),
            );
        }
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        state.go_to_page(0)?;
        state.reveal(&saved[0])?;
        reader.layoutSubtreeIfNeeded();
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.08));
        if state.reader_page() != Some(1) {
            let mut cited =
                unsafe { reader.convertRect_fromPage(anchor.rects[0].rect(), &rotated) };
            cited.origin.x += cited.size.width / 2.0;
            cited.origin.y += cited.size.height / 2.0;
            let point = reader.convertPoint_toView(cited.origin, None);
            if crate::scan_reader::reader_point(&document, &reader, point).map(|(page, _)| page)
                != Some(1)
                || !unsafe { reader.visiblePages() }
                    .to_vec()
                    .iter()
                    .any(|page| &**page == &*rotated)
            {
                return Err("OCR citation did not display the rotated source page".into());
            }
        }
        let edited = state.store.correct_ocr(&id, 1, span, &anchor.quote, "校正样本 example")?;
        assert!(!edited.search(1, &ns("校正样本"), 3).is_empty());
        state.scan.replace_page(&id, 1, edited);
        assert!(state.scan.begin(&document, &reader, center(from), |_| None));
        state.scan.extend(&document, &reader, center(to));
        assert_eq!(state.scan.anchor().ok_or("missing corrected OCR selection")?.quote, "校正样本 example");
        let original = state.store.undo_correction(&id, 1)?;
        state.scan.replace_page(&id, 1, original);
        assert_eq!(state.store.marks(&id, 1)?[0].anchor, anchor);
        assert_eq!(state.store.excerpts(&id)?[0].anchor, anchor);
        Ok(vec![
            "corrected, searched, selected and reverted a scanned line while retaining earlier citations",
            "automatically recognized a scanned page in the background and allowed navigating immediately",
            "preserved Chinese characters and English spaces on normal and rotated pages",
            "reported uncached scan pages, then returned navigable Chinese matches on both pages after recognition",
            "selected actual page coordinates and committed an OCR highlight and a dragged citation",
            "reopened both cached results and the permanent anchor, then navigated back to the same scanned page",
        ])
    }
}

impl Controller {
    fn smoke_epub_cover(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let cell = self.ivars().state.get().ok_or("missing window")?;
        let mut state = cell.borrow_mut();
        let id = state.store.import_book(fixture)?;
        state.reload_books()?;
        state.open_library_book(self, &id)?;
        if !state.reading_shelf.rehearsed_contains_book(&id) {
            return Err("direct EPUB entry did not populate the reading shelf".into());
        }
        let opened = state.epub_view.left.text.string().to_string();
        let image = epub_test_range(&opened, "\u{fffc}").ok_or("cover image was not displayed")?;
        if !state.reader_visible()
            || state.epub_view.view.isHidden()
            || state
                .epub_view
                .rehearsal_illustration_height(image.location)
                < 65.0
        {
            return Err("the cover did not occupy a visible EPUB image row".into());
        }
        for section in 1..=2 {
            state.turn(1)?;
            if state
                .epub
                .as_ref()
                .is_none_or(|session| session.chapter != section)
                || state
                    .epub_view
                    .left
                    .text
                    .string()
                    .to_string()
                    .trim()
                    .chars()
                    .count()
                    < 8
            {
                return Err(
                    "turning from the cover did not reach the following text sections".into(),
                );
            }
        }
        let viewport = state.epub_view.view.clone();
        let height = viewport.frame().size.height;
        viewport.setFrameSize(NSSize::new(viewport.frame().size.width.min(890.0), height));
        state.epub_view.refresh_pagination();
        let chapter_text = state.epub_view.left.text.string().to_string();
        assert!(chapter_text.contains('⁕'), "inline footnote marker missing");
        assert!(
            !chapter_text.contains("〔图片：note〕"),
            "footnote drew as a block image"
        );
        if let Some(link)=epub_test_range(&chapter_text,"[注甲]") {
            let tip=state.epub_view.footnote_at(state.epub_view.rehearsal_point(NSRange::new(link.location+1,1)));
            assert!(tip.is_some_and(|t| t.1.contains("跨章原注")));
        }
        let star=epub_test_range(&chapter_text,"⁕").unwrap();
        let tip=state.epub_view.footnote_at(state.epub_view.rehearsal_point(star));
        assert_eq!(tip.as_ref().map(|t|t.1.as_str()),Some("测试脚注"));
        let first_page = state.epub_view.left.scroll.documentVisibleRect();
        assert_eq!(state.epub_view.screen_page().0, 0);
        assert!(
            state.epub_view.screen_page().1 > 2,
            "the long chapter needs several screen pages"
        );
        let next = Self::workspace_test_button(&viewport, sel!(turnEpubLeaf:), Some(1))
            .ok_or("missing the paper's right-edge button")?;
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            capture_test_view(
                &viewport,
                &PathBuf::from(directory).join("epub-first-screen.png"),
            )?;
        }
        drop(state);
        unsafe { next.performClick(None) };
        let mut state = cell.borrow_mut();
        assert_eq!(state.epub.as_ref().unwrap().chapter, 2);
        assert_eq!(state.epub_view.screen_page().0, 1);
        let next_page = state.epub_view.left.scroll.documentVisibleRect();
        assert!(
            next_page.origin.y >= first_page.origin.y + first_page.size.height - 1.0,
            "visible text on adjacent screens overlaps: {first_page:?} -> {next_page:?}"
        );
        let anchor = state.epub_view.scroll_offset();
        assert!(anchor > 0);
        assert_eq!(state.store.reading_position(&id)?, (2, anchor));
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            capture_test_view(
                &viewport,
                &PathBuf::from(directory).join("epub-second-screen.png"),
            )?;
        }
        let original_size = viewport.frame().size;
        viewport.setFrameSize(NSSize::new(
            original_size.width - 85.0,
            original_size.height,
        ));
        state.epub_view.refresh_pagination();
        assert_eq!(state.epub_view.scroll_offset(), anchor);
        viewport.setFrameSize(original_size);
        state.epub_view.refresh_pagination();
        state.turn_by_key(-1)?;
        assert_eq!(state.epub_view.screen_page().0, 0);
        let window = state
            .questions
            .as_ref()
            .ok_or("missing reader window")?
            .window
            .clone();
        // Route a native horizontal wheel event over the blank paper gutter.
        let gutter =
            viewport.convertPoint_toView(NSPoint::new(5.0, original_size.height - 6.0), None);
        let overlay_origin = state.reader_workspace.convertPoint_fromView(gutter, None);
        let overlay = appearance::surface(
            self.mtm(),
            rect(overlay_origin.x - 4.0, overlay_origin.y - 4.0, 8.0, 8.0),
            &crate::reader_header::header_paper(),
        );
        state.reader_workspace.addSubview(&overlay);
        let event = objc2_core_graphics::CGEvent::new_scroll_wheel_event2(
            None,
            objc2_core_graphics::CGScrollEventUnit::Pixel,
            2,
            0,
            -52,
            0,
        )
        .and_then(|event| NSEvent::eventWithCGEvent(&event))
        .ok_or("missing horizontal wheel event")?;
        drop(state);
        assert!(
            !self.handle_epub_wheel_at(&window, &event, gutter),
            "floating reader controls must receive their own scroll events"
        );
        overlay.removeFromSuperview();
        assert!(self.handle_epub_wheel_at(&window, &event, gutter));
        assert!(self.handle_epub_wheel_at(&window, &event, gutter));
        let mut state = cell.borrow_mut();
        assert_eq!(
            state.epub_view.screen_page().0,
            1,
            "one gesture must turn exactly one leaf"
        );
        state.turn_by_key(-1)?;
        state.turn_by_key(-1)?;
        assert_eq!(state.epub.as_ref().unwrap().chapter, 1);
        let (screen, total) = state.epub_view.screen_page();
        assert_eq!(screen + 1, total);

        state.turn(1)?;
        state.set_board_visible(false)?;
        window.setContentSize(NSSize::new(1430.0, 820.0));
        window.contentView().unwrap().layoutSubtreeIfNeeded();
        state.epub_view.refresh_pagination();
        assert_eq!(
            state.epub_view.visible_pages(),
            0..2,
            "width {:?}",
            viewport.bounds()
        );
        state.epub_view.scroll_to(anchor);
        drop(state);
        for (width, height) in [(940., 622.), (1421., 790.), (970., 648.), (1430., 820.)] {
            window.setContentSize(NSSize::new(width, height));
            window.contentView().unwrap().layoutSubtreeIfNeeded();
            let s = cell.borrow();
            if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
                capture_test_view(&s.reader_workspace,&PathBuf::from(dir).join(format!("epub-resize-{width}.png")))?;
            }
            s.epub_view.rehearsal_verify_spread()?;
            assert_eq!(s.epub_view.scroll_offset(), anchor);
        }
        let state = cell.borrow_mut();
        let original = viewport.frame().size;
        // Simulate the tracking phase separately from the final reflow.
        viewport.setFrameSize(NSSize::new(621., 420.));
        state.epub_view.fit_live_spread();
        viewport.setFrameSize(NSSize::new(527., 390.));
        state.epub_view.fit_live_spread();
        if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            capture_test_view(&viewport, &PathBuf::from(dir).join("epub-resize-drag.png"))?;
        }
        state.epub_view.rehearsal_verify_spread()?;
        drop(state);
        unsafe {
            NSNotificationCenter::defaultCenter().postNotificationName_object(
                NSWindowDidEndLiveResizeNotification, Some(&window),
            );
        }
        let state = cell.borrow_mut();
        state.epub_view.rehearsal_verify_spread()?;
        assert_eq!(state.epub_view.visible_pages().len(), 1);
        for (width, height) in [(1004., 588.), (642., 474.), (911., 564.), (879., 508.),
                                (878., 509.), (877., 510.), (510., 448.), (993., 550.)] {
            viewport.setFrameSize(NSSize::new(width, height));
            state.epub_view.refresh_pagination();
            assert_eq!(state.epub_view.scroll_offset(), anchor);
            state.epub_view.scroll_to(0);
            let mut cursor = 0;
            loop {
                state.epub_view.rehearsal_verify_spread()?;
                let (first, last) = state.epub_view.visible_text_bounds().unwrap();
                assert_eq!(first, cursor);
                cursor = last + 1;
                if !state.epub_view.turn_page(1) {
                    break;
                }
            }
            assert_eq!(cursor, chapter_text.encode_utf16().count());
            state.epub_view.scroll_to(anchor);
        }
        viewport.setFrameSize(original);
        state.epub_view.scroll_to(0);
        let left = state.epub_view.left.scroll.documentVisibleRect();
        let right = state.epub_view.right.scroll.documentVisibleRect();
        assert!(right.origin.y >= left.origin.y + left.size.height - 1.0);
        let range = state
            .epub_view
            .rehearsal_visible_text(1)
            .ok_or("missing right EPUB page")?;
        let text = state
            .epub_view
            .right
            .text
            .string()
            .substringWithRange(range)
            .to_string();
        let start = text.len() - text.trim_start().len();
        let first = text[start..].chars().next().ok_or("right page has no readable text")?;
        let selection = NSRange::new(range.location + text[..start].encode_utf16().count(), first.len_utf16());
        state.epub_view.right.text.setSelectedRange(selection);
        state.epub_view.note_selection(&state.epub_view.right.text);
        let selected = state.epub_view.selected(2)?;
        assert_eq!(selected.start, selection.location);
        drop(state);
        for (width, height) in [(940., 622.), (1430., 820.)] {
            window.setContentSize(NSSize::new(width, height));
            window.contentView().unwrap().layoutSubtreeIfNeeded();
            let s = cell.borrow();
            let point = s.epub_view.rehearsal_point(selection);
            assert_eq!(s.epub_view.drag_at(point, 2).map(|(_, a)| a), Some(selected.clone()));
        }
        let mut state = cell.borrow_mut();
        let target = state.epub_view.rehearsal_point(selection);
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            state.rehearsal_wait_for_epub_pages()?;
            capture_test_view(&viewport, &PathBuf::from(directory).join("epub-spread.png"))?;
        }
        assert_eq!(
            state.epub_view.drag_at(target, 2).map(|(_, anchor)| anchor),
            Some(selected.clone()),
            "view {:?} right {:?} text {:?} point {target:?} at {:?}",
            viewport.visibleRect(),
            state.epub_view.right.scroll.visibleRect(),
            state.epub_view.right.text.visibleRect(),
            state
                .epub_view
                .right
                .text
                .convertPoint_fromView(target, None),
        );
        state.epub_view.highlight(&selected, 0);
        let marks = state.epub_view.anchor_rects(&selected);
        assert!(!marks.is_empty());
        assert!(
            marks[0].origin.x
                >= state
                    .epub_view
                    .right
                    .scroll
                    .convertRect_toView(state.epub_view.right.scroll.bounds(), None)
                    .origin
                    .x
        );
        state.set_shelf_rail_visible(true);
        state.layout_epub_body();
        assert_eq!(state.epub_view.visible_pages(), 0..2);
        state.set_board_visible(true)?;
        assert_eq!(state.epub_view.visible_pages().len(), 1);
        let shown = state.epub_view.rehearsal_visible_text(0).unwrap();
        assert!((shown.location..shown.location + shown.length).contains(&selected.start));
        assert_eq!(state.epub_view.scroll_offset(), selected.start);
        state.set_board_visible(false)?;
        assert!(!state.reading_shelf.view.isHidden());
        assert_eq!(state.epub_view.visible_pages(), 0..2);
        assert_eq!(state.epub_view.scroll_offset(), selected.start);
        if std::env::var_os("WENJIAN_BENCH_EPUB").is_some() {
            let saved_offset = state.epub_view.scroll_offset();
            let original = viewport.frame().size;
            for _ in 0..3 {
                let started = Instant::now();
                for _ in 0..10 {
                    viewport.setFrameSize(NSSize::new(original.width, original.height - 71.0));
                    state.epub_view.refresh_pagination();
                    viewport.setFrameSize(original);
                    state.epub_view.refresh_pagination();
                }
                let a = started.elapsed();
                let started = Instant::now();
                for _ in 0..5 {
                    state.apply_type(self,epub_view::Preferences([0,0,0,0,0,1]))?;
                    state.apply_type(self,Default::default())?;
                }
                let b = started.elapsed();
                let started = Instant::now();
                for _ in 0..10 {
                    state.epub_view.turn_page(1);
                    state.epub_view.turn_page(-1);
                }
                eprintln!("EPUB benchmark: height20={a:?} mode10={b:?} turn20={:?}", started.elapsed());
            }
            state.epub_view.scroll_to(saved_offset);
        }
        let saved_style=epub_view::Preferences([1,3,2,2,4,1]);
        state.store.add_mark(&id,MarkKind::Highlight,selected.clone())?;
        state.epub_view.reveal(&selected)?;
        state.apply_type(self,saved_style)?;
        assert_eq!(state.epub_view.selected(2)?, selected);
        assert!(state.epub_view.rehearsal_mark_present(&selected));
        if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            capture_test_view(&state.reader_workspace,&PathBuf::from(dir).join("epub-night.png"))?;
            let panel=typesetting::panel(self,saved_style);
            self.present_footnote(&state.epub_view.view,rect(50.,120.,16.,14.),"脚注原文示例");
            assert!(self.ivars().navigation.borrow().as_ref().is_some_and(|p|p.isShown()));
            self.close_navigation();
            assert!(panel.subviews().count()>=14);
            let sizes = panel.subviews().iter()
                .filter_map(|v| v.downcast::<NSPopUpButton>().ok())
                .find(|menu| menu.tag() == 1).ok_or("missing font size menu")?;
            assert_eq!(sizes.selectedItem().unwrap().title().to_string(), "20");
            assert_eq!(sizes.itemAtIndex(0).unwrap().title().to_string(), "14");
            assert_eq!(sizes.itemAtIndex(2).unwrap().tag(), 0);
        }
        assert_eq!(state.epub_view.visible_pages().len(),1);
        assert_eq!(state.epub_view.scroll_offset(),selected.start);
        let restored:epub_view::Preferences=crate::local_ui::load(&state.root,&format!("type-{id}")).unwrap();
        assert_eq!(restored.0,saved_style.0);
        state.apply_type(self,Default::default())?;
        assert_eq!(state.epub_view.selected(2)?, selected);
        for style in [epub_view::Preferences([0,0,0,1,0,1]), Default::default()] {
            state.apply_type(self, style)?;
            state.epub_view.rehearsal_verify_spread()?;
            assert_eq!(state.epub_view.selected(2)?, selected);
        }
        assert!(state.epub_view.rehearsal_mark_present(&selected));
        assert_eq!(state.epub_view.scroll_offset(),selected.start);
        assert_eq!(state.epub_view.visible_pages(),0..2);
        state.turn_by_key(1)?;
        assert_eq!(state.epub_view.visible_pages().start, 2);
        state.turn_by_key(-1)?;
        assert_eq!(state.epub_view.visible_pages(), 0..2);
        state.turn(-2)?;
        if state
            .epub
            .as_ref()
            .is_none_or(|session| session.chapter != 0)
            || state.epub_view.left.text.string().to_string() != opened
        {
            return Err("returning to the cover did not restore the image".into());
        }
        assert_eq!(state.epub_view.visible_pages(), 0..1);
        let dividers = fixture.with_file_name("dividers.epub");
        if dividers.exists() {
            let ncx = fixture.with_file_name("legacy-toc.epub");
            let legacy = Publication::open(&ncx)?;
            assert_eq!(legacy.toc[0].title, "旧书的分节");
            assert_eq!(legacy.toc[0].fragment.as_deref(), Some("target"));
            let other = state.store.import_book(&dividers)?;
            state.reload_books()?;
            state.open_library_book(self, &other)?;
            assert_eq!(state.epub.as_ref().unwrap().chapter, 1);
            state.turn(1)?;
            assert_eq!(state.epub.as_ref().unwrap().chapter, 3);
            state.turn_by_key(-1)?;
            assert_eq!(state.epub.as_ref().unwrap().chapter, 1);
            state.turn_by_key(1)?;
            assert_eq!(state.epub.as_ref().unwrap().chapter, 3);
            state.turn(1)?;
            state.turn(1)?;
            assert_eq!(state.epub.as_ref().unwrap().chapter, 5);
            assert_eq!(state.store.reading_position(&other)?.0, 5);
            assert!(state.load_epub_chapter(4, None).is_err());
            assert_eq!(state.epub.as_ref().unwrap().chapter, 5);
            state.rehearsal_wait_for_epub_pages()?;
            assert!(state.root.join(format!(".wenjian-pages-v1-{other}")).is_file());
        }
        Ok(vec![
            "opened an image-only SVG cover from the shelf and navigated to the next text section and back",
            "turned complete screen pages before crossing chapters and preserved the same text position across a resize",
            "verified layout line bounds and retained selections across resizing, page modes, font changes, and margin changes",
            "clicked the right edge and turned once with a horizontal wheel gesture over the blank margin",
            "displayed consecutive left and right pages, selected and dragged a right-page quote, and kept its exact text location during single-page reflow",
        ])
    }

    fn smoke_epub(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let root = state.root.clone();
        let id = state.store.import_book(fixture)?;
        let pdf_id = state.store.import_book(&fixture.with_extension("pdf"))?;
        state.reload_books()?;
        let book = state
            .books
            .iter()
            .find(|book| book.id == id)
            .cloned()
            .ok_or("EPUB wasn't filed in bookshelf")?;
        if book.title != "阅读联动样书" || book.format != BookFormat::Epub {
            return Err("EPUB book metadata missing".into());
        }
        state.open_book(book, self.mtm())?;
        let start = state.epub_view.left.text.string().to_string();
        if !start.contains("第一处原文。")
            || state.epub_toc_button.isHidden()
            || !state.reader.isHidden()
            || !state.display_mode.view.isHidden()
            || !state.pdf_zoom.isHidden()
            || state.epub_page_field.isHidden()
        {
            return Err("EPUB reader didn't show first chapter".into());
        }
        let image = epub_test_range(&start, "\u{fffc}").ok_or("EPUB image attachment missing")?;
        if state
            .epub_view
            .rehearsal_illustration_height(image.location)
            < 65.0
        {
            return Err("EPUB illustration did not occupy a rendered image row".into());
        }
        let select =
            epub_test_range(&start, "🙂 第一处原文。").ok_or("fixture quote one missing")?;
        state.epub_view.left.text.setSelectedRange(select);
        state.mark(MarkKind::Excerpt)?;
        state.open_search(self)?;
        state
            .search_panel
            .as_ref()
            .unwrap()
            .query
            .setStringValue(&ns("经验发生在我们和世界的关系中"));
        state.submit_search()?;
        state.rehearsal_wait_for_search(self)?;
        let searched = &state.search_panel.as_ref().unwrap().hits;
        if searched.len() != 1 || searched[0].anchor.page != 1 {
            return Err("EPUB search did not find the phrase in the second chapter".into());
        }
        state.open_search_result(0)?;
        if state.epub_view.selected(1)?.quote != "经验发生在我们和世界的关系中" {
            return Err("EPUB search selected the wrong UTF-16 range".into());
        }
        let toc_index = state
            .epub
            .as_ref()
            .ok_or("missing EPUB state")?
            .book
            .toc
            .iter()
            .position(|entry| entry.fragment.as_deref() == Some("target") && entry.depth == 1)
            .ok_or("nested table-of-contents entry missing")?;
        state.toggle_epub_toc(self);
        assert!(state.epub_toc.is_some());
        state.epub_toc.as_ref().unwrap().rehearse(self);
        state.refresh_epub_toc(self, true);
        if let Some(dir) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            capture_test_view(&state.epub_toc.as_ref().unwrap().view, &PathBuf::from(dir).join("epub-toc.png"))?;
        }
        let before = state.epub_view.scroll_offset();
        let chapter = state.epub.as_ref().unwrap().chapter;
        assert!(state.load_epub_chapter(1, Some("missing-fragment")).is_err());
        assert_eq!(state.epub.as_ref().unwrap().chapter, chapter);
        assert_eq!(state.epub_view.scroll_offset(), before);
        state.jump_epub_toc(toc_index)?;
        assert!(state.epub_toc.is_none());
        assert!(state.epub_toc_button.title().to_string().contains("分节：经验"));
        if state.epub.as_ref().ok_or("missing EPUB state")?.chapter != 1
            || state.epub_view.scroll_offset() == 0
        {
            return Err("EPUB table of contents didn't scroll to its nested heading".into());
        }
        let chapter = state.epub_view.left.text.string().to_string();
        let span = epub_test_range(&chapter, "🙂 经验发生在我们和世界的关系中。")
            .ok_or("fixture quote two missing")?;
        let expected = crate::store::Anchor {
            page: 1,
            start: span.location,
            len: span.length,
            quote: "🙂 经验发生在我们和世界的关系中。".into(),
            rects: Vec::new(),
        };
        state.epub_view.reveal(&expected)?;
        state.mark(MarkKind::Highlight)?;
        state.epub_view.reveal(&expected)?;
        let point = state
            .epub_view
            .rehearsal_point(NSRange::new(span.location + 3, 1));
        let window = state.window.clone();
        let editor = state.editor.clone();
        drop(state);
        let (_, quote) = self
            .drag_source_at(point)
            .ok_or("EPUB drag didn't hit selected text in the chapter")?;
        let expected = quote.anchor.clone();
        let drag = window
            .offer_quote(quote)
            .ok_or("EPUB drag token unavailable")?;
        let token = drag
            .stringForType(&drag::pasteboard_type())
            .ok_or("invalid EPUB drag token")?;
        if !editor.accept_excerpt(&window, &token, editor.string().length()) {
            return Err("EPUB drop did not save the citation".into());
        }
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        state.turn(1)?;
        let last = state.epub_view.left.text.string().to_string();
        if last.contains("wenjian_should_not_execute") || !last.contains("第二处原文保留自己的语境")
        {
            return Err("EPUB rendering lost visible text or included script content".into());
        }
        let mark = state
            .rehearsal_excerpts()?
            .last()
            .cloned()
            .ok_or("second EPUB citation missing")?;
        state.reveal(&mark)?;
        if state.epub_view.selected(1)? != expected
            || !state.epub_view.rehearsal_mark_present(&expected)
        {
            return Err("EPUB reading jump lost the quote or highlight".into());
        }
        state.persist_position()?;
        let pdf = state
            .books
            .iter()
            .find(|book| book.id == pdf_id)
            .cloned()
            .ok_or("PDF was not filed")?;
        state.open_book(pdf, self.mtm())?;
        if state.document.is_none() || state.epub.is_some() || state.reader.isHidden() {
            return Err("switching from EPUB to PDF did not restore the PDF reader".into());
        }
        let epub = state
            .books
            .iter()
            .find(|book| book.id == id)
            .cloned()
            .ok_or("EPUB was not filed")?;
        state.open_book(epub, self.mtm())?;
        if state.epub.as_ref().is_none_or(|book| book.chapter != 1)
            || state.epub_view.scroll_offset() == 0
        {
            return Err("switching from PDF back to EPUB lost the reading position".into());
        }
        let parent = root.parent().ok_or("missing test parent")?;
        let archived = parent.join("epub-backup");
        let recovered = parent.join("epub-restored");
        assert_eq!(backup::export(&root, &archived)?, 2);
        assert_eq!(backup::restore_new(&archived, &recovered)?, 2);
        let reopened = Store::open(&recovered)?;
        let file = reopened.book_path(&id, BookFormat::Epub)?;
        if crate::store::digest_file(&file)? != id
            || reopened.excerpts(&id)?.len() != 2
            || reopened
                .books()?
                .iter()
                .find(|book| book.id == id)
                .is_none_or(|book| book.offset == 0)
            || crate::store::digest_file(&reopened.pdf_path(&pdf_id)?)? != pdf_id
        {
            return Err("EPUB backup lost the original, citations or reading position".into());
        }
        Ok(vec![
            "imported a local reflowable EPUB and navigated to a nested table-of-contents anchor",
            "rendered an archive illustration, preserved citation offsets, and jumped to the exact whole-book search match",
            "selected real AppKit text, kept the Chinese and emoji, and dragged a second quote into the board",
            "turned chapters and recovered the precise quote and its rendered highlight",
            "switched between EPUB and PDF and verified both originals, citations and scroll position in a mixed backup",
        ])
    }

    fn smoke_epub_reopen(&self) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let book = state
            .books
            .iter()
            .find(|book| book.format == BookFormat::Epub)
            .ok_or("no books in EPUB backup")?
            .clone();
        state.open_book(book, self.mtm())?;
        if state.epub.as_ref().is_none_or(|epub| epub.chapter != 1)
            || state.epub_view.scroll_offset() == 0
            || state.rehearsal_excerpts()?.len() != 2
        {
            return Err(
                "a fresh process did not restore the EPUB reading position and quotes".into(),
            );
        }
        let first = state
            .rehearsal_excerpts()?
            .first()
            .cloned()
            .ok_or("no first EPUB citation")?;
        state.reveal(&first)?;
        if state.epub_view.selected(0)? != first.anchor {
            return Err("restored EPUB citation no longer points to the first chapter".into());
        }
        Ok(vec![
            "a new process reopened the restored EPUB, positioned the chapter, and jumped to the first quotation",
        ])
    }

    fn smoke_epub_pages(&self, fixture: &Path, reopen: bool) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let id = if reopen {
            crate::store::digest_file(fixture)?
        } else {
            state.store.import_book(fixture)?
        };
        state.reload_books()?;
        if reopen {
            state.resume_reader(self)?;
            if state.current.as_ref().is_none_or(|book| book.id != id) {
                return Err("opening Reading did not resume the last book".into());
            }
        } else {
            state.open_library_book(self, &id)?;
            state.turn(1)?;
            if state.epub.as_ref().unwrap().chapter != 1 {
                return Err("chapter turning was blocked by EPUB page indexing".into());
            }
        }
        state.rehearsal_wait_for_epub_pages()?;
        if state.epub_page_kind.stringValue().to_string() != "书内" {
            return Err("declared EPUB print pages were not loaded".into());
        }
        if !reopen {
            state.epub_page_field.setStringValue(&ns("V"));
            state.jump_epub_page()?;
            if state.epub.as_ref().unwrap().chapter != 0
                || state.epub_page_field.stringValue().to_string() != "v"
            {
                return Err("Roman print page did not go to the opening section".into());
            }
            state.epub_page_field.setStringValue(&ns("第 １１ 页"));
            state.jump_epub_page()?;
            let session = state.epub.as_ref().unwrap();
            if session.chapter != 1
                || state.epub_view.scroll_offset() != session.fragments["target"]
            {
                return Err("printed page 11 did not seek to its chapter fragment".into());
            }
            state.epub_page_field.setStringValue(&ns("99"));
            if state.jump_epub_page().is_ok() || state.epub.as_ref().unwrap().chapter != 1 {
                return Err("broken page anchor changed the current location".into());
            }
            state.epub_page_field.setStringValue(&ns("123456"));
            state.jump_epub_page()?;
        }
        let session = state.epub.as_ref().unwrap();
        if session.chapter != 2
            || state.epub_view.scroll_offset() != session.fragments["printed-last"]
            || state.epub_page_field.stringValue().to_string() != "123456"
        {
            return Err(
                "printed page at the end of a short chapter did not preserve its position".into(),
            );
        }
        let page = &state.epub_page_field;
        let label = page.cell().ok_or("missing EPUB page field cell")?;
        if page.frame().size.width < label.cellSize().width
            || state.epub_page_kind.frame().origin.x < page.frame().origin.x + page.frame().size.width
            || !state.epub_view.progress_text().contains("123456")
        {
            return Err(format!("six-digit EPUB page was clipped: {:?}, {:?}, {}",
                page.frame(), label.cellSize(), state.epub_view.progress_text()).into());
        }
        if reopen {
            return Ok(vec![
                "opened Reading in a fresh AppKit process and restored the last book to the exact six-digit print page",
            ]);
        }
        let estimated_id = state
            .store
            .import_book(&fixture.with_file_name("unpaginated.epub"))?;
        state.reload_books()?;
        let estimate = state
            .books
            .iter()
            .find(|book| book.id == estimated_id)
            .ok_or("unpaginated book missing")?
            .clone();
        state.open_book(estimate, self.mtm())?;
        state.rehearsal_wait_for_epub_pages()?;
        if state.epub_page_kind.stringValue().to_string() != "估算" {
            return Err("EPUB without page markers did not offer estimated pages".into());
        }
        state.epub_page_field.setStringValue(&ns("3"));
        state.jump_epub_page()?;
        let estimated = state.current.as_ref().unwrap();
        if estimated.page != 1
            || estimated.offset < 750
            || state.epub_page_field.stringValue().to_string() != "3"
        {
            return Err("the third estimated page did not locate its text boundary".into());
        }
        state.epub_page_field.setStringValue(&ns("10000"));
        if state.jump_epub_page().is_ok() || state.current.as_ref().unwrap().page != 1 {
            return Err("out-of-range estimated page changed the reading position".into());
        }
        state.open_library_book(self, &id)?;
        state.finish_reading(self)?;
        Ok(vec![
            "showed a six-digit EPUB page in the editable control and the footer without clipping",
            "indexed printed EPUB pages while chapter turning remained available",
            "jumped by Roman label, full-width digits and an exact short-chapter fragment",
            "ignored a broken print anchor and rejected an out-of-range estimated page",
            "jumped to an estimated page in an EPUB without a page list",
        ])
    }
}

impl Controller {
    fn smoke_comparison_scan(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let cell = self.ivars().state.get().ok_or("missing window")?;
        let mut state = cell.borrow_mut();
        let first = state
            .store
            .import_book(&fixture.with_file_name("scan.pdf"))?;
        let second = state.store.import_book(fixture)?;
        state.reload_books()?;
        let primary = state
            .books
            .iter()
            .find(|book| book.id == first)
            .ok_or("primary scan missing")?
            .clone();
        state.open_book(primary, self.mtm())?;
        state.open_comparison(&second)?;
        let wait_since = Instant::now();
        while state.store.cached_ocr(&first, 0)?.is_none()
            || state.store.cached_ocr(&second, 0)?.is_none()
        {
            if state.scan.busy() && state.compare.scan.busy() {
                return Err("two OCR workers were active simultaneously".into());
            }
            let State {
                scan,
                compare,
                store,
                ..
            } = &mut *state;
            scan.poll_scheduled(store, Some(&first), Some(0), !compare.scan.busy())?;
            compare.poll(store, !scan.busy())?;
            if wait_since.elapsed() > Duration::from_secs(24) {
                return Err("did not cache both scanned books".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.05));
        }
        let right = state.compare.pdf.clone();
        let document = state
            .compare
            .document
            .clone()
            .ok_or("comparison PDF missing")?;
        let page = unsafe { document.pageAtIndex(0) }.ok_or("comparison page missing")?;
        let cache = state
            .store
            .cached_ocr(&second, 0)?
            .ok_or("comparison OCR cache missing")?;
        let (left, end) = cache
            .rehearsal_line("Reading connects")
            .ok_or("comparison OCR text not recognized")?;
        unsafe { right.goToRect_onPage(left.union(end).rect(), &page) };
        right.layoutSubtreeIfNeeded();
        let center = |rect: crate::ocr::PageRect| {
            let rect = unsafe { right.convertRect_fromPage(rect.rect(), &page) };
            right.convertPoint_toView(
                NSPoint::new(
                    rect.origin.x + rect.size.width / 2.0,
                    rect.origin.y + rect.size.height / 2.0,
                ),
                None,
            )
        };
        let editor = state.editor.clone();
        let window = state.window.clone();
        drop(state);
        self.reader_clicked(center(left));
        if !self.begin_scan_selection(center(left)) {
            return Err("comparison OCR selection did not start in the right pane".into());
        }
        self.extend_scan_selection(center(end));
        let (_, quote) = self
            .drag_source_at(center(left))
            .ok_or("right OCR selection was not draggable")?;
        if quote.book_id != second
            || !quote
                .anchor
                .quote
                .contains("Reading connects questions and ideas")
            || quote.anchor.rects.is_empty()
            || cell.borrow().compare.selected()? != quote.anchor
        {
            return Err(
                "right pane returned OCR text from the wrong book or missed the selection".into(),
            );
        }
        let payload = window
            .offer_quote(quote)
            .ok_or("right OCR transfer missing")?;
        let token = payload
            .stringForType(&drag::pasteboard_type())
            .ok_or("right OCR token missing")?;
        if !editor.accept_excerpt(&window, &token, 0) {
            return Err("right OCR excerpt did not reach the shared board".into());
        }
        Ok(vec![
            "cached both scanned books without concurrent OCR workers",
            "dragged right-pane OCR text into the left book's board with the exact source coordinates",
        ])
    }

    fn smoke_comparison(&self, fixture: &Path, reopen: bool) -> Result<Vec<&'static str>> {
        let cell = self.ivars().state.get().ok_or("missing window")?;
        let mut state = cell.borrow_mut();
        let second_file = fixture.with_extension("epub");
        let (first, second) = if reopen {
            (
                crate::store::digest_file(fixture)?,
                crate::store::digest_file(&second_file)?,
            )
        } else {
            (
                state.store.import_book(fixture)?,
                state.store.import_book(&second_file)?,
            )
        };
        state.reload_books()?;
        let book = state
            .books
            .iter()
            .find(|book| book.id == first)
            .ok_or("primary book missing")?
            .clone();
        state.open_book(book, self.mtm())?;
        let phrase = "经验发生在我们和世界的关系中";
        if reopen {
            let cross = state
                .rehearsal_excerpts()?
                .iter()
                .find(|mark| mark.book_id == second)
                .ok_or("restored board did not load its cross-book reference")?
                .clone();
            if state.compare.attached() || state.reader_page() != Some(1) {
                return Err("restored primary progress or initial layout is wrong".into());
            }
            state.reveal(&cross)?;
            if state.compare.selected()?.quote != phrase || state.reader_page() != Some(1) {
                return Err(
                    "restored citation did not return to the right book and chapter".into(),
                );
            }
            return Ok(vec![
                "restored both books, the shared board, reading positions and its navigable cross-book citation",
            ]);
        }

        state.go_to_page(1)?;
        let doc = state.document.as_ref().ok_or("primary PDF missing")?;
        let page = unsafe { doc.pageAtIndex(1) }.ok_or("primary PDF page missing")?;
        let left_quote = unsafe { page.selectionForRange(NSRange::new(0, 6)) }
            .ok_or("primary PDF text missing")?;
        unsafe { state.reader.setCurrentSelection(Some(&left_quote)) };
        state.mark(MarkKind::Excerpt)?;
        state.open_comparison(&second)?;
        state.window.contentView().unwrap().layoutSubtreeIfNeeded();
        let left = state.primary_pane.frame();
        let right = state.compare.view.frame();
        if left.size.width < 300.0
            || right.size.width < 300.0
            || right.origin.x + 0.5 < left.origin.x + left.size.width
        {
            return Err(format!("two readers are not side by side: {left:?}; {right:?}").into());
        }
        {
            let State { compare, store, .. } = &mut *state;
            compare.turn(1, store)?;
        }
        let whole = state.compare.epub.left.text.string().to_string();
        let selected = epub_test_range(&whole, phrase).ok_or("comparison chapter did not load")?;
        state.compare.epub.scroll_to(selected.location);
        let comparison_offset = state.compare.epub.scroll_offset();
        for visible in [false, true] {
            state.set_board_visible(visible)?;
            if state.reader_page() != Some(1)
                || state.compare.epub.scroll_offset() != comparison_offset
            {
                return Err("toggling the board moved a book during comparison".into());
            }
        }
        state.compare.epub.left.text.setSelectedRange(selected);
        let point = state
            .compare
            .epub
            .rehearsal_point(NSRange::new(selected.location + 2, 1));
        let detail = format!(
            "point={point:?}, text={:?}, clip={:?}, local={:?}, comparison={}, source={}",
            state.compare.epub.left.text.visibleRect(),
            state.compare.epub.left.scroll.documentVisibleRect(),
            state
                .compare
                .epub
                .left
                .text
                .convertPoint_fromView(point, None),
            state.compare.body_contains(point),
            state.compare.epub.drag_at(point, 1).is_some(),
        );
        let window = state.window.clone();
        let editor = state.editor.clone();
        drop(state);
        self.reader_clicked(point);
        let (_, quote) = self
            .drag_source_at(point)
            .ok_or_else(|| format!("comparison text couldn't be dragged: {detail}"))?;
        if quote.book_id != second || quote.anchor.page != 1 || quote.anchor.quote != phrase {
            return Err("dragged comparison source mixed up book, chapter or text".into());
        }
        let item = window
            .offer_quote(quote)
            .ok_or("missing comparison drag token")?;
        let token = item
            .stringForType(&drag::pasteboard_type())
            .ok_or("missing token")?;
        if !editor.accept_excerpt(&window, &token, editor.string().length()) {
            return Err("comparison excerpt could not be dropped in the shared board".into());
        }

        let mut state = cell.borrow_mut();
        if state.reader_page() != Some(1)
            || state.rehearsal_excerpts()?.len() != 2
            || state.rehearsal_excerpts()?[0].book_id != first
            || state.rehearsal_excerpts()?[1].book_id != second
        {
            return Err(
                "comparison changed primary progress or incorrectly filed a citation".into(),
            );
        }
        let cross = state.rehearsal_excerpts()?[1].clone();
        let (citation, range) =
            board::citation_at(state.editor.storage(), 1).ok_or("missing dropped text")?;
        assert_eq!(citation.label, phrase);
        let bounds = state.editor.visibleRect();
        state.show_citation(self, citation, range, bounds)?;
        let preview = state.preview.as_ref().ok_or("missing excerpt chooser")?;
        preview.passage.setSelectedRange(NSRange::new(0, 4));
        state.rename_preview(true)?;
        let (shortened, _) =
            board::citation_at(state.editor.storage(), 1).ok_or("missing shortened excerpt")?;
        assert_eq!(shortened.label, phrase.chars().take(4).collect::<String>());
        assert_eq!(
            state
                .store
                .reading_mark(shortened.id)?
                .unwrap()
                .anchor
                .quote,
            phrase
        );
        let second_board = state.store.board(&second)?;
        if !second_board.body.is_empty() || !state.store.board(&first)?.is_draft {
            return Err("shared draft was written into the wrong book's board".into());
        }
        state.compare.epub.left.text.setSelectedRange(selected);
        state.mark(MarkKind::Highlight)?;
        if state.store.marks(&second, 1)?.len() != 1 || !state.store.marks(&first, 1)?.is_empty() {
            return Err("comparison highlight was filed into the wrong book".into());
        }
        {
            let State { compare, store, .. } = &mut *state;
            let highlight = store.page_highlights(&second, 1)?.pop().unwrap();
            let offset = compare.epub.scroll_offset();
            assert!(compare.epub.rehearsal_mark_present(&highlight.anchor));
            store.db.execute("UPDATE marks SET plugin_archived_at=1 WHERE id=?1", [highlight.id])?;
            compare.reload_marks(store)?;
            assert!(!compare.epub.rehearsal_mark_present(&highlight.anchor));
            store.db.execute("UPDATE marks SET plugin_archived_at=NULL WHERE id=?1", [highlight.id])?;
            compare.reload_marks(store)?;
            assert!(compare.epub.rehearsal_mark_present(&highlight.anchor));
            assert_eq!(compare.epub.scroll_offset(), offset);
        }
        state.open_search(self)?;
        state
            .search_panel
            .as_ref()
            .unwrap()
            .query
            .setStringValue(&ns(phrase));
        state.submit_search()?;
        state.rehearsal_wait_for_search(self)?;
        state.open_search_result(0)?;
        if state.compare.selected()?.quote != phrase || state.reader_page() != Some(1) {
            return Err("comparison search result did not return to the right book".into());
        }
        state.save_board()?;
        state.swap_comparison(self.mtm())?;
        if state.current.as_ref().unwrap().id != second
            || state.compare.book.as_ref().unwrap().id != first
            || state.editor.string().length() != 0
        {
            return Err("swapping books mixed their independent boards".into());
        }
        state.editor.setString(&ns("对照书的独立笔记"));
        state.save_board()?;
        state.swap_comparison(self.mtm())?;
        if state.editor.string().length() != 2 || state.reader_page() != Some(1) {
            return Err("swapping back lost shared notes or first-book progress".into());
        }
        state.toggle_comparison()?;
        if state.compare.attached() {
            return Err("comparison pane did not close".into());
        }
        state.reveal(&cross)?;
        if state.compare.selected()?.quote != phrase || state.reader_page() != Some(1) {
            return Err("shared reference did not reopen the comparison book".into());
        }
        state.persist_position()?;
        let State {
            compare,
            store,
            root,
            ..
        } = &mut *state;
        compare.persist(store)?;
        let parent = root.parent().ok_or("missing rehearsal directory")?;
        let archive = parent.join("comparison-backup");
        assert_eq!(backup::export(root, &archive)?, 2);
        assert_eq!(
            backup::restore_new(&archive, &parent.join("comparison-restored"))?,
            2
        );
        Ok(vec![
            "read a PDF and EPUB side by side without changing the other reading position",
            "dragged an EPUB excerpt into the PDF's note board and retained both source IDs",
            "highlighted and searched in the comparison book",
            "swapped independent boards and reopened the comparison pane from a saved citation",
            "backed up both source books and boards",
        ])
    }
}

impl Controller {
    fn smoke_questions(&self, fixture: &Path, reopen: bool) -> Result<Vec<&'static str>> {
        let cell = self.ivars().state.get().ok_or("missing window")?;
        let mut state = cell.borrow_mut();
        let id = if reopen {
            crate::store::digest_file(fixture)?
        } else {
            state.store.import_book(fixture)?
        };
        state.reload_books()?;
        let book = state
            .books
            .iter()
            .find(|book| book.id == id)
            .ok_or("test PDF missing")?
            .clone();
        state.open_book(book, self.mtm())?;
        if !reopen {
            state.go_to_page(1)?;
            state.persist_position()?;
            state.editor.setString(&ns("这条读书笔记应当单独保存"));
            state.save_board()?;
        }
        let State {
            questions, store, ..
        } = &mut *state;
        let view = questions.get_or_insert_with(|| Questions::new(self));
        view.show(self, store)?;
        if reopen {
            let nodes = store.questions()?;
            let root = nodes
                .iter()
                .find(|node| node.parent.is_none())
                .ok_or("restored core question missing")?;
            let first = nodes
                .iter()
                .find(|node| node.parent == Some(root.id) && node.ordinal == 1)
                .ok_or("restored first subquestion missing")?;
            view.select(store, first.id)?;
            let draft = store.question_detail(first.id)?;
            if !draft.unsaved
                || draft.draft.body != "这句话还没想完。"
                || draft.draft.reason != "待补论据"
                || store.question_history(first.id)?.len() != 3
                || view.rehearsal_label(first.id).as_deref() != Some("1  概念的边界")
                || store.reading_position(&id)? != (1, 0)
            {
                return Err(
                    "restored draft, history, graph label or reading position differs".into(),
                );
            }
            return Ok(vec![
                "restored the local tree, current draft, timestamped versions and the original reading position",
            ]);
        }
        let root = view.create(self, store, "我们怎样理解眼前的问题？")?;
        let first = view.create(self, store, "概念是什么")?;
        let child = view.create(self, store, "什么时候出现例外")?;
        view.select(store, root)?;
        let second = view.create(self, store, "有哪些现实案例")?;
        if view.rehearsal_label(root).as_deref() != Some("我们怎样理解眼前的问题？")
            || view.rehearsal_label(first).as_deref() != Some("1  概念是什么")
            || view.rehearsal_label(child).as_deref() != Some("1.1  什么时候出现例外")
            || view.rehearsal_label(second).as_deref() != Some("2  有哪些现实案例")
        {
            return Err("visual tree numbering mixed root, siblings or descendants".into());
        }
        view.select(store, first)?;
        view.rehearsal_text("概念是什么", "第一种理解。", "");
        if view.commit(self, store).is_ok()
            || !store.question_detail(first)?.unsaved
            || store.question_history(first)?.len() != 1
        {
            return Err("missing reason incorrectly committed or lost the draft".into());
        }
        view.rehearsal_text("概念是什么", "第一种理解。", "先记下初步解释");
        view.commit(self, store)?;
        view.rehearsal_text("概念的边界", "修订之后的理解。", "原题范围太宽");
        view.commit(self, store)?;
        let history = store.question_history(first)?;
        if history.len() != 3
            || history[0].reason != "原题范围太宽"
            || history.iter().any(|version| version.saved_at <= 0)
            || store.question_revision(first, Some(2))?.body != "第一种理解。"
        {
            return Err("prior version or reason did not survive the edit".into());
        }
        view.rehearsal_text("概念的边界", "这句话还没想完。", "待补论据");
        view.select(store, second)?;
        view.select(store, first)?;
        if store.question_detail(first)?.draft.body != "这句话还没想完。"
            || store.question_history(first)?.len() != 3
        {
            return Err("switching questions did not save the uncommitted draft".into());
        }
        let question_window = view.window.clone();
        let State { root, window, .. } = &*state;
        let destination = root.parent().ok_or("missing test directory")?.to_owned();
        let reading_window = window.clone();
        drop(state);
        question_window.performClose(None);
        reading_window.makeKeyAndOrderFront(None);
        let state = cell.borrow();
        if state.reader_page() != Some(1)
            || state.editor.string().to_string() != "这条读书笔记应当单独保存"
        {
            return Err("leaving the graph affected the reading window".into());
        }
        let archive = destination.join("question-backup");
        assert_eq!(backup::export(&state.root, &archive)?, 1);
        assert_eq!(
            backup::restore_new(&archive, &destination.join("questions-restored"))?,
            1
        );
        Ok(vec![
            "rendered a core question, distinct children and nested numbers 1, 1.1 and 2",
            "saved a draft without a reason, then kept both committed revisions and their reasons",
            "preserved edits across selection changes and returned to the same PDF page and board",
            "backed up the question tree and draft with the reading library",
        ])
    }
}

impl Controller {
    fn smoke_cards(&self, reopen: bool) -> Result<Vec<&'static str>> {
        use crate::cards::{Filter, Kind};
        let cell = self.ivars().state.get().ok_or("missing window")?;
        let mut state = cell.borrow_mut();
        let filter = Filter {
            kind: Some(Kind::Question),
            tag: Some("阅读".into()),
            text: "断句".into(),
            linked: None,
        };
        if reopen {
            let found = state.store.card_list(&filter, None)?;
            if found.len() != 1 || !found[0].draft {
                return Err("restored card was not searchable as a draft".into());
            }
            let id = found[0].id;
            let detail = state.store.card(id)?;
            if detail.content.quote != "这里保留原书的断句。"
                || detail.content.source != "《样书》 第 8 页"
                || detail.content.thought != "恢复后还要继续想。"
                || detail.reason != "补了一点没有想完"
                || state.store.card_history(id)?.len() != 2
            {
                return Err("restored card changed its original, source, draft or history".into());
            }
            let nodes = state.store.questions()?;
            let promoted = nodes
                .iter()
                .find(|question| question.title == "断句能改变理解吗")
                .ok_or("restored promoted question missing")?;
            let promoted = promoted.id;
            if state.store.card_questions(id)?.len() != 2
                || state.store.question_revision(promoted, None)?.body != "我在考虑两种解读。"
            {
                return Err("restored graph links or promoted thought changed".into());
            }
            state.show_card_question(self, promoted)?;
            if state.questions.as_ref().unwrap().rehearsal_linked() != Some(id) {
                return Err("restored question does not open its linked card".into());
            }
            state.show_cards(self, Some(id))?;
            return Ok(vec![
                "restored distinctly stored quote, source, thought, searchable draft, versions and both graph links",
            ]);
        }
        let root = state
            .store
            .create_question(None, "读书中如何找到自己的问题")?;
        let existing = state.store.create_question(Some(root), "阅读的语境")?;
        state.show_cards(self, None)?;
        let State { cards, store, .. } = &mut *state;
        let view = cards.as_mut().unwrap();
        view.rehearsal_edit(Kind::Idea, "", "", "暂时没有位置的想法。", "随记，阅读", "");
        view.save(self, store)?;
        let unlinked = store.card_list(&Filter::default(), None)?[0].id;
        view.rehearsal_edit(
            Kind::Idea,
            "",
            "",
            "记录可以先写得很粗糙。",
            "随记，阅读",
            "",
        );
        view.save(self, store)?;
        if !store.card_questions(unlinked)?.is_empty()
            || !store.card_history(unlinked)?.is_empty()
            || store.card(unlinked)?.content.thought != "记录可以先写得很粗糙。"
        {
            return Err("independent edits incorrectly created question links or versions".into());
        }
        view.new_card(self, store)?;
        view.rehearsal_edit(
            Kind::Question,
            "这里保留原书的断句。",
            "《样书》 第 8 页",
            "两种读法有什么差异？",
            "阅读，未归类、阅读",
            "",
        );
        view.save(self, store)?;
        let id = view.rehearsal_attach(self, store, existing)?;
        view.rehearsal_attach(self, store, existing)?;
        if view.rehearsal_filter(self, store, "断句", "阅读")? != [id]
            || store.card(id)?.content.tags != ["阅读", "未归类"]
            || store.card_history(id)?.len() != 1
            || store.card_questions(id)? != [existing]
        {
            return Err("filter, original tags, or first link was not stable".into());
        }
        view.rehearsal_edit(
            Kind::Question,
            "这里保留原书的断句。",
            "《样书》 第 8 页",
            "我在考虑两种解读。",
            "阅读，未归类",
            "",
        );
        if view.save(self, store).is_ok()
            || !store.card(id)?.draft
            || store.card_history(id)?.len() != 1
        {
            return Err(
                "missing revision reason committed a card instead of keeping the draft".into(),
            );
        }
        view.rehearsal_edit(
            Kind::Question,
            "这里保留原书的断句。",
            "《样书》 第 8 页",
            "我在考虑两种解读。",
            "阅读，未归类",
            "更准确地区分两种读法",
        );
        view.save(self, store)?;
        let history = store.card_history(id)?;
        if history.len() != 2
            || store.card_version(id, history[1].id)?.thought != "两种读法有什么差异？"
            || history[0].reason != "更准确地区分两种读法"
        {
            return Err("dated card versions did not preserve the prior text and reason".into());
        }
        let question = view.rehearsal_promote(store, root, "断句能改变理解吗")?;
        state.show_card_question(self, question)?;
        let q = state.questions.as_ref().unwrap();
        if q.rehearsal_label(question).as_deref() != Some("2  断句能改变理解吗")
            || q.rehearsal_linked() != Some(id)
            || state.store.card_questions(id)?.len() != 2
        {
            return Err("promoted card or backlink did not appear in the question graph".into());
        }
        state.show_cards(self, Some(id))?;
        let view = state.cards.as_ref().unwrap();
        view.rehearsal_edit(
            Kind::Question,
            "这里保留原书的断句。",
            "《样书》 第 8 页",
            "恢复后还要继续想。",
            "阅读，未归类",
            "补了一点没有想完",
        );
        let window = view.window.clone();
        drop(state);
        window.performClose(None);
        let state = cell.borrow();
        let saved = state.store.card(id)?;
        if !saved.draft || saved.content.thought != "恢复后还要继续想。" {
            return Err("closing the card shelf lost a pending draft".into());
        }
        let parent = state.root.parent().ok_or("missing test directory")?;
        let archive = parent.join("cards-backup");
        assert_eq!(backup::export(&state.root, &archive)?, 0);
        assert_eq!(
            backup::restore_new(&archive, &parent.join("cards-restored"))?,
            0
        );
        Ok(vec![
            "edited an independent unfiled card and kept original text, source and thought separate",
            "combined search, custom tag and question type and avoided a duplicate link",
            "kept the first-linked original and the dated revision reason",
            "promoted the question card inside the graph while retaining both links in the shelf",
            "saved a pending draft when closing the shelf and verified export",
        ])
    }
}

impl Controller {
    fn smoke_cross(&self, reopen: bool) -> Result<Vec<&'static str>> {
        let cell = self.ivars().state.get().ok_or("missing window")?;
        let mut state = cell.borrow_mut();
        let State {
            questions,
            store,
            root,
            ..
        } = &mut *state;
        let view = questions.get_or_insert_with(|| Questions::new(self));
        view.show(self, store)?;
        if reopen {
            let items = store.questions()?;
            let all = crate::questions::tree(&items);
            let find = |number: &str| {
                all.iter()
                    .find(|node| node.number == number)
                    .map(|node| node.question.id)
                    .ok_or("restored cross question number missing")
            };
            let x1 = find("X1")?;
            let nested = find("X1.1.1")?;
            let x2 = find("X2")?;
            if view.rehearsal_node_frame(x1).is_some()
                || !view.rehearsal_expand_control(x1)
                || store
                    .cross_sources()?
                    .get(&x2)
                    .is_none_or(|sources| !sources.contains(&nested))
                || store
                    .cross_source_version(x1, 1)?
                    .is_none_or(|sources| sources.len() != 2)
                || store
                    .cross_sources()?
                    .get(&x1)
                    .is_none_or(|sources| sources.len() != 3)
                || store.question_detail(x1)?.draft.body != "保留的交叉思考草稿"
            {
                return Err("restored cross graph lost its collapsed default, source history, nested links or note draft".into());
            }
            view.show_question(self, store, nested)?;
            if view.rehearsal_label(nested).as_deref() != Some("X1.1.1  再下一层") {
                return Err("deep cross branch was not navigable after restoring".into());
            }
            view.remember_view(store);
            let mut reopened = Questions::new(self);
            reopened.show(self, store)?;
            if reopened.rehearsal_node_frame(nested).is_none() {
                return Err("new workspace did not restore the locally expanded branch".into());
            }
            reopened.window.orderOut(None);
            return Ok(vec![
                "restored local branch expansion in a new workspace without changing the backup",
                "restored collapsed cross groups, original and revised sources, nested links and a pending note",
            ]);
        }
        let top = view.create(self, store, "我的主问题")?;
        let one = view.create(self, store, "第一个方向")?;
        let one_child = view.create(self, store, "第一个子问题")?;
        view.select(store, top)?;
        let two = view.create(self, store, "第二个方向")?;
        let two_child = view.create(self, store, "第二个子问题")?;
        view.select(store, top)?;
        let three = view.create(self, store, "第三个方向")?;
        let ordinary = [top, one, one_child, two, two_child, three];
        let baseline = ordinary.map(|id| view.rehearsal_node_frame(id));
        let x1 = view.create_cross(self, store, "两个来源的联系", &[one_child, two_child])?;
        if !view.rehearsal_expand_control(x1)
            || view.rehearsal_label(x1).as_deref() != Some("X1  两个来源的联系")
        {
            return Err("cross topic couldn't open in the canvas and its own editor".into());
        }
        if let Some(directory) = std::env::var_os("WENJIAN_SMOKE_CAPTURE_DIR") {
            let content = view
                .window
                .contentView()
                .ok_or("question window unavailable")?;
            capture_test_view(&content, &PathBuf::from(directory).join("questions.png"))?;
        }
        let child = view.create(self, store, "交叉延伸")?;
        let deep = view.create(self, store, "再下一层")?;
        let deep_frame = view
            .rehearsal_node_frame(deep)
            .ok_or("could not see nested cross child")?;
        let child_frame = view
            .rehearsal_node_frame(child)
            .ok_or("missing cross child")?;
        if deep_frame.origin.y != child_frame.origin.y
            || deep_frame.origin.x <= child_frame.origin.x
            || view.rehearsal_label(deep).as_deref() != Some("X1.1.1  再下一层")
        {
            return Err("cross descendants occupied the same level or wrong numbering".into());
        }
        let x2 = view.create_cross(self, store, "深层子问题的联系", &[deep, two_child])?;
        if view.rehearsal_sources() != [deep, two_child] {
            return Err("the selected cross topic did not expose its source numbering".into());
        }
        view.toggle_branch(self, store, x1)?;
        if view.rehearsal_node_frame(deep).is_some()
            || view.rehearsal_node_frame(x2).is_none()
            || ordinary.map(|id| view.rehearsal_node_frame(id).map(|frame| frame.origin.x))
                != baseline.map(|frame| frame.map(|frame| frame.origin.x))
        {
            return Err(
                "collapsing one branch moved the regular columns or closed another branch".into(),
            );
        }
        view.select(store, x1)?;
        view.rehearsal_text("两个来源的联系", "这段交叉思考已经保存", "记录关联的解释");
        view.commit(self, store)?;
        view.rehearsal_text("两个来源的联系", "保留的交叉思考草稿", "补记遗漏");
        view.revise_cross(
            self,
            store,
            x1,
            &[one, two, three],
            "把联系扩展到第三个方向",
        )?;
        if store.question_revision(x1, None)?.body != "这段交叉思考已经保存"
            || store.question_detail(x1)?.draft.body != "保留的交叉思考草稿"
            || store.question_history(x1)?[0].reason != "把联系扩展到第三个方向"
            || store.cross_source_version(x1, 2)? != Some(vec![one_child, two_child])
        {
            return Err(
                "rewiring the cross overwrote its draft, committed note or prior sources".into(),
            );
        }
        if store.revise_cross(x1, &[x2, three], "造成循环").is_ok() {
            return Err("cyclic cross source edit unexpectedly succeeded".into());
        }
        view.select(store, top)?;
        let fourth = view.create(self, store, "第四个方向")?;
        if view.rehearsal_label(fourth).as_deref() != Some("4  第四个方向") {
            return Err("cross insertion affected ordinary question numbering".into());
        }
        let parent = root.parent().ok_or("missing rehearsal folder")?;
        let archive = parent.join("cross-backup");
        assert_eq!(backup::export(root, &archive)?, 0);
        assert_eq!(
            backup::restore_new(&archive, &parent.join("cross-restored"))?,
            0
        );
        Ok(vec![
            "created a separate numbered cross topic and two levels of canvas descendants",
            "linked a deep cross descendant to a regular question, then independently collapsed its branch",
            "kept ordinary frames and numbering, preserved the note and revision reason, and rejected a cycle",
            "backed up cross sources, drafts and question history",
        ])
    }
}

impl Controller {
    fn smoke_materials(&self, fixture: &Path, reopen: bool) -> Result<Vec<&'static str>> {
        use crate::cards::Content;
        use crate::library_search::{Query, search};
        use crate::questions::QuestionDraft;
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let epub_fixture = fixture.with_extension("epub");
        let (pdf, epub) = if reopen {
            (
                crate::store::digest_file(fixture)?,
                crate::store::digest_file(&epub_fixture)?,
            )
        } else {
            (
                state.store.import_book(fixture)?,
                state.store.import_book(&epub_fixture)?,
            )
        };
        state.reload_books()?;
        if reopen {
            let questions = state.store.questions()?;
            let root = questions
                .iter()
                .find(|item| item.parent.is_none())
                .ok_or("question missing")?
                .id;
            state.show_card_question(self, root)?;
            let links = state.questions.as_ref().unwrap().rehearsal_materials();
            if links.len() != 3 {
                return Err("question did not restore all three reading links".into());
            }
            let stored = state
                .store
                .process_notes(&epub)?
                .pop()
                .ok_or("EPUB process note missing")?;
            state.open_reading_record(self, stored.id)?;
            if state.current.as_ref().unwrap().id != epub
                || state.epub_view.selected(1)?.quote != "经验发生在我们和世界的关系中"
                || state.store.process_note(stored.id)?.unwrap().body != "EPUB 手记留下另一条线索"
            {
                return Err(
                    "restored process note could not reach the correct EPUB selection".into(),
                );
            }
            return Ok(vec![
                "restored two process notes, an excerpt with exact source anchors, and all question backlinks",
            ]);
        }
        let question = state.store.create_question(None, "资料如何进入问题")?;
        state.store.question_draft(
            question,
            &QuestionDraft {
                title: "资料如何进入问题".into(),
                body: "尚未保存的研究线索".into(),
                reason: "".into(),
            },
        )?;
        let card = state.store.create_card(&Content {
            thought: "卡片里是自己的线索".into(),
            ..Content::default()
        })?;
        state.open_library_book(self, &pdf)?;
        state.editor.setString(&ns("笔记板只留一条可用的线索"));
        state.save_board()?;
        let document = state.document.clone().ok_or("missing PDF reader")?;
        let page = unsafe { document.pageAtIndex(0) }.ok_or("missing PDF page")?;
        let selection = unsafe { page.selectionForRange(NSRange::new(8, 16)) }
            .ok_or("missing exercise selection")?;
        unsafe { state.reader.setCurrentSelection(Some(&selection)) };
        let quote = state.selected_quote()?;
        let pdf_anchor = quote.anchor.clone();
        state.mark(MarkKind::Excerpt)?;
        let excerpt = state.rehearsal_excerpts()?.last().unwrap().id;
        let note =
            state
                .store
                .create_process_note(&pdf, quote.anchor, "扫描以外的一条 PDF 线索")?;
        state.open_reading_record(self, excerpt)?;
        crate::backlinks::Owner::Mark(excerpt).replace(&state.store,&[question])?;
        {
            let State{store,preview,..}=&mut *state;
            let preview=preview.as_mut().unwrap();
            refresh_reading_links(store,preview)?;
            assert!(preview.link_ids.contains(&question));
        }
        if state.store.reading_questions(excerpt)? != [question]
            || state.store.process_notes(&pdf)?.len() != 1
        {
            return Err(
                "citation did not link to the question or process note did not stay separate"
                    .into(),
            );
        }
        state.open_reading_record(self, note.id)?;
        crate::backlinks::Owner::Mark(note.id).replace(&state.store,&[question])?;
        let native = unsafe { state.reader.currentSelection().and_then(|s| s.string()) };
        if native.is_none_or(|text| text.to_string() != pdf_anchor.quote) {
            return Err("PDF note did not select the original words".into());
        }
        state.open_library_book(self, &epub)?;
        state.turn(1)?;
        let phrase = "经验发生在我们和世界的关系中";
        let chapter = state.epub_view.left.text.string().to_string();
        let range = epub_test_range(&chapter, phrase).ok_or("EPUB fixture quote missing")?;
        state.epub_view.left.text.setSelectedRange(range);
        let quote = state.selected_quote()?;
        let epub_note =
            state
                .store
                .create_process_note(&epub, quote.anchor, "EPUB 手记留下另一条线索")?;
        state.store.link_reading(epub_note.id, question)?;
        state.show_card_question(self, question)?;
        let materials = state.questions.as_ref().unwrap().rehearsal_materials();
        if ![excerpt, note.id, epub_note.id]
            .into_iter()
            .all(|id| materials.contains(&Material::Reading(id)))
        {
            return Err("question materials did not expose all reading records".into());
        }
        let path = state.root.clone();
        let finder = state.finder.get_or_insert_with(|| Finder::new(self));
        finder.destinations(&path, epub_note.id, phrase)?;
        let wait = Instant::now();
        while !finder.rehearsal_ready() {
            finder.poll(self);
            if wait.elapsed() > Duration::from_secs(5) {
                return Err("citation lookup timed out".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.012));
        }
        if !finder.references() || !finder.rehearsal_hits().iter().any(|hit| hit.target == FoundMaterial::Question(question)) {
            return Err("backlink finder did not show linked question".into());
        }
        finder.set_picking(false);
        finder.rehearse_filters(&path,self)?;
        finder.submit_text(&path, "线索")?;
        let start = Instant::now();
        while !finder.rehearsal_ready() {
            finder.poll(self);
            if start.elapsed() > Duration::from_secs(5) {
                return Err("local finder timed out".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.027));
        }
        let hits = finder.rehearsal_hits();
        if ![
            FoundMaterial::Board(pdf.clone()),
            FoundMaterial::Question(question),
            FoundMaterial::Card(card),
            FoundMaterial::Reading(note.id),
            FoundMaterial::Reading(epub_note.id),
        ]
        .iter()
        .all(|target| hits.iter().any(|hit| &hit.target == target))
        {
            return Err("global query missed a board, question draft, card or process note".into());
        }
        let position = hits
            .iter()
            .position(|hit| hit.target == FoundMaterial::Reading(epub_note.id))
            .unwrap();
        let (target, text) = finder
            .target(position as isize)
            .ok_or("search row lost its destination")?;
        state.open_found_material(self, target, &text)?;
        if state.epub_view.selected(1)?.quote != phrase
            || state.preview.as_ref().unwrap().id != epub_note.id
        {
            return Err("search did not return to the original EPUB words and note".into());
        }
        let keep = std::sync::atomic::AtomicBool::new(false);
        let excerpt_result = search(&path, &Query::new(&pdf_anchor.quote)?, &keep)?;
        if !excerpt_result
            .hits
            .iter()
            .any(|hit| hit.target == FoundMaterial::Reading(excerpt))
        {
            return Err("global search did not include saved excerpts".into());
        }
        let parent = path.parent().ok_or("missing test folder")?;
        let archive = parent.join("materials-backup");
        assert_eq!(backup::export(&path, &archive)?, 2);
        assert_eq!(
            backup::restore_new(&archive, &parent.join("materials-restored"))?,
            2
        );
        Ok(vec![
            "linked a PDF citation and separate PDF and EPUB process notes to the same question",
            "opened citation destinations asynchronously and switched back to library search",
            "found a phrase in a board, a card, a question draft and both process notes",
            "jumped from a finder row to the original EPUB text and opened the attached note",
            "verified exact PDF selection, excerpt search and backup integrity",
        ])
    }
}

impl Controller {
    fn smoke_articles(&self, fixture: &Path, reopen: bool) -> Result<Vec<&'static str>> {
        use crate::cards::Content;
        use crate::library_search::{Query, search};
        use crate::questions::QuestionDraft;
        let cell = self.ivars().state.get().ok_or("missing window")?;
        let mut state = cell.borrow_mut();
        let pdf = if reopen {
            crate::store::digest_file(fixture)?
        } else {
            state.store.import_book(fixture)?
        };
        state.reload_books()?;
        if reopen {
            let documents = state.store.article_headings()?;
            if documents.len() != 1 {
                return Err("missing restored article".into());
            }
            let id = documents[0].id;
            let rendered = state.store.article_markdown(id)?;
            if !rendered.starts_with("# 我们如何解释资料")
                || !rendered.contains("等待整理的最后一段")
                || !rendered.contains("[^wj-1]:")
            {
                return Err("restored article draft or export references changed".into());
            }
            state.show_articles(self, Some(id))?;
            let article = state.articles.as_ref().unwrap();
            let body = article.editor.string().to_string();
            let reference = epub_test_range(&body, "￼").ok_or("restored reference chip missing")?;
            let cite = board::citation_at(article.editor.storage(), reference.location)
                .ok_or("typed citation marker missing")?
                .0;
            if !matches!(cite.target, Some(FoundMaterial::Question(_))) {
                return Err("restored question citation became a different source type".into());
            }
            return Ok(vec![
                "restored the full article, a recently autosaved draft and typed links from a backup",
            ]);
        }
        let question = state.store.create_question(None, "这些材料怎样说明问题")?;
        state.store.question_draft(
            question,
            &QuestionDraft {
                title: "这些材料怎样说明问题".into(),
                body: "问题里留下另一份解读。".into(),
                reason: "".into(),
            },
        )?;
        let card = state.store.create_card(&Content {
            thought: "细读这一段，再判断它的上下文。".into(),
            source: "本地测试卡片".into(),
            ..Content::default()
        })?;
        state.open_library_book(self, &pdf)?;
        let doc = state.document.clone().ok_or("PDF missing")?;
        let page = unsafe { doc.pageAtIndex(0) }.ok_or("PDF page missing")?;
        let selection =
            unsafe { page.selectionForRange(NSRange::new(8, 16)) }.ok_or("PDF quote missing")?;
        let anchor = pdf::anchor(&doc, &selection)?;
        let mark = state
            .store
            .add_mark(&pdf, MarkKind::Excerpt, anchor.clone())?;
        state.show_articles(self, None)?;
        let id;
        {
            let State {
                articles, store, ..
            } = &mut *state;
            let article = articles.as_mut().unwrap();
            id = article.create(store)?;
            article
                .editor
                .setString(&ns(&"这是一段用来检查文稿滚动的中文长文。\n".repeat(160)));
            let scroll = article
                .editor
                .enclosingScrollView()
                .ok_or("missing article scroll view")?;
            article
                .window
                .contentView()
                .unwrap()
                .layoutSubtreeIfNeeded();
            let layout =
                unsafe { article.editor.layoutManager() }.ok_or("missing article text layout")?;
            let text_container = unsafe { article.editor.textContainer() }
                .ok_or("missing article text container")?;
            layout.ensureLayoutForTextContainer(&text_container);
            article
                .editor
                .scrollRangeToVisible(NSRange::new(article.editor.storage().length(), 0));
            assert!(article.editor.frame().size.height > scroll.contentSize().height);
            assert!(scroll.contentView().bounds().origin.y > 0.0);
            scroll.contentView().scrollToPoint(NSPoint::ZERO);
            article.rehearsal_title("我们如何解释资料");
            let first = "这一句🙂关联我的问题。";
            article
                .editor
                .setString(&ns(&format!("{first}\n第二段是自己的判断。")));
            let length = first.encode_utf16().count();
            article.editor.setSelectedRange(NSRange::new(0, length));
            let insertion = article.prepare_insert(store, false)?;
            article.insert(store, insertion, FoundMaterial::Question(question))?;
            unsafe {
                NSTextInputClient::insertText_replacementRange(
                    article.editor.as_super(),
                    &ns("随后写的正文"),
                    NSRange::new(NSNotFound as usize, 0),
                );
            }
            if board::citation_at(article.editor.storage(), length).is_none()
                || board::citation_at(article.editor.storage(), length + 1).is_some()
                || !article
                    .editor
                    .string()
                    .to_string()
                    .contains("￼随后写的正文")
            {
                return Err("link attributes leaked into newly typed body text".into());
            }
            let (link, _) = board::citation_at(article.editor.storage(), length)
                .ok_or("missing sentence link")?;
            assert_eq!(link.selected_text.as_deref(), Some(first));
            article.save_version(store)?;
            article.move_paragraph(store, true)?;
            if !article
                .editor
                .string()
                .to_string()
                .starts_with("第二段是自己的判断。\n这一句")
                || !article
                    .editor
                    .string()
                    .to_string()
                    .contains("￼随后写的正文")
            {
                return Err(
                    "moving an unterminated paragraph broke text, newlines or source markers"
                        .into(),
                );
            }
            article.save_version(store)?;
            article.save_version(store)?;
            let versions: usize = store.db.query_row(
                "SELECT count(*) FROM article_versions WHERE article_id=?1",
                [id],
                |r| r.get(0),
            )?;
            assert_eq!(versions, 2);
            let cursor = article.editor.storage().length();
            article.editor.setSelectedRange(NSRange::new(cursor, 0));
        }
        let State {
            articles, store, ..
        } = &mut *state;
        let pending = articles.as_mut().unwrap().prepare_insert(store, true)?;
        state.prepare_article_finder(self, pending)?;
        let profile = state.root.clone();
        state
            .finder
            .as_mut()
            .unwrap()
            .submit_text(&profile, "细读")?;
        let start = Instant::now();
        loop {
            let finder = state.finder.as_mut().unwrap();
            finder.poll(self);
            if finder.rehearsal_ready() {
                break;
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err("article source finder timed out".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.025));
        }
        let hit = state
            .finder
            .as_ref()
            .unwrap()
            .rehearsal_hits()
            .iter()
            .find(|hit| hit.target == FoundMaterial::Card(card))
            .ok_or("saving card was not available as source")?;
        let target = hit.target.clone();
        state.accept_article_material(pending, target)?;
        let State {
            articles, store, ..
        } = &mut *state;
        let article = articles.as_mut().unwrap();
        let position = article.editor.storage().length();
        article.editor.setSelectedRange(NSRange::new(position, 0));
        let stale = article.prepare_insert(store, true)?;
        unsafe {
            NSTextInputClient::insertText_replacementRange(
                article.editor.as_super(),
                &ns("我刚刚又加了文字。"),
                NSRange::new(NSNotFound as usize, 0),
            );
        }
        if article
            .insert(store, stale, FoundMaterial::Reading(mark.id))
            .is_ok()
        {
            return Err("a stale selection inserted a link in newly written material".into());
        }
        let pending = article.prepare_insert(store, true)?;
        article.insert(store, pending, FoundMaterial::Reading(mark.id))?;
        let md = store.article_markdown(id)?;
        if !md.contains("细读这一段，再判断它的上下文。")
            || !md.contains("第二段是自己的判断。\n这一句🙂关联我的问题。[^wj-1]随后写的正文")
            || !md.contains("本地测试卡片")
            || !md.contains(&anchor.quote)
            || md.contains('￼')
            || md
                .lines()
                .filter(|line| line.starts_with("[^wj-") && line.contains("]: "))
                .count()
                != 3
        {
            return Err("export did not retain authored order, quoted source text and three typed footnotes".into());
        }
        let window = article.window.clone();
        let output_parent = state.root.parent().ok_or("missing test path")?.to_owned();
        let destination = output_parent.join("article.md");
        crate::articles::write_export(&destination, &md)?;
        assert_eq!(std::fs::read_to_string(&destination)?, md);
        state.open_found_material(self, FoundMaterial::Reading(mark.id), "")?;
        if unsafe { state.reader.currentSelection().and_then(|s| s.string()) }
            .is_none_or(|text| text.to_string() != anchor.quote)
        {
            return Err("reading citation did not navigate to the exact PDF selection".into());
        }
        state.show_articles(self, Some(id))?;
        let article = state.articles.as_ref().unwrap();
        let end = article.editor.storage().length();
        article.editor.setSelectedRange(NSRange::new(end, 0));
        unsafe {
            NSTextInputClient::insertText_replacementRange(
                article.editor.as_super(),
                &ns("等待整理的最后一段"),
                NSRange::new(NSNotFound as usize, 0),
            );
        }
        drop(state);
        window.performClose(None);
        let state = cell.borrow();
        if !state
            .store
            .article_markdown(id)?
            .contains("等待整理的最后一段")
        {
            return Err("closing the article lost the last edit".into());
        }
        let keep = std::sync::atomic::AtomicBool::new(false);
        if !search(&state.root, &Query::new("等待整理")?, &keep)?
            .hits
            .iter()
            .any(|hit| hit.target == FoundMaterial::Article(id))
        {
            return Err("new article body could not be found by library search".into());
        }
        let archive = output_parent.join("articles-backup");
        assert_eq!(backup::export(&state.root, &archive)?, 1);
        assert_eq!(
            backup::restore_new(&archive, &output_parent.join("articles-restored"))?,
            1
        );
        Ok(vec![
            "linked a selected sentence and kept newly typed text outside the citation",
            "moved a paragraph with its attribution and inserted a card through the material finder",
            "rejected a stale insertion, returned to the exact PDF source, and exported Markdown footnotes",
            "included the autosaved manuscript in global search and a recoverable backup",
        ])
    }
}

impl Controller {
    fn smoke_shelf(&self, fixture: &Path, reopen: bool) -> Result<Vec<&'static str>> {
        use crate::library_search::{Query, search};
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let pdf = crate::store::digest_file(fixture)?;
        let epub = fixture.with_file_name("shelf.epub");
        if !reopen {
            let folder = state.store.create_book_folder("研究资料")?;
            state.store.rename_book_folder(folder, "阅读材料")?;
            if state.store.create_book_folder("阅读材料").is_ok() {
                return Err("duplicate folder was accepted".into());
            }
            state.store.import_book_in(fixture, Some(folder))?;
            let epub_id = state.store.import_book(&epub)?;
            if !state
                .store
                .books()?
                .iter()
                .any(|book| book.id == epub_id && book.author == "样书作者")
            {
                return Err("EPUB creator metadata was lost".into());
            }
            state.reload_books()?;
            state.open_library_book(self, &pdf)?;
            state.editor.setString(&ns("改书名以前记下的话"));
            state.save_board()?;
            state.go_to_page(2)?;
            state.persist_position()?;
            state.show_shelf(self)?;
            state
                .store
                .edit_book(&pdf, "研究札记", "西林", Some(folder))?;
            state.store.set_book_finished(&pdf, true)?;
            let temporary = state.store.create_book_folder("临时文件夹")?;
            state.store.move_book_to_folder(&pdf, Some(temporary))?;
            state.store.remove_book_folder(temporary)?;
            assert!(
                state
                    .store
                    .books()?
                    .iter()
                    .any(|book| book.id == pdf && book.folder.is_none() && book.finished)
            );
            state.store.move_book_to_folder(&pdf, Some(folder))?;
            state.store.import_book(fixture)?;
            state.reload_books()?;
            if state.board_book.stringValue().to_string() != "《研究札记》"
                || state.reader_page() != Some(2)
            {
                return Err("book metadata edit disturbed the active reader".into());
            }
        }
        if reopen {
            state.resume_reader(self)?;
            if state.current.as_ref().is_none_or(|current| current.id != pdf)
                || state.reader_page() != Some(2)
            {
                return Err("opening Reading did not resume the last PDF and page".into());
            }
        }
        let folder = state
            .store
            .book_folders()?
            .first()
            .ok_or("missing saved folder")?
            .id;
        state.show_shelf(self)?;
        let shelf = state.shelf.as_ref().ok_or("missing native bookshelf")?;
        shelf.choose_folder(folder, &state.books);
        if shelf.rehearse_filter(1, "", &state.books) != 0
            || shelf.rehearse_filter(2, "西林", &state.books) != 1
            || shelf.rehearse_selected_title().as_deref() != Some("研究札记")
        {
            return Err("native folder, author, or reading status filter did not match".into());
        }
        let report = search(
            &state.root,
            &Query::new("西林 阅读材料")?,
            &std::sync::atomic::AtomicBool::new(false),
        )?;
        if !report
            .hits
            .iter()
            .any(|hit| hit.target == FoundMaterial::Book(pdf.clone()))
            || state.store.board(&pdf)?.body.is_empty()
            || state.store.reading_position(&pdf)?.0 != 2
            || crate::store::digest_file(&state.store.pdf_path(&pdf)?)? != pdf
        {
            return Err("edited details or original book data did not survive".into());
        }
        if !reopen {
            let parent = state.root.parent().ok_or("missing test parent")?;
            let export = parent.join("shelf-backup");
            backup::export(&state.root, &export)?;
            let restored = parent.join("shelf-restored");
            backup::restore_new(&export, &restored)?;
            let store = Store::open(&restored)?;
            if !store.books()?.iter().any(|book| {
                book.id == pdf
                    && book.author == "西林"
                    && book.folder == Some(folder)
                    && book.finished
            }) {
                return Err("book metadata did not survive backup recovery".into());
            }
        }
        Ok(vec![
            "filtered native shelf by saved folder, author and completion while preserving the PDF and board",
        ])
    }

    fn smoke_crash_arm(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let id = state.store.import_book(fixture)?;
        state.reload_books()?;
        state.open_library_book(self, &id)?;
        state.editor.setString(&ns("意外退出前的笔记板草稿"));
        state.editor.didChangeText();
        let document = state.document.clone().ok_or("missing PDF reader")?;
        let page = unsafe { document.pageAtIndex(0) }.ok_or("missing PDF page")?;
        let selection =
            unsafe { page.selectionForRange(NSRange::new(8, 16)) }.ok_or("missing selection")?;
        unsafe { state.reader.setCurrentSelection(Some(&selection)) };
        state.write_process_note(self)?;
        state
            .process_editor
            .as_ref()
            .ok_or("missing process editor")?
            .rehearse_typing("意外退出前的过程笔记草稿");
        Ok(vec![
            "typed in two native editors and left the normal autosave timer running",
        ])
    }

    fn smoke_crash_reopen(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let id = crate::store::digest_file(fixture)?;
        state.open_library_book(self, &id)?;
        if state.editor.string().to_string() != "意外退出前的笔记板草稿" {
            return Err("board draft failed to reopen after SIGKILL".into());
        }
        let draft = state
            .store
            .process_draft()?
            .ok_or("missing interrupted process note")?;
        if draft.source != id
            || draft.body != "意外退出前的过程笔记草稿"
            || draft.anchor.page != 0
            || draft.anchor.quote.is_empty()
            || draft.mark_id.is_some()
            || !state.store.process_notes(&id)?.is_empty()
        {
            return Err("process note draft lost its body or exact source, or was posted before confirmation".into());
        }
        state.resume_process_note(self)?;
        let editor = state
            .process_editor
            .take()
            .ok_or("missing restored editor")?;
        let note = editor.commit(&mut state.store)?;
        editor.close(self);
        let mark = state
            .store
            .reading_mark(note)?
            .ok_or("missing committed source")?;
        if mark.anchor != draft.anchor
            || state.store.process_draft()?.is_some()
            || state
                .store
                .process_note(note)?
                .is_none_or(|note| note.body != draft.body)
        {
            return Err(
                "committing a recovered draft changed the source or left an extra draft".into(),
            );
        }
        let revised = NoteDraft {
            reason: "核对上下文".into(),
            mark_id: Some(note),
            body: "意外恢复后修改原有笔记".into(),
            ..draft
        };
        state.store.save_process_draft(&revised)?;
        if state.store.commit_process_draft(&revised)? != note
            || state.store.process_notes(&id)?.len() != 1
            || state.store.process_draft()?.is_some()
            || state
                .store
                .process_note(note)?
                .is_none_or(|note| note.body != revised.body)
        {
            return Err("resuming an edit duplicated the established note".into());
        }
        let historical: (String, String) = state.store.db.query_row(
            "SELECT body,reason FROM process_note_versions WHERE mark_id=?1",
            [note],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(historical.0, "意外退出前的过程笔记草稿");
        assert_eq!(historical.1, revised.reason);
        Ok(vec![
            "reopened two autosaved drafts after SIGKILL and committed the recovered source-linked note",
        ])
    }

    fn smoke_backup_arm(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let book = state.store.import_book(fixture)?;
        state.store.draft(&book, "正在备份时原库仍安全")?;
        let scan = state
            .store
            .import_book(&fixture.with_file_name("scan.pdf"))?;
        let target = state
            .root
            .parent()
            .ok_or("missing test parent")?
            .join("interrupted-backup");
        state.reload_books()?;
        state.open_library_book(self, &scan)?;
        state.update_scan(true)?;
        state.start_backup(self, target)?;
        Ok(vec![
            "started an isolated backup and OCR while the original library was usable",
        ])
    }

    fn smoke_recovery(&self, fixture: &Path, reopen: bool) -> Result<Vec<&'static str>> {
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let snapshot = "备份里的读书草稿";
        if reopen {
            let root = backup::profile_path(&state.root)?;
            let id = crate::store::digest_file(fixture)?;
            state.open_library_book(self, &id)?;
            if state.editor.string().to_string() != snapshot
                || state.store.article_headings()?.len() != 1
                || state.store.questions()?.len() != 1
                || state.reader_page() != Some(2)
                || root != state.root.canonicalize()?
            {
                return Err(
                    "the new profile did not independently reopen what was exported".into(),
                );
            }
            return Ok(vec![
                "opened the graphically restored directory as a separate library with its own reading position and notes",
            ]);
        }
        let id = state.store.import_book(fixture)?;
        let root = state.store.create_question(None, "原问题")?;
        let article = state.store.new_article()?;
        state
            .store
            .save_article(article, "恢复试验", "这里是备份中的文稿。")?;
        state.reload_books()?;
        state.open_library_book(self, &id)?;
        state.go_to_page(2)?;
        state.store.draft(&id, snapshot)?;
        let parent = state
            .root
            .parent()
            .ok_or("missing recovery rehearsal parent")?
            .to_owned();
        let archive = parent.join("recovery-backup");
        state.start_backup(self, archive.clone())?;
        let started = Instant::now();
        while state.backup_job.is_some() {
            state.poll_backup()?;
            if started.elapsed() > Duration::from_secs(7) {
                return Err("backup UI worker timed out".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.025));
        }
        if backup::profile_path(&archive).is_ok() {
            return Err(
                "opening an export as an editable library would modify the original backup".into(),
            );
        }
        state.store.draft(&id, "备份之后，新写在原库")?;
        state
            .store
            .save_article(article, "原库的新文稿标题", "继续写")?;
        let nested = state.root.join("in-place");
        if state
            .start_recovery(self, archive.clone(), nested.clone())
            .is_ok()
            || nested.exists()
        {
            return Err("recovery was allowed inside the active profile".into());
        }
        let destination = parent.join("graphically-restored");
        state.start_recovery(self, archive.clone(), destination.clone())?;
        let started = Instant::now();
        let view = state.recovery.as_mut().unwrap();
        while view.busy() {
            view.poll();
            if started.elapsed() > Duration::from_secs(7) {
                return Err("recovery UI worker timed out".into());
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.025));
        }
        if view.restored() != Some(destination.as_path())
            || !archive.join("wenjian-backup-v1.sha256").exists()
        {
            return Err(
                "verified recovery did not expose its separate folder or keep the source manifest"
                    .into(),
            );
        }
        let recovered = Store::open(&backup::profile_path(&destination)?)?;
        if recovered.board(&id)?.body != snapshot
            || recovered.article(article)?.title != "恢复试验"
            || recovered.question_revision(root, None)?.title != "原问题"
            || state.store.board(&id)?.body != "备份之后，新写在原库"
            || state.store.article(article)?.title != "原库的新文稿标题"
            || crate::store::digest_file(&recovered.pdf_path(&id)?)? != id
        {
            return Err(
                "restoring changed the live library or failed to recover the backup and source PDF"
                    .into(),
            );
        }
        Ok(vec![
            "exported a snapshot through the native backup worker",
            "refused to edit a backup in place or restore under the active data directory",
            "restored the old draft and manuscript into a separate verified library while preserving new live edits",
        ])
    }
}

impl Controller {
    fn smoke_scale(&self, fixture: &Path) -> Result<Vec<&'static str>> {
        use crate::library_search::{Query, search};
        let mut state = self
            .ivars()
            .state
            .get()
            .ok_or("missing window")?
            .borrow_mut();
        let pdf_id = state.store.import_book(fixture)?;
        let epub_id = state.store.import_book(&fixture.with_extension("epub"))?;
        let scan_id = state
            .store
            .import_book(&fixture.with_file_name("scan.pdf"))?;
        let public_epub = fixture.with_file_name("public.epub");
        let public_epub = public_epub
            .is_file()
            .then(|| state.store.import_book(&public_epub))
            .transpose()?;
        let tx = state.store.db.transaction()?;
        tx.execute(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i<23999)
             INSERT INTO marks(book_id,kind,page,start,length,quote,created_at)
             SELECT ?1,0,i%400,0,14,'Reading sample',i FROM n",
            [&pdf_id],
        )?;
        tx.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<5000)
             INSERT INTO cards(data,created_at,updated_at)
             SELECT json_object('kind','idea','quote','统一测试中的引用','source','样书',
                 'thought','独立卡片的阅读笔记 '|| i || '，用于模拟逐日积累。','tags',json_array('阅读')),i,i
             FROM n",
            [],
        )?;
        tx.commit()?;
        state.reload_books()?;
        let opened = Instant::now();
        state.open_library_book(self, &pdf_id)?;
        let pdf_ms = opened.elapsed().as_millis();
        let pages = unsafe {
            state
                .document
                .as_ref()
                .ok_or("large PDF did not open")?
                .pageCount()
        };
        if pages < 300 {
            return Err("scale PDF is shorter than expected".into());
        }
        let doc = state.document.clone().ok_or("large PDF missing")?;
        let page = unsafe { doc.pageAtIndex(0) }.ok_or("scale geometry page missing")?;
        let text = unsafe { page.string() }.ok_or("scale geometry text missing")?;
        let range = text.rangeOfString_options_range(
            &ns("Notes on interpretation"),
            NSStringCompareOptions::LiteralSearch,
            NSRange::new(0, text.length()),
        );
        let selection =
            unsafe { page.selectionForRange(range) }.ok_or("second highlight missing")?;
        state
            .store
            .add_mark(&pdf_id, MarkKind::Highlight, pdf::anchor(&doc, &selection)?)?;
        state.overlays.remove(&0);
        state.update_page()?;
        if state.store.marks(&pdf_id, 0)?.len() != 61
            || state
                .overlays
                .get(&0)
                .map(pdf::PageHighlights::rehearsal_counts)
                != Some((1, 2, 8))
        {
            return Err(
                "batched highlights did not retain both separate quads and all saved records"
                    .into(),
            );
        }
        let mut flips = Vec::new();
        for round in 0..52 {
            let stamp = Instant::now();
            state.go_to_page((round * 19) % pages)?;
            state.update_page()?;
            flips.push(stamp.elapsed().as_secs_f64() * 1000.0);
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.005));
        }
        let epub_started = Instant::now();
        state.open_library_book(self, &epub_id)?;
        let epub_ms = epub_started.elapsed().as_millis();
        let chapters = state
            .epub
            .as_ref()
            .ok_or("long EPUB did not open")?
            .book
            .chapters
            .len();
        if chapters < 60 {
            return Err("scale EPUB is shorter than expected".into());
        }
        for index in [9, 28, 59, chapters - 1] {
            state.load_epub_chapter(index, None)?;
        }
        state.open_library_book(self, &scan_id)?;
        let (scan_pages, scan_page) = {
            let doc = state.document.as_ref().ok_or("scan root missing")?;
            let scan_pages = unsafe { doc.pageCount() };
            (
                scan_pages,
                if scan_pages < 5 {
                    0
                } else {
                    (scan_pages / 4).max(3)
                },
            )
        };
        state.go_to_page(scan_page)?;
        state.update_page()?;
        let scan_page = state.reader_page().ok_or("scan page missing")?;
        state.update_scan(true)?;
        let force_scan_fallback = std::env::var_os("WENJIAN_SOAK_FORCE_SCAN_FALLBACK").is_some();
        if force_scan_fallback {
            let State { scan, store, .. } = &mut *state;
            scan.rehearse_vision_timeout(store, &scan_id, scan_page)?;
        }
        let scan_began = Instant::now();
        state.show_articles(self, None)?;
        let article_id = {
            let State {
                articles, store, ..
            } = &mut *state;
            articles.as_mut().unwrap().create(store)?
        };
        let line = "这是用于验证长文写作的测试段落。先读材料，再记录想法，转回来依然能看见来源。\n";
        let long_text = line.repeat(6200);
        let writing_length = long_text.chars().count();
        let editor = state.articles.as_ref().unwrap().editor.clone();
        let long_started = Instant::now();
        editor.setString(&ns(&long_text));
        editor.setSelectedRange(NSRange::new(editor.storage().length(), 0));
        editor.scrollRangeToVisible(NSRange::new(editor.storage().length(), 0));
        let long_open_ms = long_started.elapsed().as_millis();
        let mut keys = Vec::new();
        for index in 0..96 {
            let stamp = Instant::now();
            unsafe {
                NSTextInputClient::insertText_replacementRange(
                    editor.as_super(),
                    &ns("字"),
                    NSRange::new(NSNotFound as usize, 0),
                );
            }
            keys.push(stamp.elapsed().as_secs_f64() * 1000.0);
            if index % 8 == 0 {
                state.poll_pdf_scan()?;
                NSRunLoop::currentRunLoop()
                    .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.008));
            }
        }
        unsafe {
            NSTextInputClient::insertText_replacementRange(
                editor.as_super(),
                &ns("长文定稿锚点"),
                NSRange::new(NSNotFound as usize, 0),
            );
        }
        let save_began = Instant::now();
        state.flush_articles()?;
        let save_ms = save_began.elapsed().as_secs_f64() * 1000.0;
        let query = Query::new("长文定稿锚点")?;
        let stop = std::sync::atomic::AtomicBool::new(false);
        let search_began = Instant::now();
        let found = search(&state.root, &query, &stop)?;
        let search_ms = search_began.elapsed().as_millis();
        if !found
            .hits
            .iter()
            .any(|hit| hit.target == FoundMaterial::Article(article_id))
        {
            return Err("scale library query missed the end of a long article".into());
        }
        let scan_result = loop {
            if let Some(result) = state.store.cached_ocr(&scan_id, scan_page)? {
                break Some(result.usable());
            }
            if scan_began.elapsed() >= Duration::from_secs(30) || !state.scan.busy() {
                break None;
            }
            state.poll_pdf_scan()?;
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.060));
        };
        let scan_ms = scan_began.elapsed().as_millis();
        if (force_scan_fallback || scan_pages == 2) && scan_result != Some(true) {
            return Err("a running OCR job did not cache the scan after switching to writing".into());
        }
        if state.scan.busy() {
            return Err("started a new page while the reader was hidden".into());
        }
        let mut finder_times = Vec::new();
        {
            let path = state.root.clone();
            let finder = state.finder.get_or_insert_with(|| Finder::new(self));
            for term in ["Reading sample", "定稿", "长文定稿锚点"] {
                let start = Instant::now();
                finder.submit_text(&path, term)?;
                while !finder.rehearsal_ready() {
                    finder.poll(self);
                    if start.elapsed() > Duration::from_secs(15) {
                        return Err("timed out finding large library material".into());
                    }
                    if !finder.rehearsal_ready() {
                        NSRunLoop::currentRunLoop()
                            .runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.005));
                    }
                }
                finder_times.push(start.elapsed().as_millis());
                if finder.rehearsal_hits().is_empty() {
                    return Err("finder failed to show large library matches".into());
                }
                if term == "Reading sample" {
                    if finder.result_count() < 24000 || finder.rehearsal_hits().len()!=60 || finder.rehearsal_page() != (0, false, true) {
                        return Err("finder truncated a large hit list".into());
                    }
                    let first=finder.target(0);
                    let turn=|finder:&mut Finder,dir|->Result<()>{
                        finder.display(self,dir);
                        while !finder.rehearsal_ready(){
                            if start.elapsed()>Duration::from_secs(18){return Err("finder page timed out".into());}
                            finder.poll(self);
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Ok(())
                    };
                    turn(finder,1)?;
                    if finder.rehearsal_page() != (1, true, true) || finder.target(0).is_none() || finder.target(0)==first {
                        return Err("finder did not open the second page".into());
                    }
                    turn(finder,-1)?;
                    if finder.rehearsal_page() != (0, false, true) || finder.target(0)!=first {
                        return Err("finder failed to return to the first page".into());
                    }
                }
            }
        }
        let soak = std::env::var("WENJIAN_SOAK_SECONDS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0)
            .min(14_400);
        let mut cycles = 0;
        let mut steady_memory = Vec::new();
        let mut reused_pdf = None;
        let soak_started = Instant::now();
        while soak_started.elapsed() < Duration::from_secs(soak) {
            objc2::rc::autoreleasepool(|_| -> Result<()> {
                state.open_library_book(self, &pdf_id)?;
                let document = state.document.as_ref().ok_or("PDF missing during soak")?;
                let identity = Retained::as_ptr(document) as usize;
                if reused_pdf
                    .replace(identity)
                    .is_some_and(|first| first != identity)
                {
                    return Err(
                        "switching back to the same PDF recreated its native document".into(),
                    );
                }
                state.go_to_page((cycles * 23) % pages)?;
                state.update_page()?;
                state.open_library_book(self, &epub_id)?;
                state.load_epub_chapter((cycles * 7 + 1) % chapters, None)?;
                state.poll_epub_pages();
                state.show_articles(self, Some(article_id))?;
                let article = state
                    .articles
                    .as_ref()
                    .ok_or("article window missing during soak")?;
                if !article.editor.string().to_string().contains("长文定稿锚点") {
                    return Err("changing workspaces during the soak lost the saved draft".into());
                }
                let end = article.editor.storage().length();
                article.editor.setSelectedRange(NSRange::new(end, 0));
                unsafe {
                    NSTextInputClient::insertText_replacementRange(
                        article.editor.as_super(),
                        &ns("续"),
                        NSRange::new(NSNotFound as usize, 0),
                    );
                }
                state.flush_articles()?;
                Ok(())
            })?;
            cycles += 1;
            if let Some(resident) = rehearsal_resident_mib() {
                steady_memory.push(resident);
            }
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.525));
        }
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        let memory = (unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0)
            .then_some(usage.ru_maxrss as f64 / 1048576.0);
        let p95 = |values: &mut Vec<f64>| {
            values.sort_by(f64::total_cmp);
            values[(values.len() as f64 * 0.95).ceil() as usize - 1]
        };
        eprintln!(
            "{}",
            serde_json::json!({
                "pdf_pages": pages, "epub_chapters": chapters, "scan_pages": scan_pages, "scan_sample_page": scan_page + 1,
                "synthetic_highlights": 24000, "synthetic_cards": 5000, "writing_chars": writing_length,
                "open_pdf_ms": pdf_ms, "open_epub_ms": epub_ms, "set_long_text_ms": long_open_ms,
                "page_turn_p95_ms": p95(&mut flips), "typing_p95_ms": p95(&mut keys),
                "article_save_ms": save_ms, "global_search_ms": search_ms, "finder_ms": finder_times,
                "scan_produced_text": scan_result, "scan_elapsed_ms": scan_ms,
                "forced_ocr_fallback": force_scan_fallback,
                "app_peak_memory_mib": memory,
                "soak_seconds": soak, "soak_cycles": cycles,
                "soak_resident_mib_every_30_cycles": steady_memory.iter().step_by(30).copied().collect::<Vec<_>>(),
                "soak_resident_first_mib": steady_memory.first(), "soak_resident_last_mib": steady_memory.last(),
                "soak_resident_max_mib": steady_memory.iter().copied().reduce(f64::max),
            })
        );
        let mut checks = vec![
            "read a 400-page PDF with dense highlights and a 100-chapter EPUB",
            "paged through 24000 matches, then found a Chinese term and an exact anchor via Finder",
            "rendered duplicate and separate stored highlights without covering the intervening PDF text",
            "typed into a long manuscript, saved it, and found its last edit in a larger local library",
        ];
        if scan_result == Some(true) {
            checks.push(
                "received a usable OCR text layer from the scanned PDF while writing and searching",
            );
        }
        if cycles > 0 {
            checks.push("repeatedly switched workspaces, turned pages and saved drafts for the configured soak duration");
        }
        if let Some(id) = public_epub {
            state.open_library_book(self, &id)?;
            let chapter = state
                .epub
                .as_ref()
                .ok_or("public EPUB not open")?
                .book
                .chapters
                .iter()
                .enumerate()
                .find(|(_, chapter)| chapter.title.trim().eq_ignore_ascii_case("I"))
                .map_or(3, |(index, _)| index);
            state.load_epub_chapter(chapter, None)?;
            let text = state.epub_view.left.text.string().to_string();
            let words: String = text
                .lines()
                .find(|line| line.chars().count() > 70)
                .ok_or("public EPUB chapter lacks prose")?
                .chars()
                .take(45)
                .collect();
            let range = epub_test_range(&text, &words).ok_or("public EPUB missing selection")?;
            state.epub_view.left.text.setSelectedRange(range);
            let anchor = state.epub_view.selected(chapter)?;
            state.mark(MarkKind::Highlight)?;
            state.turn(1)?;
            state.turn(-1)?;
            if !state.epub_view.rehearsal_highlight_visible(&anchor) {
                return Err(
                    "saved public EPUB highlight was not redrawn after turning chapters".into(),
                );
            }
            state.open_library_book(self, &pdf_id)?;
            state.open_library_book(self, &id)?;
            if !state.epub_view.rehearsal_highlight_visible(&anchor)
                || state.store.marks(&id, chapter)?.len() != 1
            {
                return Err(
                    "saved public EPUB highlight did not survive reopening the book".into(),
                );
            }
            state.epub_view.reveal(&anchor)?;
            if state.epub_view.selected(chapter)? != anchor {
                return Err("public EPUB highlight reopened at a different quote".into());
            }
            checks.push("opened a publicly distributed EPUB and restored an exact highlight after turning chapters and reopening");
        }
        Ok(checks)
    }
}

fn rehearsal_resident_mib() -> Option<f64> {
    let mut usage: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&usage) as libc::c_int;
    let bytes = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTASKINFO,
            0,
            (&mut usage as *mut libc::proc_taskinfo).cast(),
            size,
        )
    };
    (bytes == size).then_some(usage.pti_resident_size as f64 / 1048576.0)
}

fn epub_test_range(text: &str, quote: &str) -> Option<NSRange> {
    let index = text.find(quote)?;
    Some(NSRange::new(
        text[..index].encode_utf16().count(),
        quote.encode_utf16().count(),
    ))
}

impl Controller {
    fn run_library_lookup(&self){
            self.with_state(|s| {
                s.collect_flags(self);
                let result = s.flush_draft().and_then(|()| s.flush_question_draft())
                    .and_then(|()| s.flush_cards(self)).and_then(|()| s.flush_articles());
                if let Some(finder) = &mut s.finder {
                    if let Err(error) = result.and_then(|()| finder.submit(&s.root)) {
                        finder.message(&error.to_string());
                    }
                }
                Ok(())
            });
    }
}
