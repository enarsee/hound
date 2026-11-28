//! oh-my-pi sessions: `<root>/<slug>/<timestamp>_<uuid>.jsonl`, in pi's record
//! format except that the first line is a padded `{"type":"title",..}` record
//! that omp rewrites in place, with the session header on the second line.
//! Subagent transcripts live beside the session file, in a directory named
//! after it without `.jsonl`: `<dir>/<agent>.jsonl`, each with its own
//! `<dir>/<agent>/` for the subagents it started.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::pi::{apply_record, session_id};
use super::{Adapter, MAX_LINE, RootUnavailable, read_dir_paths, read_lines_from, read_root};
use crate::model::{Harness, Parsed, SessionFiles, SessionKey, SourceFile};

/// How deep subagents of subagents are followed.
const MAX_SUBAGENT_DEPTH: usize = 4;

pub struct OmpAdapter {
    root: PathBuf,
    include_subagents: bool,
}

impl OmpAdapter {
    pub fn new(root: PathBuf, include_subagents: bool) -> Self {
        Self {
            root,
            include_subagents,
        }
    }
}

/// Whether `path` is a transcript: a `.jsonl` file.
fn is_transcript(path: &Path) -> bool {
    path.is_file() && path.extension().is_some_and(|e| e == "jsonl")
}

/// `path` without its `.jsonl` extension: the directory of its subagents.
fn artifacts_dir(path: &Path) -> PathBuf {
    path.with_extension("")
}

/// Appends the subagent transcripts under `dir` to `out`, each followed by its
/// own subagents. Files starting with `__` (the advisor's notes) are not
/// subagent conversations.
fn collect_subagents(dir: &Path, depth: usize, out: &mut Vec<SourceFile>) {
    if depth > MAX_SUBAGENT_DEPTH {
        return;
    }
    let mut paths = read_dir_paths(dir);
    paths.retain(|p| {
        is_transcript(p)
            && p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !n.starts_with("__"))
    });
    paths.sort();
    for path in paths {
        let nested = artifacts_dir(&path);
        out.push(SourceFile {
            path,
            subagent: true,
            stamp: None,
        });
        collect_subagents(&nested, depth + 1, out);
    }
}

impl Adapter for OmpAdapter {
    fn harness(&self) -> Harness {
        Harness::Omp
    }

    fn try_discover(&self) -> Result<Vec<SessionFiles>, RootUnavailable> {
        // Most people do not use oh-my-pi: no root is no sessions.
        if matches!(self.root.try_exists(), Ok(false)) {
            return Ok(Vec::new());
        }
        let mut slugs = read_root(Harness::Omp, &self.root)?;
        slugs.retain(|p| p.is_dir());
        slugs.sort();

        let mut sessions = Vec::new();
        for slug in slugs {
            let mut paths = read_dir_paths(&slug);
            paths.retain(|p| is_transcript(p));
            paths.sort();
            for path in paths {
                let Some(id) = session_id(&path) else {
                    continue;
                };
                let mut files = vec![SourceFile {
                    path: path.clone(),
                    subagent: false,
                    stamp: None,
                }];
                if self.include_subagents {
                    collect_subagents(&artifacts_dir(&path), 1, &mut files);
                }
                sessions.push(SessionFiles {
                    key: SessionKey {
                        harness: Harness::Omp,
                        id,
                    },
                    files,
                });
            }
        }
        Ok(sessions)
    }

    fn parse(&self, file: &SourceFile, from_offset: u64) -> io::Result<Parsed> {
        let mut parsed = Parsed::default();
        parsed.new_offset = read_lines_from(&file.path, from_offset, MAX_LINE, |line| {
            if let Ok(record) = serde_json::from_slice::<Value>(line) {
                apply_record(&mut parsed, &record, file.subagent);
            }
        })?;
        Ok(parsed)
    }

    fn resume_args(&self, session_id: &str) -> Vec<String> {
        vec!["--resume".to_string(), session_id.to_string()]
    }
}
