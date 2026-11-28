//! The model a session runs on: the model of its latest main-transcript reply.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use hound_core::adapters::Adapter;
use hound_core::adapters::claude::ClaudeAdapter;
use hound_core::adapters::omp::OmpAdapter;
use hound_core::adapters::pi::PiAdapter;
use hound_core::index::Index;
use hound_core::model::{Harness, SessionKey, SourceFile};
use hound_core::remote::wire::WireSession;
use serde_json::{Value, json};

const S: &str = "11111111-1111-1111-1111-111111111111";
const U: &str = "01a1fdd9-0000-7000-8000-000000000001";

fn claude_reply(ts: &str, model: &str, sidechain: bool) -> String {
    json!({
        "type": "assistant",
        "isSidechain": sidechain,
        "message": {"role": "assistant", "model": model,
                    "content": [{"type": "text", "text": "ok"}]},
        "timestamp": ts,
        "sessionId": S,
    })
    .to_string()
}

fn pi_reply(ts: &str, model: &str) -> String {
    json!({
        "type": "message",
        "timestamp": ts,
        "message": {"role": "assistant", "provider": "fireworks", "model": model,
                    "content": [{"type": "text", "text": "ok"}]},
    })
    .to_string()
}

fn pi_model_change(ts: &str, model: &str) -> String {
    json!({"type": "model_change", "timestamp": ts, "provider": "ollama", "modelId": model})
        .to_string()
}

fn main_file(path: PathBuf) -> SourceFile {
    SourceFile {
        path,
        subagent: false,
        stamp: None,
    }
}

#[test]
fn claude_takes_the_latest_reply_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("-home-u-p").join(format!("{S}.jsonl"));
    write_lines(
        &path,
        &[
            claude_user(S, "/home/u/p", T0, "fix it"),
            claude_reply(T0, "claude-sonnet-4-5-20250929", false),
            claude_reply(T1, "claude-opus-5-5", false),
            // An error stand-in, and a sidechain run: neither is the session's model.
            claude_reply(T1, "<synthetic>", false),
            claude_reply(T1, "claude-haiku-5-5", true),
        ],
    );
    let a = ClaudeAdapter::new(dir.path().to_path_buf(), true);
    let p = a.parse(&main_file(path), 0).unwrap();
    assert_eq!(p.model.as_deref(), Some("claude-opus-5-5"));
}

#[test]
fn claude_without_replies_has_no_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("-home-u-p").join(format!("{S}.jsonl"));
    write_lines(&path, &[claude_user(S, "/home/u/p", T0, "fix it")]);
    let a = ClaudeAdapter::new(dir.path().to_path_buf(), true);
    assert_eq!(a.parse(&main_file(path), 0).unwrap().model, None);
}

#[test]
fn pi_takes_replies_and_model_changes_in_file_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("-home-u-p").join(format!("{U}.jsonl"));
    write_lines(
        &path,
        &[
            pi_header(U, "/home/u/p", T0),
            pi_model_change(T0, "ministral-3:3b"),
            pi_user(T0, "fix it"),
            pi_reply(T0, "accounts/fireworks/models/kimi-k3"),
        ],
    );
    let a = PiAdapter::new(dir.path().to_path_buf());
    let p = a.parse(&main_file(path.clone()), 0).unwrap();
    assert_eq!(
        p.model.as_deref(),
        Some("accounts/fireworks/models/kimi-k3")
    );

    // A switch with no reply yet is what the session is on now.
    let mut lines = vec![pi_header(U, "/home/u/p", T0)];
    lines.push(pi_reply(T0, "accounts/fireworks/models/kimi-k3"));
    lines.push(pi_model_change(T1, "ministral-3:3b"));
    write_lines(&path, &lines);
    let p = a.parse(&main_file(path), 0).unwrap();
    assert_eq!(p.model.as_deref(), Some("ministral-3:3b"));
}

fn omp_session(root: &Path) -> PathBuf {
    root.join("-home-u-p")
        .join(format!("2026-11-01T10-00-00-000Z_{U}.jsonl"))
}

fn key(harness: Harness, id: &str) -> SessionKey {
    SessionKey {
        harness,
        id: id.to_string(),
    }
}

#[test]
fn the_index_keeps_the_main_transcripts_latest_model() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("omp");
    let ix = Index::open(&dir.path().join("state")).unwrap();
    let ad: Vec<Box<dyn Adapter>> = vec![Box::new(OmpAdapter::new(root.clone(), true))];
    let main = omp_session(&root);
    write_lines(
        &main,
        &[
            omp_title("Depot", T0),
            pi_header(U, "/home/u/p", T0),
            pi_user(T0, "fix it"),
            pi_reply(T0, "ollama/ministral-3:3b"),
        ],
    );
    // A subagent on a cheaper model does not change the session's model.
    let sub = main.with_extension("").join("a1.jsonl");
    write_lines(
        &sub,
        &[pi_header("a1", "/home/u/p", T1), pi_reply(T1, "tiny-1")],
    );
    ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap();
    let model = |ix: &Index| ix.session(&key(Harness::Omp, U)).unwrap().unwrap().model;
    assert_eq!(model(&ix).as_deref(), Some("ollama/ministral-3:3b"));

    // An appended turn without a model keeps it.
    append_raw(&main, &format!("{}\n", pi_user(T1, "and deploy")));
    ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap();
    assert_eq!(model(&ix).as_deref(), Some("ollama/ministral-3:3b"));

    // An appended reply on another model replaces it.
    append_raw(&main, &format!("{}\n", pi_reply(T1, "ollama/qwen-9:7b")));
    ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap();
    assert_eq!(model(&ix).as_deref(), Some("ollama/qwen-9:7b"));
}

#[test]
fn the_model_crosses_the_wire_and_old_servers_send_none() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("omp");
    let ix = Index::open(&dir.path().join("state")).unwrap();
    let ad: Vec<Box<dyn Adapter>> = vec![Box::new(OmpAdapter::new(root.clone(), true))];
    write_lines(
        &omp_session(&root),
        &[
            omp_title("Depot", T0),
            pi_header(U, "/home/u/p", T0),
            pi_reply(T0, "ollama/ministral-3:3b"),
        ],
    );
    ix.refresh(&ad, &mut |_, _| {}).unwrap().unwrap();
    let doc = ix.session(&key(Harness::Omp, U)).unwrap().unwrap();

    let mut wire = serde_json::to_value(WireSession::from_doc(&doc)).unwrap();
    let back: WireSession = serde_json::from_value(wire.clone()).unwrap();
    let (got, _) = back.into_doc().unwrap();
    assert_eq!(got.model.as_deref(), Some("ollama/ministral-3:3b"));

    wire.as_object_mut().unwrap().remove("model");
    let old: WireSession = serde_json::from_value::<WireSession>(Value::clone(&wire)).unwrap();
    assert_eq!(old.into_doc().unwrap().0.model, None);
}
