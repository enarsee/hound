//! Refresh of sources that are not append-only files: the adapter gives each a
//! stamp, and a session is reparsed in full whenever a stamp moves.

use std::cell::{Cell, RefCell};
use std::io;
use std::path::PathBuf;

use hound_core::adapters::{Adapter, RootUnavailable};
use hound_core::index::Index;
use hound_core::model::{Harness, Message, Parsed, Role, SessionFiles, SessionKey, SourceFile};

const ID: &str = "ses_stamped1";

/// One opencode-like session whose messages live in memory.
struct StampAdapter {
    stamp: Cell<u64>,
    texts: RefCell<Vec<&'static str>>,
    parses: Cell<usize>,
}

impl StampAdapter {
    fn new(stamp: u64, texts: &[&'static str]) -> Self {
        StampAdapter {
            stamp: Cell::new(stamp),
            texts: RefCell::new(texts.to_vec()),
            parses: Cell::new(0),
        }
    }
}

impl Adapter for &StampAdapter {
    fn harness(&self) -> Harness {
        Harness::Opencode
    }

    fn try_discover(&self) -> Result<Vec<SessionFiles>, RootUnavailable> {
        Ok(vec![SessionFiles {
            key: key(),
            files: vec![SourceFile {
                path: PathBuf::from(format!("/nowhere/opencode.db#{ID}")),
                subagent: false,
                stamp: Some(self.stamp.get()),
            }],
        }])
    }

    fn parse(&self, _file: &SourceFile, from_offset: u64) -> io::Result<Parsed> {
        assert_eq!(from_offset, 0, "stamped sources are always parsed in full");
        self.parses.set(self.parses.get() + 1);
        let texts = self.texts.borrow();
        let mut parsed = Parsed {
            new_offset: texts.iter().map(|t| t.len() as u64).sum(),
            title: Some("Stamped".to_string()),
            cwds: vec!["/home/u/p".to_string()],
            first_ts: Some(1_700_000_000),
            last_ts: Some(1_700_000_100),
            ..Parsed::default()
        };
        for (i, t) in texts.iter().enumerate() {
            parsed.messages.push(Message {
                role: if i == 0 { Role::User } else { Role::Assistant },
                text: t.to_string(),
                subagent: false,
                ts: Some(1_700_000_000 + i as i64),
            });
        }
        Ok(parsed)
    }

    fn resume_args(&self, id: &str) -> Vec<String> {
        vec!["--session".to_string(), id.to_string()]
    }
}

fn key() -> SessionKey {
    SessionKey {
        harness: Harness::Opencode,
        id: ID.to_string(),
    }
}

fn refresh(ix: &Index, a: &'static StampAdapter) -> hound_core::index::RefreshStats {
    let ad: Vec<Box<dyn Adapter>> = vec![Box::new(a)];
    ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap()
}

fn leak(a: StampAdapter) -> &'static StampAdapter {
    Box::leak(Box::new(a))
}

#[test]
fn stamped_source_is_indexed() {
    let dir = tempfile::tempdir().unwrap();
    let ix = Index::open(dir.path()).unwrap();
    let a = leak(StampAdapter::new(10, &["fix the alert", "done"]));

    let st = refresh(&ix, a);

    assert_eq!(st.added, 1);
    let doc = ix.session(&key()).unwrap().unwrap();
    assert_eq!(doc.title, "Stamped");
    assert_eq!(doc.updated_at, 1_700_000_100);
    assert_eq!(
        doc.files[0].size,
        ("fix the alert".len() + "done".len()) as u64
    );
    let texts: Vec<String> = ix
        .messages(&key())
        .unwrap()
        .into_iter()
        .map(|m| m.text)
        .collect();
    assert_eq!(texts, ["fix the alert", "done"]);
}

#[test]
fn unchanged_stamp_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let ix = Index::open(dir.path()).unwrap();
    let a = leak(StampAdapter::new(10, &["fix the alert"]));
    refresh(&ix, a);

    let st = refresh(&ix, a);

    assert_eq!((st.unchanged, st.updated), (1, 0));
    assert_eq!(a.parses.get(), 1);
}

#[test]
fn changed_stamp_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let ix = Index::open(dir.path()).unwrap();
    let a = leak(StampAdapter::new(10, &["fix the alert"]));
    refresh(&ix, a);
    a.stamp.set(11);
    a.texts.borrow_mut().push("fixed it");

    let st = refresh(&ix, a);

    assert_eq!((st.updated, st.full_reindex), (1, 1));
    let texts: Vec<String> = ix
        .messages(&key())
        .unwrap()
        .into_iter()
        .map(|m| m.text)
        .collect();
    assert_eq!(texts, ["fix the alert", "fixed it"]);
}
