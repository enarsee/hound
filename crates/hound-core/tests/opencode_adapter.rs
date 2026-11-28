//! opencode keeps every session in one SQLite database. These tests build a
//! database with the tables and columns hound reads (as opencode 1.19 writes
//! them; invented content).

use std::path::{Path, PathBuf};

use hound_core::adapters::Adapter;
use hound_core::adapters::opencode::OpencodeAdapter;
use hound_core::index::Index;
use hound_core::model::{Harness, Role, SessionKey};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

const ROOT: &str = "ses_root0001";
const CHILD: &str = "ses_child001";
const GRAND: &str = "ses_grand001";
const OTHER: &str = "ses_other001";
/// 2026-11-01T10:00:00Z in milliseconds.
const T0: i64 = 1_793_527_200_000;

fn create(db: &Path) -> Connection {
    let c = Connection::open(db).unwrap();
    c.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE session (id text PRIMARY KEY, project_id text NOT NULL, parent_id text,
           slug text NOT NULL, directory text NOT NULL, title text NOT NULL, version text NOT NULL,
           time_created integer NOT NULL, time_updated integer NOT NULL, time_archived integer);
         CREATE TABLE message (id text PRIMARY KEY, session_id text NOT NULL,
           time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);
         CREATE TABLE part (id text PRIMARY KEY, message_id text NOT NULL, session_id text NOT NULL,
           time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);",
    )
    .unwrap();
    c
}

fn session(c: &Connection, id: &str, parent: Option<&str>, title: &str, t: i64) {
    c.execute(
        "INSERT INTO session (id, project_id, parent_id, slug, directory, title, version,
           time_created, time_updated) VALUES (?1, 'global', ?2, 'calm-engine', '/home/u/p', ?3, '1.19.6', ?4, ?4)",
        params![id, parent, title, t],
    )
    .unwrap();
}

fn message(c: &Connection, sid: &str, mid: &str, role: &str, t: i64) {
    let data = json!({"role": role, "time": {"created": t}}).to_string();
    c.execute(
        "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES (?1, ?2, ?3, ?3, ?4)",
        params![mid, sid, t, data],
    )
    .unwrap();
}

fn part(c: &Connection, sid: &str, mid: &str, pid: &str, t: i64, data: Value) {
    c.execute(
        "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES (?1, ?2, ?3, ?4, ?4, ?5)",
        params![pid, mid, sid, t, data.to_string()],
    )
    .unwrap();
}

