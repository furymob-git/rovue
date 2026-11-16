use crate::config::{normalize_config_path, WatchConfig};
use crate::{Result, RovueError};
use notify::event::{ModifyKind, RemoveKind, RenameMode};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;
use tokio::sync::mpsc as tokio_mpsc;

/// Above this many pending events the debounce window is flushed early, so a
/// continuous stream (a build, a big import) cannot delay sync indefinitely.
const MAX_PENDING_EVENTS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChangeEvent {
    Modified(PathBuf),
    Created(PathBuf),
    Removed(PathBuf),
    /// A path that changed name or parent, with the side the platform reported
    /// alongside it. Forwarding the pair as a rename keeps the Studio instance
    /// (and everything that references it) alive; reporting it as a removal
    /// followed by additions destroyed the instance and duplicated its subtree.
    Renamed(PathBuf, PathBuf),
}

impl FileChangeEvent {
    pub fn path(&self) -> &Path {
        match self {
            FileChangeEvent::Modified(path)
            | FileChangeEvent::Created(path)
            | FileChangeEvent::Removed(path) => path,
            FileChangeEvent::Renamed(from, _) => from,
        }
    }
}

pub struct CoreWatcher {
    _watcher: RecommendedWatcher,
}

/// Decide whether a Remove notification should be forwarded to the sync engine.
///
/// notify tells us whether the removed path was a folder, a file, or an
/// unspecified (`Any`) kind; when the path simply vanished during a Modify
/// event no kind is available. Folders are always instances, files only when
/// they are part of the rovue contract (meta.yaml/init.luau/rovue.yaml), and
/// the unknown case keeps the legacy name-based heuristic.
pub(crate) fn is_relevant_remove(
    remove_kind: Option<RemoveKind>,
    filename: &str,
    is_relevant_file: bool,
    path_is_dir: bool,
) -> bool {
    match remove_kind {
        Some(RemoveKind::Folder) => true,
        Some(RemoveKind::File) => is_relevant_file,
        _ => {
            is_relevant_file
                || path_is_dir
                || !(filename.starts_with('.') || filename.ends_with('~') || filename.contains('.'))
        }
    }
}

/// Latest state wins per path, first-seen order preserved.
///
/// A removal that comes after a create/modify therefore replaces it (the file
/// is gone) — the "delete wins" rule: the newest notification for a path is the
/// true one. A later recreate may still replace an earlier removal, because it
/// is newer still.
fn coalesce_into(coalesced: &mut Vec<FileChangeEvent>, event: FileChangeEvent) {
    match coalesced
        .iter_mut()
        .find(|existing| existing.path() == event.path())
    {
        Some(existing) => *existing = event,
        None => coalesced.push(event),
    }
}

/// Collapses a burst of events so the last state of each path wins, keeping the
/// order in which paths were first touched.
///
/// A removed directory also removes everything below it, and the platform
/// reports both: deleting an instance yields a remove for its folder and one
/// for each file inside it, all mapping to the same Studio path. Keeping the
/// descendants sent the same `REMOVE_INSTANCE` twice, and the second one could
/// not resolve a path that was already gone. The directory is the whole answer,
/// so the removals it covers are dropped.
fn collapse(events: Vec<FileChangeEvent>) -> Vec<FileChangeEvent> {
    let mut collapsed: Vec<FileChangeEvent> = Vec::with_capacity(events.len());
    for event in events {
        coalesce_into(&mut collapsed, event);
    }

    let removed_dirs: Vec<PathBuf> = collapsed
        .iter()
        .filter_map(|event| match event {
            FileChangeEvent::Removed(path) => Some(path.clone()),
            _ => None,
        })
        .collect();
    collapsed.retain(|event| {
        let FileChangeEvent::Removed(path) = event else {
            return true;
        };
        !removed_dirs
            .iter()
            .any(|directory| directory != path && path.starts_with(directory))
    });
    collapsed
}

/// Hand one event to the bounded channel without ever blocking the notify
/// thread.
///
/// A full channel (the sync task is momentarily behind) stashes the event in
/// `overflow`, coalesced latest-wins per path, so a slow consumer sees the
/// current state of each path instead of a stale backlog. A closed channel
/// means the server is shutting down, so the event is dropped.
fn offer_event(
    event: FileChangeEvent,
    overflow: &mut Vec<FileChangeEvent>,
    sender: &tokio_mpsc::Sender<FileChangeEvent>,
) {
    match sender.try_send(event) {
        Ok(()) => {}
        Err(tokio_mpsc::error::TrySendError::Full(event)) => coalesce_into(overflow, event),
        Err(tokio_mpsc::error::TrySendError::Closed(_)) => {}
    }
}

