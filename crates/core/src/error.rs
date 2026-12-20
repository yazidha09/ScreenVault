use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("file error: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not read image: {0}")]
    Image(#[from] image::ImageError),
    #[error("text recognition failed: {0}")]
    Ocr(String),
    #[error("file not found: {}", .0.display())]
    Missing(PathBuf),
    /// A newer search replaced this one.
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn invalid<T>(msg: impl Into<String>) -> Result<T> {
    Err(Error::Invalid(msg.into()))
}
