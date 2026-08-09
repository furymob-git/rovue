use crate::{Result, RovueError};
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;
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
    pub fn start_watching(
        watch_paths: &[PathBuf],
        sender: tokio_mpsc::UnboundedSender<FileChangeEvent>,
    ) -> Result<Self> {
        let (tx, rx) = channel();

        let mut watcher = RecommendedWatcher::new(tx, Config::default())
            .map_err(|e| RovueError::Generic(e.to_string()))?;

        for path in watch_paths {
            if path.exists() {
                watcher
                    .watch(path, RecursiveMode::Recursive)
                    .map_err(|e| RovueError::Generic(e.to_string()))?;
            }
        }

        std::thread::spawn(move || loop {
            match rx.recv() {
                Ok(Ok(event)) => {
                    let should_process = event.paths.iter().any(|p| {
                        let filename = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();
                        filename == "meta.yaml" || filename == "init.luau" || filename == "rovue.yaml"
                    });

                    if !should_process {
                        continue;
                    }

                    for path in event.paths {
                        let change_event = match event.kind {
                            EventKind::Create(_) => FileChangeEvent::Created(path),
                            EventKind::Modify(_) => FileChangeEvent::Modified(path),
                            EventKind::Remove(_) => FileChangeEvent::Removed(path),
                            _ => continue,
                        };
                        let _ = sender.send(change_event);
                    }
                }
                Ok(Err(_)) => {}
                Err(_) => break,
            }
        });

        Ok(Self { _watcher: watcher })
    }
}