/// Retry the stashed events in first-seen order, stopping at the first one the
/// channel cannot take so ordering across the boundary is preserved. Never
/// blocks the notify thread.
fn drain_overflow(
    overflow: &mut Vec<FileChangeEvent>,
    sender: &tokio_mpsc::Sender<FileChangeEvent>,
) {
    let mut sent = 0;
    for event in overflow.iter() {
        match sender.try_send(event.clone()) {
            Ok(()) => sent += 1,
            Err(tokio_mpsc::error::TrySendError::Full(_)) => break,
            Err(tokio_mpsc::error::TrySendError::Closed(_)) => {
                overflow.clear();
                return;
            }
        }
    }
    if sent > 0 {
        overflow.drain(0..sent);
    }
}

/// Collapse the debounce buffer and hand it to the channel, coalescing whatever
/// the channel cannot take into `overflow`.
fn flush_pending(
    pending: &mut Vec<FileChangeEvent>,
    overflow: &mut Vec<FileChangeEvent>,
    sender: &tokio_mpsc::Sender<FileChangeEvent>,
) {
    for event in collapse(std::mem::take(pending)) {
        offer_event(event, overflow, sender);
    }
}

impl CoreWatcher {
    /// Watch a set of `(path, mode)` pairs.
    ///
    /// Overlapping recursive watches (for example `src` nested inside the
    /// project root) make the backend emit the same event twice. Callers should
    /// watch the sync directory recursively and any extra root (such as the
    /// project root holding `rovue.yaml`) non-recursively.
    ///
    /// `project_root` anchors `watch.ignore`: those patterns are written
    /// relative to the project, so an ignored directory is never watched at all.
    ///
    /// `sender` is a **bounded** channel. The notify thread never blocks to
    /// deliver: a full queue is coalesced (latest state per path wins) and
    /// retried, so a slow consumer can never stall filesystem watching or grow
    /// the queue without bound.
    pub fn start_watching(
        watch_paths: &[(PathBuf, RecursiveMode)],
        watch_config: &WatchConfig,
        project_root: &Path,
        sender: tokio_mpsc::Sender<FileChangeEvent>,
    ) -> Result<Self> {
        let (tx, rx) = channel();

        let mut watcher = RecommendedWatcher::new(tx, Default::default())
            .map_err(|e| RovueError::Generic(e.to_string()))?;

        for (path, mode) in watch_paths {
            if path.exists() {
                let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                watcher
                    .watch(&canonical, *mode)
                    .map_err(|e| RovueError::Generic(e.to_string()))?;
            }
        }

        let debounce = watch_config.debounce.as_duration();
        let ignore = watch_config.ignore.clone();
        let project_root = project_root.to_path_buf();

        std::thread::spawn(move || {
            let mut pending: Vec<FileChangeEvent> = Vec::new();
            // Events the bounded channel could not take yet. Coalesced
            // latest-wins so a slow consumer sees the current state of each path
            // rather than a stale backlog; retried on every iteration.
            let mut overflow: Vec<FileChangeEvent> = Vec::new();

            loop {
                // Give stashed events priority before reading more.
                drain_overflow(&mut overflow, &sender);

                // Wait for the next notification, but poll quickly while events
                // are stashed so a full channel is retried even when the
                // filesystem stays quiet.
                let wait = if !overflow.is_empty() {
                    Some(Duration::from_millis(50))
                } else if debounce.is_zero() {
                    None
                } else {
                    Some(debounce)
                };
                let received = match wait {
                    Some(wait) => rx.recv_timeout(wait),
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };

                match received {
                    Ok(Ok(event)) => {
                        // One rename is reported once, with both sides. Feeding
                        // the pair through the per-path classification below
                        // would turn a move into a removal (the old path is
                        // gone) and, because a directory's new side is not a
                        // relevant file, into nothing at all.
                        if matches!(
                            event.kind,
                            EventKind::Modify(ModifyKind::Name(RenameMode::Both))
                        ) && event.paths.len() == 2
                        {
                            let from = event.paths[0].clone();
                            let to = event.paths[1].clone();
                            if !path_is_ignored(&from, &project_root, &ignore)
                                && !path_is_ignored(&to, &project_root, &ignore)
                            {
                                let change_event = FileChangeEvent::Renamed(from, to);
                                if debounce.is_zero() {
                                    offer_event(change_event, &mut overflow, &sender);
                                } else {
                                    pending.push(change_event);
                                }
                            }
                            if debounce.is_zero() {
                                continue;
                            }
                        }

                        for path in event.paths {
                            let filename = path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or_default();

                            // Ignore all hidden files and atomic temporary files (e.g. .tmp_*, .git, .DS_Store)
                            if filename.starts_with('.') {
                                continue;
                            }

                            if let Ok(relative) = path.strip_prefix(&project_root) {
                                let relative =
                                    normalize_config_path(&relative.display().to_string());
                                if glob_match_any(&ignore, &relative) {
                                    continue;
                                }
                            }

                            let is_relevant_file = filename == "meta.yaml"
                                || filename == "init.luau"
                                || filename == "rovue.yaml"
                                // A pack file is an instance, so its writes and
                                // deletions are as relevant as a `meta.yaml`.
                                || crate::model_file::is_packed_path(&path);
                            let is_remove =
                                matches!(event.kind, EventKind::Remove(_)) || !path.exists();
                            let remove_kind = match event.kind {
                                EventKind::Remove(kind) => Some(kind),
                                _ => None,
                            };
                            // A Modify event whose path vanished is treated like an
                            // unknown Remove (RemoveKind::Any fallback).
                            let path_is_dir = path.is_dir();

                            // A rename reported with both sides is one move, not
                            // a delete plus an addition. Keeping the pair lets the
                            // server forward a rename and preserve the instance.
                            let is_name_change =
                                matches!(event.kind, EventKind::Modify(ModifyKind::Name(_)));

                            let change_event = if is_remove {
                                if is_relevant_remove(
                                    remove_kind,
                                    filename,
                                    is_relevant_file,
                                    path_is_dir,
                                ) {
                                    Some(FileChangeEvent::Removed(path.clone()))
                                } else {
                                    None
                                }
                            } else if matches!(event.kind, EventKind::Create(_))
                                || (is_name_change && path.is_dir())
                            {
                                if is_relevant_file || path.is_dir() {
                                    Some(FileChangeEvent::Created(path.clone()))
                                } else {
                                    None
                                }
                            } else if matches!(event.kind, EventKind::Modify(_)) {
                                if is_relevant_file {
                                    Some(FileChangeEvent::Modified(path.clone()))
                                } else {
                                    None
                                }
                            } else {
                                None
                            };

                            if let Some(change_event) = change_event {
                                if debounce.is_zero() {
                                    offer_event(change_event, &mut overflow, &sender);
                                } else {
                                    pending.push(change_event);
                                }
                            }
                        }

                        if debounce.is_zero() {
                            continue;
                        }
                        if pending.len() >= MAX_PENDING_EVENTS {
                            flush_pending(&mut pending, &mut overflow, &sender);
                        }
                    }
                    Ok(Err(_)) => {}
                    Err(RecvTimeoutError::Timeout) => {
                        flush_pending(&mut pending, &mut overflow, &sender)
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        flush_pending(&mut pending, &mut overflow, &sender);
                        break;
                    }
                }
            }
        });

        Ok(Self { _watcher: watcher })
    }
}

