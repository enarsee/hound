//! opencode sessions: rows of one SQLite database (`opencode.db`), opened
//! read-only. A `session` row has `message` rows, each with `part` rows holding
//! the content as JSON. A subagent runs as a child session (`parent_id`), and
//! is indexed as part of its root session.
//!
//! Each session is a [stamped](crate::model::SourceFile::stamp) source whose
//! path is `<database>#<session id>`. Its stamp combines the latest
//! `time_updated` of the session and its messages with its number of parts.
//! Discovery runs on every refresh, so it never reads part rows (they hold
//! tool output inline): opencode bumps a message's `time_updated` when one of
//! its parts changes, and parts are counted from opencode's index on
//! `part.session_id` alone.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::Value;

use super::{
    Adapter, RootUnavailable, note_cwd, note_ts, push_message, tool_text, valid_session_id,
};
use crate::model::{Harness, Parsed, Role, SessionFiles, SessionKey, SourceFile};

/// How long a read waits on a database opencode has locked.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
/// How far up a chain of parent sessions is followed.
const MAX_DEPTH: usize = 64;
/// Titles opencode gives a session before it has a real one.
const PLACEHOLDER_TITLES: [&str; 2] = ["New session - ", "Child session - "];

pub struct OpencodeAdapter {
    db: PathBuf,
    include_subagents: bool,
}

/// One `session` row as discovery needs it.
struct Row {
    parent: Option<String>,
    created: i64,
    /// Latest `time_updated` of the session and its messages.
    updated: i64,
    parts: u64,
}

/// The queries [`OpencodeAdapter::parse`] runs; discovery prepares them too,
/// so that a schema they no longer fit makes opencode unavailable instead of
/// every session failing to parse.
const SESSION_QUERY: &str =
    "SELECT directory, title, time_created, time_updated FROM session WHERE id = ?1";
const PARTS_QUERY: &str = "SELECT json_extract(m.data, '$.role'), p.time_created, p.data
     FROM part p JOIN message m ON m.id = p.message_id
     WHERE p.session_id = ?1
     ORDER BY m.time_created, m.id, p.time_created, p.id";
const MODEL_QUERY: &str = "SELECT json_extract(data, '$.modelID') FROM message
     WHERE session_id = ?1 AND json_extract(data, '$.role') = 'assistant'
       AND json_extract(data, '$.modelID') IS NOT NULL
     ORDER BY time_created DESC, id DESC LIMIT 1";

impl OpencodeAdapter {
    pub fn new(db: PathBuf, include_subagents: bool) -> Self {
        Self {
            db,
            include_subagents,
        }
    }

    fn open(&self) -> rusqlite::Result<Connection> {
        let conn = Connection::open_with_flags(
            &self.db,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        Ok(conn)
    }

    /// `<database>#<id>`.
    fn source_path(&self, id: &str) -> PathBuf {
        let mut path = OsString::from(self.db.as_os_str());
        path.push("#");
        path.push(id);
        PathBuf::from(path)
    }

    fn rows(&self) -> rusqlite::Result<HashMap<String, Row>> {
        let conn = self.open()?;
        let mut rows = HashMap::new();
        let mut stmt =
            conn.prepare("SELECT id, parent_id, time_created, time_updated FROM session")?;
        let mut q = stmt.query([])?;
        while let Some(r) = q.next()? {
            let id: String = r.get(0)?;
            rows.insert(
                id,
                Row {
                    parent: r.get(1)?,
                    created: r.get(2)?,
                    updated: r.get(3)?,
                    parts: 0,
                },
            );
        }
        let mut stmt =
            conn.prepare("SELECT session_id, MAX(time_updated) FROM message GROUP BY session_id")?;
        let mut q = stmt.query([])?;
        while let Some(r) = q.next()? {
            let id: String = r.get(0)?;
            let updated: Option<i64> = r.get(1)?;
            if let (Some(row), Some(updated)) = (rows.get_mut(&id), updated) {
                row.updated = row.updated.max(updated);
            }
        }
        let mut stmt = conn.prepare("SELECT session_id, COUNT(*) FROM part GROUP BY session_id")?;
        let mut q = stmt.query([])?;
        while let Some(r) = q.next()? {
            let id: String = r.get(0)?;
            let parts: i64 = r.get(1)?;
            if let Some(row) = rows.get_mut(&id) {
                row.parts = parts.max(0) as u64;
            }
        }
        conn.prepare(SESSION_QUERY)?;
        conn.prepare(PARTS_QUERY)?;
        conn.prepare(MODEL_QUERY)?;
        Ok(rows)
    }

    fn source(&self, id: &str, row: &Row, subagent: bool) -> SourceFile {
        SourceFile {
            path: self.source_path(id),
            subagent,
            stamp: Some(stamp(row.updated, row.parts)),
        }
    }
}

/// One value that changes when either input does (FNV-1a over both).
fn stamp(updated: i64, parts: u64) -> u64 {
    updated
        .to_le_bytes()
        .iter()
        .chain(parts.to_le_bytes().iter())
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

/// The root session above `id`: the first one up the chain with no parent, or
/// whose parent is gone. `None` if the chain loops or is too long.
fn root_of<'a>(rows: &'a HashMap<String, Row>, id: &'a str) -> Option<&'a str> {
    let mut seen = HashSet::new();
    let mut current = id;
    for _ in 0..MAX_DEPTH {
        if !seen.insert(current) {
            return None;
        }
        match rows.get(current)?.parent.as_deref() {
            Some(parent) if rows.contains_key(parent) => current = parent,
            _ => return Some(current),
        }
    }
    None
}

/// The session id in a source path `<database>#<id>`.
fn source_id(path: &Path) -> Option<&str> {
    path.to_str()?.rsplit_once('#').map(|(_, id)| id)
}

fn to_io(e: rusqlite::Error) -> io::Error {
    io::Error::other(e)
}

impl Adapter for OpencodeAdapter {
    fn harness(&self) -> Harness {
        Harness::Opencode
    }

    fn try_discover(&self) -> Result<Vec<SessionFiles>, RootUnavailable> {
        // Most people do not use opencode: no database is no sessions.
        if matches!(self.db.try_exists(), Ok(false)) {
            return Ok(Vec::new());
        }
        let rows = self.rows().map_err(|e| RootUnavailable {
            harness: Harness::Opencode,
            path: self.db.clone(),
            reason: e.to_string(),
        })?;

        let mut roots: Vec<&str> = Vec::new();
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for id in rows.keys() {
            if !valid_session_id(id) {
                continue;
            }
            match root_of(&rows, id) {
                Some(root) if root == id => roots.push(id),
                Some(root) => children.entry(root).or_default().push(id),
                None => {}
            }
        }
        roots.sort_unstable();

        let mut sessions = Vec::with_capacity(roots.len());
        for root in roots {
            let mut files = vec![self.source(root, &rows[root], false)];
            if self.include_subagents
                && let Some(kids) = children.get_mut(root)
            {
                kids.sort_unstable_by_key(|id| (rows[*id].created, *id));
                files.extend(kids.iter().map(|id| self.source(id, &rows[*id], true)));
            }
            sessions.push(SessionFiles {
                key: SessionKey {
                    harness: Harness::Opencode,
                    id: root.to_string(),
                },
                files,
            });
        }
        Ok(sessions)
    }

    fn parse(&self, file: &SourceFile, _from_offset: u64) -> io::Result<Parsed> {
        let id = source_id(&file.path).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not an opencode session: {}", file.path.display()),
            )
        })?;
        let conn = self.open().map_err(to_io)?;
        let mut parsed = Parsed::default();

