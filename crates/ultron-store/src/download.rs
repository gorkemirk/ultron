//! Verified file downloader with SHA-256 integrity checking and progress callbacks.
//! Used for optional on-demand packs (local Turkish voice models, Antigravity CLI).

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DownloadError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("HTTP status {0}")]
    Status(u16),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SHA-256 mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
}

#[derive(Debug, Clone, Copy)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// Downloads `url` to `dest` atomically, verifying `expected_sha256` (lowercase hex) when provided.
pub async fn download_verified(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<String, DownloadError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let client = reqwest::Client::builder()
        .user_agent(concat!("Ultron/", env!("CARGO_PKG_VERSION")))
        .build()?;
    let mut resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(DownloadError::Status(resp.status().as_u16()));
    }
    let total_bytes = resp.content_length();
    let part = dest.with_extension("part");
    let mut file = File::create(&part)?;
    let mut hasher = Sha256::new();
    let mut downloaded_bytes = 0u64;

    while let Some(bytes) = resp.chunk().await? {
        file.write_all(&bytes)?;
        hasher.update(&bytes);
        downloaded_bytes += bytes.len() as u64;
        on_progress(DownloadProgress {
            downloaded_bytes,
            total_bytes,
        });
    }
    file.flush()?;
    drop(file);

    let digest = hex_lower(&hasher.finalize());
    if let Some(expected) = expected_sha256
        && !digest.eq_ignore_ascii_case(expected.trim())
    {
        let _ = fs::remove_file(&part);
        return Err(DownloadError::ChecksumMismatch {
            expected: expected.to_owned(),
            actual: digest,
        });
    }

    fs::rename(&part, dest)?;
    Ok(digest)
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_lower(&hasher.finalize())
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
