//! 高熵设备密钥指纹：SHA-256 小写十六进制。
//! 设备密钥是 32 位随机串，不是用户口令，因此不需要 bcrypt/SM3 这类慢哈希。

use domain::ports::SecretFingerprint;
use sha2::{Digest, Sha256};

pub struct Sha256Fingerprint;

impl SecretFingerprint for Sha256Fingerprint {
    fn fingerprint(&self, raw: &str) -> String {
        let mut h = Sha256::new();
        h.update(raw.trim().as_bytes());
        hex::encode(h.finalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_lowercase_sha256() {
        let f = Sha256Fingerprint;
        let a = f.fingerprint("0123456789abcdef0123456789abcdef");
        let b = f.fingerprint(" 0123456789abcdef0123456789abcdef ");
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);
        assert!(a
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }
}