        let session: Option<(String, String, i64, i64)> = conn
            .query_row(SESSION_QUERY, params![id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .optional()
            .map_err(to_io)?;
        let Some((directory, title, created, updated)) = session else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("opencode session {id} is gone"),
            ));
        };
        note_cwd(&mut parsed, &directory);
        if !title.trim().is_empty() && !PLACEHOLDER_TITLES.iter().any(|p| title.starts_with(p)) {
            parsed.title = Some(title);
        }
        note_ts(&mut parsed, Some(created / 1000));
        note_ts(&mut parsed, Some(updated / 1000));

        let mut stmt = conn.prepare(PARTS_QUERY).map_err(to_io)?;
        let mut q = stmt.query(params![id]).map_err(to_io)?;
        let mut bytes = 0u64;
        while let Some(r) = q.next().map_err(to_io)? {
            let role: Option<String> = r.get(0).map_err(to_io)?;
            let created: i64 = r.get(1).map_err(to_io)?;
            let data: String = r.get(2).map_err(to_io)?;
            bytes += data.len() as u64;
            let ts = Some(created / 1000);
            note_ts(&mut parsed, ts);
            let Ok(part) = serde_json::from_str::<Value>(&data) else {
                continue;
            };
            apply_part(&mut parsed, role.as_deref(), &part, file.subagent, ts);
        }
        parsed.new_offset = bytes;
        drop(q);
        parsed.model = conn
            .query_row(MODEL_QUERY, params![id], |r| r.get::<_, Option<String>>(0))
            .optional()
            .map_err(to_io)?
            .flatten()
            .filter(|m| !m.is_empty());
        Ok(parsed)
    }

    fn resume_args(&self, session_id: &str) -> Vec<String> {
        vec!["--session".to_string(), session_id.to_string()]
    }
}

/// Adds one part's conversation text: user and assistant `text` parts (not
/// ones opencode injected or dropped) and `tool` calls.
fn apply_part(
    parsed: &mut Parsed,
    role: Option<&str>,
    part: &Value,
    subagent: bool,
    ts: Option<i64>,
) {
    let flag = |k: &str| part.get(k).and_then(Value::as_bool) == Some(true);
    match part.get("type").and_then(Value::as_str) {
        Some("text") if !flag("synthetic") && !flag("ignored") => {
            let role = match role {
                Some("user") => Role::User,
                Some("assistant") => Role::Assistant,
                _ => return,
            };
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                push_message(parsed, role, text.to_string(), subagent, ts);
            }
        }
        Some("tool") => {
            if let Some(name) = part.get("tool").and_then(Value::as_str) {
                let text = tool_text(name, part.pointer("/state/input"));
                push_message(parsed, Role::Tool, text, subagent, ts);
            }
        }
        _ => {}
    }
}