/// ROOT (with a child and a grandchild) and OTHER.
fn fixture(db: &Path) -> Connection {
    let c = create(db);
    session(&c, ROOT, None, "Fix the depot alert", T0);
    message(&c, ROOT, "msg_r1", "user", T0);
    part(
        &c,
        ROOT,
        "msg_r1",
        "prt_r1",
        T0,
        json!({"type": "text", "text": "fix the depot alert"}),
    );
    part(
        &c,
        ROOT,
        "msg_r1",
        "prt_r2",
        T0 + 1,
        json!({"type": "text", "text": "<file>calc.py</file>", "synthetic": true}),
    );
    message(&c, ROOT, "msg_r2", "assistant", T0 + 1000);
    part(
        &c,
        ROOT,
        "msg_r2",
        "prt_r3",
        T0 + 1000,
        json!({"type": "step-start", "snapshot": "abc"}),
    );
    part(
        &c,
        ROOT,
        "msg_r2",
        "prt_r4",
        T0 + 1001,
        json!({"type": "reasoning", "text": "thinking"}),
    );
    part(
        &c,
        ROOT,
        "msg_r2",
        "prt_r5",
        T0 + 1002,
        json!({"type": "text", "text": "Looking at it"}),
    );
    part(
        &c,
        ROOT,
        "msg_r2",
        "prt_r6",
        T0 + 1003,
        json!({"type": "tool", "tool": "bash", "callID": "c1",
        "state": {"status": "completed", "input": {"command": "cargo test"}, "output": "ok"}}),
    );
    part(
        &c,
        ROOT,
        "msg_r2",
        "prt_r7",
        T0 + 1004,
        json!({"type": "text", "text": "ignored", "ignored": true}),
    );
    part(
        &c,
        ROOT,
        "msg_r2",
        "prt_r8",
        T0 + 1005,
        json!({"type": "step-finish", "reason": "stop"}),
    );

    session(
        &c,
        CHILD,
        Some(ROOT),
        "Find the bug (@explore subagent)",
        T0 + 2000,
    );
    message(&c, CHILD, "msg_c1", "user", T0 + 2000);
    part(
        &c,
        CHILD,
        "msg_c1",
        "prt_c1",
        T0 + 2000,
        json!({"type": "text", "text": "find the bug in calc.py"}),
    );
    session(
        &c,
        GRAND,
        Some(CHILD),
        "Deeper (@explore subagent)",
        T0 + 3000,
    );
    message(&c, GRAND, "msg_g1", "assistant", T0 + 3000);
    part(
        &c,
        GRAND,
        "msg_g1",
        "prt_g1",
        T0 + 3000,
        json!({"type": "text", "text": "found it"}),
    );

    session(
        &c,
        OTHER,
        None,
        "New session - 2026-11-01T10:00:00.000Z",
        T0,
    );
    message(&c, OTHER, "msg_o1", "user", T0);
    part(
        &c,
        OTHER,
        "msg_o1",
        "prt_o1",
        T0,
        json!({"type": "text", "text": "plan the qa pass"}),
    );
    c
}

fn source_id(path: &Path) -> String {
    path.to_str()
        .unwrap()
        .rsplit_once('#')
        .unwrap()
        .1
        .to_string()
}

fn key(id: &str) -> SessionKey {
    SessionKey {
        harness: Harness::Opencode,
        id: id.to_string(),
    }
}

struct Db {
    _dir: tempfile::TempDir,
    path: PathBuf,
    conn: Connection,
}

fn db() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let conn = fixture(&path);
    Db {
        _dir: dir,
        path,
        conn,
    }
}

#[test]
fn root_sessions_are_discovered_with_their_subagents() {
    let d = db();
    let found = OpencodeAdapter::new(d.path.clone(), true).discover();

    let ids: Vec<&str> = found.iter().map(|s| s.key.id.as_str()).collect();
    assert_eq!(ids, [OTHER, ROOT]);
    let root = &found[1];
    assert_eq!(root.key.harness, Harness::Opencode);
    let files: Vec<(String, bool)> = root
        .files
        .iter()
        .map(|f| (source_id(&f.path), f.subagent))
        .collect();
    assert_eq!(
        files,
        [
            (ROOT.to_string(), false),
            (CHILD.to_string(), true),
            (GRAND.to_string(), true),
        ]
    );
    assert!(root.files[0].path.starts_with(d.path.parent().unwrap()));
    assert!(root.files.iter().all(|f| f.stamp.is_some()));
    let without = OpencodeAdapter::new(d.path.clone(), false).discover();
    assert_eq!(without[1].files.len(), 1);
}

/// opencode bumps a message's `time_updated` whenever one of its parts
/// changes (observed in 1.19.6), so part edits move the stamp through it.
#[test]
fn stamp_moves_when_a_message_is_updated() {
    let d = db();
    let a = OpencodeAdapter::new(d.path.clone(), true);
    let before = a.discover()[1].files[0].stamp;
    d.conn
        .execute(
            "UPDATE message SET time_updated = ?1 WHERE id = 'msg_r2'",
            params![T0 + 9000],
        )
        .unwrap();
    assert_ne!(a.discover()[1].files[0].stamp, before);
}

