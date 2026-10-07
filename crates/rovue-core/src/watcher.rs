use crate::{Result, RovueError};
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::PathBuf;
use std::sync::mpsc::channel;
use tokio::sync::mpsc as tokio_mpsc;

#[derive(Debug, Clone)]
pub enum FileChangeEvent {
    Modified(PathBuf),
    Created(PathBuf),
    Removed(PathBuf),
}

pub struct CoreWatcher {
    _watcher: RecommendedWatcher,
}

impl CoreWatcher {
    /// Watch a set of `(path, mode)` pairs.
    ///
    /// Overlapping recursive watches (for example `src` nested inside the
    /// project root) make the backend emit the same event twice. Callers should
    /// watch the sync directory recursively and any extra root (such as the
    /// project root holding `rovue.yaml`) non-recursively.
    pub fn start_watching(
        watch_paths: &[(PathBuf, RecursiveMode)],
        sender: tokio_mpsc::UnboundedSender<FileChangeEvent>,
    ) -> Result<Self> {
        let (tx, rx) = channel();

        let mut watcher = RecommendedWatcher::new(tx, Config::default())
            .map_err(|e| RovueError::Generic(e.to_string()))?;

        for (path, mode) in watch_paths {
            if path.exists() {
                let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                watcher
                    .watch(&canonical, *mode)
                    .map_err(|e| RovueError::Generic(e.to_string()))?;
            }
        }

        std::thread::spawn(move || loop {
            match rx.recv() {
                Ok(Ok(event)) => {
                    for path in event.paths {
                        let filename = path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default();

                        // Ignore all hidden files and atomic temporary files (e.g. .tmp_*, .git, .DS_Store)
                        if filename.starts_with('.') {
                            continue;
                        }

                        let is_relevant_file = filename == "meta.yaml"
                            || filename == "init.luau"
                            || filename == "rovue.yaml";
                        let is_remove =
                            matches!(event.kind, EventKind::Remove(_)) || !path.exists();

                        let change_event = if is_remove {
                            Some(FileChangeEvent::Removed(path.clone()))
                        } else if matches!(event.kind, EventKind::Create(_)) {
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

                        if let Some(ev) = change_event {
                            let _ = sender.send(ev);
                        }
                    }
                }
                Ok(Err(_)) => {}
                Err(_) => break,
            }
        });

        Ok(Self { _watcher: watcher })
    }
}
