//! One cancellable read-only connection per active shelf search.
use crate::store::{Result, Store};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
const SQL:&str = "SELECT r.book_id FROM reading_boards r WHERE r.plugin_archived_at IS NULL
                   AND (instr(lower(r.title),?1)>0 OR instr(lower(COALESCE(r.draft,r.body)),?1)>0)
                 UNION SELECT m.book_id FROM marks m LEFT JOIN process_note_at_mark p ON p.mark_id=m.id
                   LEFT JOIN zotero_annotations z ON z.mark_id=m.id WHERE m.plugin_archived_at IS NULL
                   AND (instr(lower(m.quote),?1)>0 OR instr(lower(p.body),?1)>0 OR instr(lower(z.comment),?1)>0)
                 UNION SELECT b.id FROM books b LEFT JOIN boards n ON b.id=n.book_id LEFT JOIN drafts d ON b.id=d.book_id
                   WHERE b.plugin_archived_at IS NULL AND (instr(lower(b.reading_note_title),?1)>0 OR instr(lower(COALESCE(d.body,n.body)),?1)>0)
                 UNION SELECT t.book_id FROM reading_note_topics t WHERE instr(lower(t.topic),?1)>0 AND (t.board_id=0 OR
                 EXISTS (SELECT 1 FROM reading_boards r WHERE r.id=t.board_id AND r.plugin_archived_at IS NULL))";

#[derive(Default)]
struct Abort {
    cancelled: AtomicBool,
    handle: Mutex<Option<rusqlite::InterruptHandle>>,
}

impl Abort {
    fn find(&self, root: &Path, text: &str) -> Result<Vec<String>> {
        let store = Store::open_existing_read_only(root)?;
        *self.handle.lock().map_err(|_| "书架查找已停止")? = Some(store.db.get_interrupt_handle());
        if self.cancelled.load(Ordering::Acquire) {
            return Ok(vec![]);
        }
        let mut statement = store.db.prepare(SQL)?;
        let mut matches = Vec::new();
        let mut rows = statement.query([text])?;
        while let Some(row) = rows.next()? {
            if self.cancelled.load(Ordering::Acquire) {
                return Ok(vec![]);
            }
            matches.push(row.get(0)?);
        }
        Ok(matches)
    }
}

pub(super) struct Job {
    pub(super) text: String,
    abort: Arc<Abort>,
    receiver: mpsc::Receiver<Result<Vec<String>>>,
}
impl Job {
    pub(super) fn start(root: &Path, text: String) -> Result<Self> {
        let root = root.to_owned();
        let abort = Arc::new(Abort::default());
        let worker = abort.clone();
        let query = text.clone();
        let (send, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("wenjian-shelf-filter".into())
            .spawn(move || {
                let _ = send.send(worker.find(&root, &query));
            })?;
        Ok(Self {
            text,
            abort,
            receiver,
        })
    }
    pub(super) fn poll(&self) -> Option<Result<Vec<String>>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("书架查找已中断，请重试。".into())),
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.abort.cancelled.store(true, Ordering::Release);
        if let Ok(h) = self.abort.handle.lock()
            && let Some(handle) = h.as_ref()
        {
            handle.interrupt();
        }
    }
}
#[test]
fn finds_unsaved_board_without_mutating_or_reusing_stale_results() -> Result<()> {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let store = Store::open(&root)?;
    let id = store.import_book(Path::new("tests/fixtures/reading.pdf"))?;
    store.draft(&id, "未完成的书架查找样本")?;
    let count = store.db.total_changes();
    drop(Job::start(&root, "上一条搜索".into())?);
    let job = Job::start(&root, "书架查找".into())?;
    assert_eq!(
        job.receiver
            .recv_timeout(std::time::Duration::from_secs(4))??,
        vec![id]
    );
    assert_eq!(store.db.total_changes(), count);
    drop(job);
    drop(store);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