/// Whether a notification about `path` is one the sync must not see.
fn path_is_ignored(path: &Path, project_root: &Path, ignore: &[String]) -> bool {
    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if filename.starts_with('.') {
        return true;
    }
    if let Ok(relative) = path.strip_prefix(project_root) {
        let relative = normalize_config_path(&relative.display().to_string());
        return glob_match_any(ignore, &relative);
    }
    false
}

fn glob_match_any(patterns: &[String], relative: &str) -> bool {
    !patterns.is_empty() && crate::glob::matches_with_negation(patterns, relative)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_directory_supersedes_the_removals_of_its_children() {
        // Deleting an instance reports its folder and the files inside it; both
        // map to the same Studio path, and sending the removal twice made the
        // second payload fail to resolve an instance that was already gone.
        let collapsed = collapse(vec![
            FileChangeEvent::Removed(PathBuf::from("src/Workspace/Part/meta.yaml")),
            FileChangeEvent::Removed(PathBuf::from("src/Workspace/Part")),
            FileChangeEvent::Removed(PathBuf::from("src/Workspace/Other/meta.yaml")),
        ]);

        assert_eq!(
            collapsed,
            vec![
                FileChangeEvent::Removed(PathBuf::from("src/Workspace/Part")),
                FileChangeEvent::Removed(PathBuf::from("src/Workspace/Other/meta.yaml")),
            ]
        );
    }

    #[test]
    fn collapse_keeps_the_last_state_of_each_path_in_first_seen_order() {
        let collapsed = collapse(vec![
            FileChangeEvent::Created(PathBuf::from("a/meta.yaml")),
            FileChangeEvent::Created(PathBuf::from("b/meta.yaml")),
            FileChangeEvent::Modified(PathBuf::from("a/meta.yaml")),
        ]);

        assert_eq!(
            collapsed,
            vec![
                FileChangeEvent::Modified(PathBuf::from("a/meta.yaml")),
                FileChangeEvent::Created(PathBuf::from("b/meta.yaml")),
            ]
        );
    }

    #[test]
    fn collapse_keeps_a_removal_that_follows_a_write() {
        let collapsed = collapse(vec![
            FileChangeEvent::Created(PathBuf::from("a/meta.yaml")),
            FileChangeEvent::Removed(PathBuf::from("a/meta.yaml")),
        ]);
        assert_eq!(
            collapsed,
            vec![FileChangeEvent::Removed(PathBuf::from("a/meta.yaml"))]
        );
    }

    #[test]
    fn coalesce_into_is_latest_wins_per_path() {
        let mut buffer = Vec::new();
        coalesce_into(&mut buffer, FileChangeEvent::Created(PathBuf::from("a")));
        coalesce_into(&mut buffer, FileChangeEvent::Modified(PathBuf::from("b")));
        // A removal after a write for the same path wins, without disturbing the
        // first-seen order of the other path.
        coalesce_into(&mut buffer, FileChangeEvent::Removed(PathBuf::from("a")));
        assert_eq!(
            buffer,
            vec![
                FileChangeEvent::Removed(PathBuf::from("a")),
                FileChangeEvent::Modified(PathBuf::from("b")),
            ]
        );
    }

    #[tokio::test]
    async fn offer_event_coalesces_into_overflow_when_the_channel_is_full() {
        let (tx, mut rx) = tokio_mpsc::channel::<FileChangeEvent>(1);
        let mut overflow = Vec::new();

        // Fills the single slot.
        offer_event(
            FileChangeEvent::Created(PathBuf::from("a")),
            &mut overflow,
            &tx,
        );
        assert!(overflow.is_empty());

        // The channel is full: each further event is stashed, and the newest for
        // the same path replaces the previous one instead of growing the buffer.
        offer_event(
            FileChangeEvent::Modified(PathBuf::from("a")),
            &mut overflow,
            &tx,
        );
        offer_event(
            FileChangeEvent::Removed(PathBuf::from("a")),
            &mut overflow,
            &tx,
        );
        assert_eq!(overflow, vec![FileChangeEvent::Removed(PathBuf::from("a"))]);

        assert_eq!(
            rx.try_recv().unwrap(),
            FileChangeEvent::Created(PathBuf::from("a"))
        );
        drain_overflow(&mut overflow, &tx);
        assert!(overflow.is_empty());
        assert_eq!(
            rx.try_recv().unwrap(),
            FileChangeEvent::Removed(PathBuf::from("a"))
        );
    }

    #[tokio::test]
    async fn drain_overflow_stops_at_the_first_event_that_does_not_fit() {
        let (tx, mut rx) = tokio_mpsc::channel::<FileChangeEvent>(1);
        let mut overflow = vec![
            FileChangeEvent::Modified(PathBuf::from("a")),
            FileChangeEvent::Modified(PathBuf::from("b")),
        ];
        drain_overflow(&mut overflow, &tx);
        // Only the first fits; the second waits for the next attempt so order is
        // preserved across the boundary.
        assert_eq!(
            overflow,
            vec![FileChangeEvent::Modified(PathBuf::from("b"))]
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            FileChangeEvent::Modified(PathBuf::from("a"))
        );
    }

    #[tokio::test]
    async fn drain_overflow_drops_everything_when_the_receiver_is_gone() {
        let (tx, rx) = tokio_mpsc::channel::<FileChangeEvent>(1);
        drop(rx);
        let mut overflow = vec![FileChangeEvent::Modified(PathBuf::from("a"))];
        drain_overflow(&mut overflow, &tx);
        assert!(overflow.is_empty());
    }

    #[test]
    fn ignore_patterns_are_honored_with_negation() {
        let patterns = vec!["build/**".to_string(), "!build/keep.luau".to_string()];
        assert!(glob_match_any(&patterns, "build/out.txt"));
        assert!(!glob_match_any(&patterns, "build/keep.luau"));
        assert!(!glob_match_any(&patterns, "src/main.luau"));
        assert!(!glob_match_any(&[], "anything"));
    }

    #[test]
    fn relevant_remove_classification() {
        use notify::event::RemoveKind;
        assert!(is_relevant_remove(
            Some(RemoveKind::Folder),
            "v1.2",
            false,
            false
        ));
        assert!(!is_relevant_remove(
            Some(RemoveKind::File),
            "notes.txt",
            false,
            false
        ));
        assert!(is_relevant_remove(
            Some(RemoveKind::File),
            "meta.yaml",
            true,
            false
        ));
        assert!(!is_relevant_remove(
            Some(RemoveKind::Any),
            "notes.txt",
            false,
            false
        ));
        assert!(is_relevant_remove(
            Some(RemoveKind::Any),
            "Thing",
            false,
            false
        ));
    }
}
