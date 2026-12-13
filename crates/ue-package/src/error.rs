use thiserror::Error;

/// Every parse failure carries the byte offset where it was detected.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PackageError {
    #[error("truncated at offset {offset}: needed {needed} more bytes")]
    Truncated { offset: usize, needed: usize },
    #[error("bad package magic 0x{0:08x}")]
    BadMagic(u32),
    #[error("unsupported package version {version} / licensee {licensee}")]
    UnsupportedVersion { version: u16, licensee: u16 },
    #[error("bad {what} index {value} at offset {offset}")]
    BadIndex {
        offset: usize,
        what: &'static str,
        value: i64,
    },
    #[error("bad string at offset {offset}")]
    BadString { offset: usize },
    #[error("invalid data at offset {offset}: {reason}")]
    Invalid { offset: usize, reason: String },
}

pub type Result<T> = std::result::Result<T, PackageError>;
