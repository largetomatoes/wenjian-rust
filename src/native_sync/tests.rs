use super::*;
use crate::store::{Anchor, MarkKind, Store};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

fn run(client: &Dav, root: &Path, action: Action) -> Result<Report> {
    super::run(client, root, action, None)
}

#[test]
fn revision_graph_keeps_all_branches_and_rejects_incomplete_history() {
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let c = "c".repeat(64);
    let root = format!("{a}.root.json");
    let left = format!("{b}.{a}.json");
    let right = format!("{c}.{a}.json");
    assert_eq!(heads(vec![root.clone(), left.clone()]).unwrap()[0].id, b);
    let fork = heads(vec![root.clone(), left.clone(), right]).unwrap();
    assert_eq!(
        fork.iter().map(|head| &head.id).collect::<Vec<_>>(),
        [&b, &c]
    );
    assert!(heads(vec![left]).is_err());
    assert!(heads(vec![root, format!("{b}.{c}.json"), format!("{c}.{b}.json")]).is_err());
}

struct Fixture(Child);

impl Fixture {
    fn start(root: &Path) -> (Self, String) {
        let mut fixture = Self(
            Command::new("python3")
                .args(["-u", "-c", include_str!("../../tests/nutstore_fixture.py")])
                .arg(root)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut port = String::new();
        BufReader::new(fixture.0.stdout.take().unwrap())
            .read_line(&mut port)
            .unwrap();
        let port: u16 = port.trim().parse().expect("fixture did not start");
        (fixture, format!("http://127.0.0.1:{port}/dav/"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires a loopback listener and curl"]
fn webdav_round_trip_retains_local_drafts_and_remote_history() {
    let scratch = Scratch::create().unwrap();
    let fixture_root = scratch.0.join("server");
    fs::create_dir(&fixture_root).unwrap();
    let (_fixture, base) = Fixture::start(&fixture_root);
    let account = "reader@example.invalid";
    let client = Dav::connect(&base, format!(" {account} "), " fixture-password\n".into()).unwrap();
    let wrong_client = Dav::connect(&base, account.into(), "wrong".into()).unwrap();
    let a = scratch.0.join("mac-a");
    let b = scratch.0.join("mac-b");
    let c = scratch.0.join("mac-c");
    let mut store_a = Store::open(&a).unwrap();
    let files = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let book = store_a.import_book(&files.join("reading.pdf")).unwrap();
    let epub = store_a.import_book(&files.join("reading.epub")).unwrap();
    store_a.save_board(&book, "第一版笔记板").unwrap();
    store_a.save_board(&book, "第二版笔记板").unwrap();
    let initial = "甲设备的中文草稿";
    store_a.draft(&book, initial).unwrap();
    let anchor = Anchor {
        page: 0,
        start: 0,
        len: 6,
        quote: "Page 1".into(),
        rects: Vec::new(),
    };
    store_a
        .add_mark(&book, MarkKind::Highlight, anchor.clone())
        .unwrap();
    let note = store_a
        .create_process_note(&book, anchor, "页边批注")
        .unwrap();
    let question = store_a.create_question(None, "从哪里开始？").unwrap();
    assert!(store_a.link_reading(note.id, question).unwrap());

    let revisions = fixture_root.join("WenjianRust-v1/revisions");
    let objects = fixture_root.join("WenjianRust-v1/objects");
    let check = run(&wrong_client, &a, Action::Check)
        .err()
        .unwrap()
        .to_string();
    assert!(check.contains("账号验证未通过（HTTP 401）"), "{check}");
    let denied = fixture_root.join("deny-directory");
    fs::write(&denied, b"").unwrap();
    let check = run(&client, &a, Action::Check).err().unwrap().to_string();
    assert!(check.contains("账号已通过验证"), "{check}");
    assert!(
        check.contains("云端目录检查失败") && check.contains("HTTP 401"),
        "{check}"
    );
    fs::remove_file(denied).unwrap();
    let unrelated = fixture_root.join("html-response");
    fs::write(&unrelated, b"").unwrap();
    let check = run(&client, &a, Action::Check).err().unwrap().to_string();
    assert!(check.contains("没有返回有效的 WebDAV 响应"), "{check}");
    fs::remove_file(unrelated).unwrap();
    assert!(
        run(&client, &a, Action::Check)
            .unwrap()
            .message
            .contains("尚未")
    );
    assert!(!revisions.exists());

    let missing_conflict = fixture_root.join("missing-is-conflict");
    fs::write(&missing_conflict, b"").unwrap();
    assert!(
        run(&client, &a, Action::Check)
            .unwrap()
            .message
            .contains("尚未")
    );
    assert!(!revisions.parent().unwrap().exists());
    fs::remove_file(&missing_conflict).unwrap();

    let revision_conflict = fixture_root.join("conflict-revisions");
    fs::create_dir(revisions.parent().unwrap()).unwrap();
    fs::write(&revision_conflict, b"").unwrap();
    assert!(
        run(&client, &a, Action::Check)
            .unwrap()
            .message
            .contains("尚未")
    );
    assert!(!revisions.exists());
    fs::remove_dir(revisions.parent().unwrap()).unwrap();
    fs::remove_file(&revision_conflict).unwrap();

    let fault = fixture_root.join("fail-next-write");
    fs::write(&fault, b"").unwrap();
    let failed = run(&client, &a, Action::Push).err().unwrap().to_string();
    assert!(failed.contains("503"), "{failed}");
    assert_eq!(store_a.default_board(&book).unwrap().body, initial);
    assert_eq!(fs::read_dir(&revisions).unwrap().count(), 0);
    assert_eq!(last_synced(&a, account).unwrap(), None);

    run(&client, &a, Action::Push).unwrap();
    assert_eq!(fs::read_dir(&revisions).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&objects).unwrap().count(), 3);
    fs::write(&revision_conflict, b"").unwrap();
    #[cfg(target_os = "macos")]
    {
        // Fail every revisions request. After restart only automatic
        // uploads of the verified, unchanged snapshot may skip that request.
        let scratch = Scratch::create().unwrap();
        let auto = || push(&client, &a, &scratch.0, &scratch.0.join("response"), true);
        let skipped = auto().unwrap();
        assert!(!skipped.uploaded && skipped.message.contains("未访问云端"));
        let key = fingerprint_key(account);
        let (_, digest): (String, String) = crate::local_ui::load(&a, &key).unwrap();
        crate::local_ui::save(&a, &key, &("x".repeat(64), digest)).unwrap();
        let other = Scratch::create().unwrap();
        assert!(
            push(&client, &a, &other.0, &other.0.join("response"), true)
                .err()
                .unwrap()
                .to_string()
                .contains("409")
        );
    }
    let conflict = run(&client, &a, Action::Push).err().unwrap().to_string();
    assert!(
        conflict.contains("版本目录存在访问冲突（HTTP 409）"),
        "{conflict}"
    );
    assert_eq!(fs::read_dir(&revisions).unwrap().count(), 1);
    fs::remove_file(&revision_conflict).unwrap();
    assert!(
        run(&client, &a, Action::Push)
            .unwrap()
            .message
            .contains("一致")
    );
    assert_eq!(fs::read_dir(&revisions).unwrap().count(), 1);

    assert_eq!(
        run(&client, &a, Action::Pull(b.clone()))
            .unwrap()
            .downloaded,
        Some(b.clone())
    );
    let store_b = Store::open(&b).unwrap();
    let draft = store_b.default_board(&book).unwrap();
    assert!(draft.is_draft);
    assert_eq!(draft.body, initial);
    assert_eq!(store_b.marks(&book, 0).unwrap()[0].anchor.quote, "Page 1");
    assert_eq!(
        store_b.process_note(note.id).unwrap().unwrap().body,
        "页边批注"
    );
    assert_eq!(store_b.reading_questions(note.id).unwrap(), [question]);
    assert_eq!(
        digest_file(&b.join(format!("library/{book}.pdf"))).unwrap(),
        book
    );
    assert_eq!(
        digest_file(&b.join(format!("library/{epub}.epub"))).unwrap(),
        epub
    );
    let db = rusqlite::Connection::open(b.join(DATABASE)).unwrap();
    let earlier: String = db
        .query_row("SELECT body FROM board_versions", [], |row| row.get(0))
        .unwrap();
    assert_eq!(earlier, "第一版笔记板");
    assert!(run(&client, &a, Action::Pull(b.clone())).is_err());

    store_a.draft(&book, "甲设备更新").unwrap();
    run(&client, &a, Action::Push).unwrap();
    assert_eq!(fs::read_dir(&revisions).unwrap().count(), 2);
    assert_eq!(fs::read_dir(&objects).unwrap().count(), 4);
    store_b.draft(&book, "乙设备不同的更新").unwrap();
    let conflict = run(&client, &b, Action::Push).err().unwrap().to_string();
    assert!(conflict.contains("云端已有其他版本"), "{conflict}");
    assert_eq!(
        store_b.default_board(&book).unwrap().body,
        "乙设备不同的更新"
    );
    assert_eq!(fs::read_dir(&revisions).unwrap().count(), 2);
    run(&client, &b, Action::Pull(c.clone())).unwrap();
    assert_eq!(
        Store::open(&c).unwrap().default_board(&book).unwrap().body,
        "甲设备更新"
    );

    let corrupted = scratch.0.join("corrupted-copy");
    let object = objects.join(book);
    let mut changed = fs::read(&object).unwrap();
    changed[0] ^= 1;
    fs::write(&object, &changed).unwrap();
    assert!(run(&client, &b, Action::Pull(corrupted.clone())).is_err());
    assert!(!corrupted.exists());

    let old_parent = last_synced(&b, account).unwrap();
    let listing = scratch.0.join("listing");
    let old_head = head(&client, &listing).unwrap().unwrap();
    let mut fork = load(&client, &old_head, &listing).unwrap();
    fork.parent = old_parent;
    fork.snapshot.database.hash = "d".repeat(64);
    let fork_bytes = serde_json::to_vec(&fork).unwrap();
    let fork_revision = Revision {
        id: format!("{:x}", Sha256::digest(&fork_bytes)),
        parent: fork.parent,
    };
    fs::write(
        fixture_root
            .join("WenjianRust-v1")
            .join(fork_revision.key()),
        fork_bytes,
    )
    .unwrap();
    assert!(run(&client,&b,Action::Check).unwrap().message.contains("并行版本"));
    let fork_error = run(&client, &b, Action::Push).err().unwrap().to_string();
    assert!(fork_error.contains("多个并行"), "{fork_error}");
    #[cfg(target_os = "macos")]
    {
        let versions = run(&client, &b, Action::Review).unwrap().versions.unwrap();
        assert_eq!(versions.len(), 2);
        assert!(
            versions
                .iter()
                .any(|version| version.id == old_head.id && version.books == 2)
        );
        let reviewed = scratch.0.join("reviewed-cloud-copy");
        changed[0] ^= 1;
        fs::write(object, changed).unwrap();
        assert_eq!(
            run(
                &client,
                &b,
                Action::PullVersion(reviewed.clone(), old_head.id)
            )
            .unwrap()
            .downloaded,
            Some(reviewed.clone())
        );
        assert_eq!(
            Store::open(&reviewed)
                .unwrap()
                .default_board(&digest_file(&files.join("reading.pdf")).unwrap())
                .unwrap()
                .body,
            "甲设备更新"
        );
        assert!(!versions.iter().any(|version| version.matches_local_base));
    }
    assert_eq!(fs::read_dir(&revisions).unwrap().count(), 3);
}
