mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::*;
use hound_core::adapters::Adapter;
use hound_core::adapters::omp::OmpAdapter;
use hound_core::index::Index;
use hound_core::model::{Harness, Role, SessionKey};
use serde_json::json;

const U: &str = "01a1fdd9-0000-7000-8000-000000000001";
const SLUG: &str = "-home-u-p";

fn session_path(root: &Path) -> PathBuf {
    root.join(SLUG)
        .join(format!("2026-11-01T10-00-00-000Z_{U}.jsonl"))
}

/// The directory omp keeps the session's subagent transcripts in.
fn artifacts(root: &Path) -> PathBuf {
    root.join(SLUG)
        .join(format!("2026-11-01T10-00-00-000Z_{U}"))
}

fn lines(title: &str) -> Vec<String> {
    vec![
        omp_title(title, T0),
        pi_header(U, "/home/u/p", T0),
        pi_user(T0, "fix the depot alert"),
        pi_tool_call(T1, "bash", json!({"command": "cargo test"})),
        pi_assistant(T1, "fixed it"),
    ]
}

fn texts(p: &hound_core::model::Parsed) -> Vec<(Role, &str)> {
    p.messages
        .iter()
        .map(|m| (m.role, m.text.as_str()))
        .collect()
}

#[test]
fn discovers_and_parses_a_session_with_a_title_line() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_lines(&session_path(root), &lines("Depot alerts"));
    write_lines(&root.join(SLUG).join("notes.txt"), &["x".to_string()]);

    let found = OmpAdapter::new(root.to_path_buf(), true).discover();

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].key.harness, Harness::Omp);
    assert_eq!(found[0].key.id, U);
    assert_eq!(found[0].files.len(), 1);
    let p = OmpAdapter::new(root.to_path_buf(), true)
        .parse(&found[0].files[0], 0)
        .unwrap();
    assert_eq!(p.title.as_deref(), Some("Depot alerts"));
    assert_eq!(p.cwds, ["/home/u/p"]);
    assert_eq!(p.first_prompt.as_deref(), Some("fix the depot alert"));
    assert_eq!(
        texts(&p),
        [
            (Role::User, "fix the depot alert"),
            (Role::Tool, "bash cargo test"),
            (Role::Assistant, "fixed it"),
        ]
    );
    assert_eq!((p.first_ts, p.last_ts), (Some(T0_SECS), Some(T1_SECS)));
}

#[test]
fn an_empty_title_is_no_title() {
    let dir = tempfile::tempdir().unwrap();
    write_lines(&session_path(dir.path()), &lines(""));
    let a = OmpAdapter::new(dir.path().to_path_buf(), true);
    let found = a.discover();
    assert_eq!(a.parse(&found[0].files[0], 0).unwrap().title, None);
}

#[test]
fn subagents_are_found_recursively_skipping_dunder_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write_lines(&session_path(root), &lines("Depot alerts"));
    let sub = |name: &str| vec![pi_header(name, "/home/u/p", T0), pi_user(T0, name)];
    write_lines(&artifacts(root).join("a1.jsonl"), &sub("a1"));
    write_lines(&artifacts(root).join("a1").join("b2.jsonl"), &sub("b2"));
    write_lines(&artifacts(root).join("__advisor.jsonl"), &sub("adv"));
    fs::write(artifacts(root).join("a1.patch"), "diff").unwrap();

    let found = OmpAdapter::new(root.to_path_buf(), true).discover();
    let files: Vec<(PathBuf, bool)> = found[0]
        .files
        .iter()
        .map(|f| (f.path.clone(), f.subagent))
        .collect();
    assert_eq!(
        files,
        [
            (session_path(root), false),
            (artifacts(root).join("a1.jsonl"), true),
            (artifacts(root).join("a1").join("b2.jsonl"), true),
        ]
    );
    // Subagent transcripts are not sessions of their own.
    assert_eq!(found.len(), 1);

    let without = OmpAdapter::new(root.to_path_buf(), false).discover();
    assert_eq!(without[0].files.len(), 1);
}

#[test]
fn resume_args_use_the_session_id() {
    let a = OmpAdapter::new(PathBuf::from("/nonexistent"), true);
    assert_eq!(a.resume_args(U), ["--resume", U]);
}

/// Most people do not use oh-my-pi: a missing root is no sessions, not a
/// warning.
#[test]
fn missing_root_is_no_sessions() {
    let a = OmpAdapter::new(PathBuf::from("/nonexistent/omp"), true);
    assert!(a.try_discover().unwrap().is_empty());
}

#[test]
fn unreadable_root_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    // A file where the root directory should be cannot be listed.
    let root = dir.path().join("sessions");
    fs::write(&root, "not a directory").unwrap();
    let err = OmpAdapter::new(root, true).try_discover().unwrap_err();
    assert_eq!(err.harness, Harness::Omp);
}

/// omp rewrites its title line in place as the conversation grows: the
/// session is reindexed with the new title and no duplicated messages.
#[test]
fn title_rewrite_with_append_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("omp");
    let ix = Index::open(&dir.path().join("state")).unwrap();
    let ad: Vec<Box<dyn Adapter>> = vec![Box::new(OmpAdapter::new(root.clone(), true))];
    write_lines(&session_path(&root), &lines(""));
    ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap();

    let mut grown = lines("Depot alerts");
    grown.push(pi_user(T1, "now deploy it"));
    write_lines(&session_path(&root), &grown);
    let st = ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap();

    assert_eq!((st.updated, st.full_reindex), (1, 1));
    let key = SessionKey {
        harness: Harness::Omp,
        id: U.to_string(),
    };
    assert_eq!(ix.session(&key).unwrap().unwrap().title, "Depot alerts");
    assert_eq!(ix.messages(&key).unwrap().len(), 4);
}
