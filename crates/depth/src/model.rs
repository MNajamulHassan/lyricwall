//! Downloads and verifies the depth model.

use crate::DepthError;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Depth Anything V2 Small (Apache-2.0), full precision.
pub const MODEL_URL: &str =
    "https://huggingface.co/onnx-community/depth-anything-v2-small/resolve/main/onnx/model.onnx";
const MODEL_SHA256: &str = "afb6a5c28f3b6bf1618c6e43f02073ef9dfdc70e937502d51603e57b0a1df10c";
/// Part of every depth cache key, so a model change invalidates old depth maps.
pub const MODEL_ID: &str = "da2-small-fp32";
const FILE_NAME: &str = "depth-anything-v2-small.onnx";

/// Download progress in bytes; `total` is `None` if the server didn't send a length.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub done: u64,
    pub total: Option<u64>,
}

/// Returns the model path in `dir`, downloading and verifying it first if needed.
pub async fn ensure_model(
    dir: &Path,
    mut progress: impl FnMut(Progress),
) -> Result<PathBuf, DepthError> {
    let path = dir.join(FILE_NAME);
    if path.exists() {
        return Ok(path);
    }
    std::fs::create_dir_all(dir)?;
    tracing::info!("downloading depth model from {MODEL_URL}");
    let mut resp = reqwest::get(MODEL_URL).await?.error_for_status()?;
    let total = resp.content_length();
    let part = dir.join(format!("{FILE_NAME}.part"));
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    while let Some(chunk) = resp.chunk().await? {
        bytes.extend_from_slice(&chunk);
        progress(Progress {
            done: bytes.len() as u64,
            total,
        });
    }
    verify_sha256(&bytes, MODEL_SHA256)?;
    // Write then rename, so a crash never leaves a truncated model that looks valid.
    std::fs::write(&part, &bytes)?;
    std::fs::rename(&part, &path)?;
    Ok(path)
}

fn verify_sha256(bytes: &[u8], expected: &str) -> Result<(), DepthError> {
    let actual = hex(&Sha256::digest(bytes));
    if actual == expected {
        Ok(())
    } else {
        Err(DepthError::Checksum {
            expected: expected.into(),
            actual,
        })
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // SHA-256("abc") from FIPS 180-2.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn accepts_matching_checksum() {
        assert!(verify_sha256(b"abc", ABC).is_ok());
    }

    #[test]
    fn rejects_wrong_checksum() {
        let err = verify_sha256(b"abd", ABC).unwrap_err();
        assert!(matches!(err, DepthError::Checksum { .. }), "{err}");
    }
}
