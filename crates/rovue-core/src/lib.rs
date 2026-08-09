pub mod builder;
pub mod config;
pub mod dom;
pub mod parser;
pub mod protocol;
pub mod reflection;
pub mod server;
pub mod sourcemap;
pub mod sync;
pub mod watcher;
pub mod yaml;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum RovueError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("YAML serialization/deserialization error: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error("JSON serialization/deserialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Project configuration file not found at path: {0}")]
    ConfigNotFound(String),

    #[error("Instance metadata file missing or invalid: {0}")]
    InvalidMetaFile(String),

    #[error("Reflection error: {0}")]
    ReflectionError(String),

    #[error("Sync protocol error: {0}")]
    ProtocolError(String),

    #[error("Build error: {0}")]
    BuildError(String),

    #[error("Generic error: {0}")]
    Generic(String),
}

pub type Result<T> = std::result::Result<T, RovueError>;