#[test]
fn stamp_moves_when_a_part_is_added() {
    let d = db();
    let a = OpencodeAdapter::new(d.path.clone(), true);
    let before = a.discover()[1].files[0].stamp;
    // Same time as the newest part: only the count tells it apart.
    part(
        &d.conn,
        ROOT,
        "msg_r2",
        "prt_r9",
        T0 + 1005,
        json!({"type": "text", "text": "more"}),
    );
    assert_ne!(a.discover()[1].files[0].stamp, before);
}

/// Discovery runs on every popup open: it must not read part rows (they hold
/// tool output inline), only opencode's index on `part.session_id`. A part
/// table without `time_updated` shows it does not look at them.
#[test]
fn discovery_does_not_read_part_rows() {
    let d = db();
    d.conn
        .execute_batch("ALTER TABLE part DROP COLUMN time_updated")
        .unwrap();
    let found = OpencodeAdapter::new(d.path.clone(), true)
        .try_discover()
        .unwrap();
    assert_eq!(found.len(), 2);
}

/// A later opencode that renames a column only parsing reads: unavailable at
/// discovery, rather than every session failing to parse unnoticed.
#[test]
fn database_without_a_parsed_column_is_unavailable() {
    let d = db();
    d.conn
        .execute_batch("ALTER TABLE session DROP COLUMN directory")
        .unwrap();
    let err = OpencodeAdapter::new(d.path.clone(), true)
        .try_discover()
        .unwrap_err();
    assert_eq!(err.harness, Harness::Opencode);
}

#[test]
fn parse_reads_text_and_tool_parts() {
    let d = db();
    let a = OpencodeAdapter::new(d.path.clone(), true);
    let found = a.discover();
    let root = &found[1].files[0];

    let p = a.parse(root, 0).unwrap();

    let texts: Vec<(Role, &str)> = p
        .messages
        .iter()
        .map(|m| (m.role, m.text.as_str()))
        .collect();
    assert_eq!(
        texts,
        [
            (Role::User, "fix the depot alert"),
            (Role::Assistant, "Looking at it"),
            (Role::Tool, "bash cargo test"),
        ]
    );
    assert_eq!(p.title.as_deref(), Some("Fix the depot alert"));
    assert_eq!(p.first_prompt.as_deref(), Some("fix the depot alert"));
    assert_eq!(p.cwds, ["/home/u/p"]);
    assert_eq!(p.messages[0].ts, Some(T0 / 1000));
    assert_eq!(
        (p.first_ts, p.last_ts),
        (Some(T0 / 1000), Some((T0 + 1005) / 1000))
    );
    assert!(p.messages.iter().all(|m| !m.subagent));
    assert!(p.new_offset > 0);

    let sub = a.parse(&found[1].files[1], 0).unwrap();
    assert!(sub.messages.iter().all(|m| m.subagent));
    assert_eq!(sub.messages[0].text, "find the bug in calc.py");
}

#[test]
fn a_placeholder_title_is_no_title() {
    let d = db();
    let a = OpencodeAdapter::new(d.path.clone(), true);
    let other = &a.discover()[0].files[0];
    assert_eq!(a.parse(other, 0).unwrap().title, None);
}

/// Most people do not use opencode: no database is no sessions, not a warning.
#[test]
fn missing_database_is_no_sessions() {
    let a = OpencodeAdapter::new(PathBuf::from("/nonexistent/opencode.db"), true);
    assert!(a.try_discover().unwrap().is_empty());
}

#[test]
fn unreadable_database_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    std::fs::write(&path, "not a database").unwrap();
    let err = OpencodeAdapter::new(path.clone(), true)
        .try_discover()
        .unwrap_err();
    assert_eq!((err.harness, err.path), (Harness::Opencode, path));
}

/// A later opencode that drops or renames a table: unavailable, not a crash.
#[test]
fn database_without_the_part_table_is_unavailable() {
    let d = db();
    d.conn.execute_batch("DROP TABLE part").unwrap();
    let err = OpencodeAdapter::new(d.path.clone(), true)
        .try_discover()
        .unwrap_err();
    assert_eq!(err.harness, Harness::Opencode);
}

