//! Route-independent authentication of the exact package and version.
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};

fn message(version: &str, filename: &str, size: u64, digest: &str) -> String {
    format!("StarDesk update v1\n{version}\n{filename}\n{size}\n{digest}\n")
}

fn valid(key: &str, data: &[u8], signature: &str) -> bool {
    let mut public = [0; 32];
    let mut sig = [0; 64];
    if STANDARD.decode_slice(key, &mut public) != Ok(public.len())
        || STANDARD.decode_slice(signature, &mut sig) != Ok(sig.len())
    {
        return false;
    }
    VerifyingKey::from_bytes(&public)
        .is_ok_and(|k| k.verify_strict(data, &Signature::from_bytes(&sig)).is_ok())
}

pub fn verify(version: &str, filename: &str, size: u64, digest: &str, signature: &str) -> bool {
    valid(
        include_str!("update-key.txt").trim(),
        message(version, filename, size, digest).as_bytes(),
        signature,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn binds_version_name_length_and_digest() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let public = STANDARD.encode(key.verifying_key().as_bytes());
        let data = message("1.2.3", "win.zip", 42, "1234");
        let sig = STANDARD.encode(key.sign(data.as_bytes()).to_bytes());
        assert!(valid(&public, data.as_bytes(), &sig));
        assert!(!verify("1.2.3", "win.zip", 42, "1234", &sig));
        for bad in [
            message("1.2.4", "win.zip", 42, "1234"),
            message("1.2.3", "mac.zip", 42, "1234"),
            message("1.2.3", "win.zip", 41, "1234"),
            message("1.2.3", "win.zip", 42, "1230"),
        ] {
            assert!(!valid(&public, bad.as_bytes(), &sig));
        }
        assert!(!valid(&public, data.as_bytes(), ""));
    }
}
