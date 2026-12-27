//! Ed25519 signed update verification and atomic exe rollback helpers (F10).
//!
//! Uses `ring::signature::ED25519` so portable updates verify cryptographic signatures before
//! swapping `ultron.exe` (keeping a `.bak` rollback copy).

use std::fs;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    pub download_url: String,
    pub sha256: String,
    /// Base64-encoded 64-byte Ed25519 signature over `"{version}:{sha256}"`.
    pub signature_b64: String,
}

/// Verifies an Ed25519 signature over `payload` using a raw 32-byte Ed25519 public key.
pub fn verify_ed25519(public_key_32: &[u8], payload: &[u8], signature_b64: &str) -> bool {
    let Ok(sig) = BASE64.decode(signature_b64.as_bytes()) else {
        return false;
    };
    UnparsedPublicKey::new(&ED25519, public_key_32)
        .verify(payload, &sig)
        .is_ok()
}

/// Verifies an [`UpdateManifest`] against a trusted 32-byte Ed25519 release public key.
#[allow(dead_code)]
pub fn verify_manifest(public_key_32: &[u8], manifest: &UpdateManifest) -> bool {
    let msg = format!("{}:{}", manifest.version, manifest.sha256);
    verify_ed25519(public_key_32, msg.as_bytes(), &manifest.signature_b64)
}

/// Performs an atomic-style swap with `.bak` backup so rollback is always possible if the new
/// binary fails its post-update health check.
#[allow(dead_code)]
pub fn stage_swap_with_backup(current_exe: &Path, new_exe: &Path) -> Result<(), String> {
    let backup = current_exe.with_extension("exe.bak");
    let _ = fs::remove_file(&backup);
    fs::rename(current_exe, &backup).map_err(|e| format!("backup rename failed: {e}"))?;
    if let Err(err) = fs::rename(new_exe, current_exe) {
        let _ = fs::rename(&backup, current_exe);
        return Err(format!("new exe install failed (rolled back): {err}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn verifies_valid_ed25519_manifest_and_rejects_tampered_sha256() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();

        let payload = b"0.2.0:deadbeef";
        let sig = kp.sign(payload);
        let manifest = UpdateManifest {
            version: "0.2.0".to_owned(),
            download_url: "https://example.com/ultron.exe".to_owned(),
            sha256: "deadbeef".to_owned(),
            signature_b64: BASE64.encode(sig.as_ref()),
        };

        assert!(verify_manifest(kp.public_key().as_ref(), &manifest));

        let mut tampered = manifest.clone();
        tampered.sha256 = "cafebabe".to_owned();
        assert!(!verify_manifest(kp.public_key().as_ref(), &tampered));
    }

    #[test]
    fn swaps_binary_and_keeps_rollback_backup() {
        let dir = std::env::temp_dir().join(format!("ultron-upd-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let cur = dir.join("ultron.exe");
        let next = dir.join("ultron.new.exe");
        fs::write(&cur, b"old-bin").unwrap();
        fs::write(&next, b"new-bin").unwrap();

        stage_swap_with_backup(&cur, &next).unwrap();
        assert_eq!(fs::read(&cur).unwrap(), b"new-bin");
        assert_eq!(fs::read(cur.with_extension("exe.bak")).unwrap(), b"old-bin");
        let _ = fs::remove_dir_all(&dir);
    }
}