/// opencode writes while hound reads: an open write transaction neither blocks
/// discovery nor shows its uncommitted rows.
#[test]
fn reads_while_opencode_is_writing() {
    let d = db();
    d.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    session(&d.conn, "ses_pending01", None, "Pending", T0);

    let found = OpencodeAdapter::new(d.path.clone(), true)
        .try_discover()
        .unwrap();

    assert_eq!(found.len(), 2);
    d.conn.execute_batch("ROLLBACK").unwrap();
}

/// Sessions whose parent links loop reach no root session: they are dropped,
/// and discovery terminates.
#[test]
fn a_parent_cycle_does_not_hang() {
    let d = db();
    session(&d.conn, "ses_loopa001", Some("ses_loopb001"), "a", T0);
    session(&d.conn, "ses_loopb001", Some("ses_loopa001"), "b", T0);
    let found = OpencodeAdapter::new(d.path.clone(), true).discover();
    let ids: Vec<&str> = found.iter().map(|s| s.key.id.as_str()).collect();
    assert_eq!(ids, [OTHER, ROOT]);
    assert_eq!(found[1].files.len(), 3);
}

#[test]
fn resume_args_use_the_session_id() {
    let a = OpencodeAdapter::new(PathBuf::from("/nonexistent"), true);
    assert_eq!(a.resume_args(ROOT), ["--session", ROOT]);
}

#[test]
fn new_part_reindexes_the_session() {
    let d = db();
    let dir = tempfile::tempdir().unwrap();
    let ix = Index::open(dir.path()).unwrap();
    let ad: Vec<Box<dyn Adapter>> = vec![Box::new(OpencodeAdapter::new(d.path.clone(), true))];
    let st = ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap();
    assert_eq!(st.added, 2);
    assert_eq!(
        ix.session(&key(ROOT)).unwrap().unwrap().title,
        "Fix the depot alert"
    );
    assert_eq!(
        ix.session(&key(OTHER)).unwrap().unwrap().title,
        "plan the qa pass"
    );
    assert_eq!(ix.messages(&key(ROOT)).unwrap().len(), 5);

    message(&d.conn, ROOT, "msg_r3", "user", T0 + 5000);
    part(
        &d.conn,
        ROOT,
        "msg_r3",
        "prt_r9",
        T0 + 5000,
        json!({"type": "text", "text": "now deploy it"}),
    );
    let st = ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap();

    assert_eq!((st.updated, st.unchanged), (1, 1));
    assert_eq!(ix.messages(&key(ROOT)).unwrap().len(), 6);
}

#[test]
fn the_model_is_the_latest_assistant_messages() {
    let d = db();
    let insert = |mid: &str, sid: &str, role: &str, model: Option<&str>, t: i64| {
        let mut data = json!({"role": role, "time": {"created": t}});
        if let Some(m) = model {
            data["modelID"] = json!(m);
            data["providerID"] = json!("ollama");
        }
        d.conn
            .execute(
                "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES (?1, ?2, ?3, ?3, ?4)",
                params![mid, sid, t, data.to_string()],
            )
            .unwrap();
    };
    insert(
        "msg_m1",
        ROOT,
        "assistant",
        Some("ministral-3:3b"),
        T0 + 10_000,
    );
    insert("msg_m2", ROOT, "assistant", Some("qwen-9:7b"), T0 + 20_000);
    // A later user message names a model too, but only replies count.
    insert("msg_m3", ROOT, "user", Some("other:1b"), T0 + 30_000);
    let a = OpencodeAdapter::new(d.path.clone(), true);
    let found = a.discover();
    assert_eq!(found[1].key.id, ROOT);

    let p = a.parse(&found[1].files[0], 0).unwrap();
    assert_eq!(p.model.as_deref(), Some("qwen-9:7b"));
    // OTHER has no assistant message with a model.
    assert_eq!(a.parse(&found[0].files[0], 0).unwrap().model, None);
}
