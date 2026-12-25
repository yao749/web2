use domain::error::{DomainError, DomainResult};
use domain::ports::PasswordHasher;
use domain::user::PasswordHash;
use sm3::{Digest, Sm3};

/// 国密 SM3 口令哈希（带随机盐 + 迭代），也兼容历史 BCrypt 串的校验。
///
/// 存储格式：`$sm3$<迭代次数>$<salt_hex>$<digest_hex>`
/// 校验顺序：
///   1) 串以 `$sm3$` 开头 → 用国密 SM3 重新推导比对；
///   2) 否则当 BCrypt 串处理（老账号不改密码也能登录，登录后可重新哈希）。
pub struct Sm3Hasher {
    iterations: u32,
}

impl Sm3Hasher {
    pub fn new(iterations: u32) -> Self {
        Self {
            iterations: iterations.max(1000),
        }
    }

    fn derive(password: &str, salt: &[u8], iterations: u32) -> String {
        let mut digest = Sm3::new();
        digest.update(password.as_bytes());
        digest.update(salt);
        let mut out = digest.finalize();
        for _ in 1..iterations {
            let mut d = Sm3::new();
            d.update(out);
            d.update(password.as_bytes());
            d.update(salt);
            out = d.finalize();
        }
        hex::encode(out)
    }

    fn parse(hashed: &str) -> Option<(u32, Vec<u8>, String)> {
        let rest = hashed.strip_prefix("$sm3$")?;
        let mut parts = rest.split('$');
        let iter: u32 = parts.next()?.parse().ok()?;
        let salt = hex::decode(parts.next()?).ok()?;
        let digest = parts.next()?.to_string();
        if digest.is_empty() {
            return None;
        }
        Some((iter, salt, digest))
    }
}

impl Default for Sm3Hasher {
    fn default() -> Self {
        // 10 万轮拉高快哈希的暴力破解成本；轮数写进串里，旧串按原轮数校验
        Self::new(100_000)
    }
}

/// 常量时间比较，避免时序侧信道
fn ct_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

impl PasswordHasher for Sm3Hasher {
    fn hash(&self, raw: &str) -> DomainResult<PasswordHash> {
        if raw.is_empty() {
            return Err(DomainError::invalid("口令不能为空"));
        }
        // 16 字节随机盐：直接取 UUIDv4 的原始字节（122 位熵），
        // 不要取 hex 字符串的字节（那样每个字节只有 4 位熵）
        let salt: Vec<u8> = uuid::Uuid::new_v4().as_bytes().to_vec();
        let digest = Self::derive(raw, &salt, self.iterations);
        Ok(PasswordHash::from_raw(format!(
            "$sm3${}${}${}",
            self.iterations,
            hex::encode(&salt),
            digest
        )))
    }

    fn verify(&self, raw: &str, hashed: &PasswordHash) -> bool {
        // SM3 库存口令达到密码学哈希的上限后拒绝验证，避免畸形记录触发过大 CPU 消耗。
        match Self::parse(hashed.as_str()) {
            Some((iterations, salt, expected)) => {
                // 迭代次数以存储串为准，但夹到安全区间：防畸形/被篡改串用超大轮数
                // 造成登录 CPU DoS，或超小轮数弱化哈希（服务端写入恒 ≥1000）
                if !(1000..=1_000_000).contains(&iterations)
                    || salt.is_empty()
                    || expected.len() != 64
                {
                    return false;
                }
                ct_eq(&Self::derive(raw, &salt, iterations), &expected)
            }
            // 兼容历史 BCrypt 账号
            None => bcrypt::verify(raw, hashed.as_str()).unwrap_or(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Sm3Hasher;
    use domain::ports::PasswordHasher;
    use domain::user::PasswordHash;

    #[test]
    fn verifies_shared_java_sm3_vector() {
        let hasher = Sm3Hasher::default();
        let encoded = PasswordHash::from_raw(
            "$sm3$1000$00112233445566778899aabbccddeeff$e20fb6338127ece8520289d60baab8b0422e45c180f6c7a0e64adad98d04d891".to_string(),
        );
        assert!(hasher.verify("Platform测试123!", &encoded));
        assert!(!hasher.verify("wrong", &encoded));
    }

    #[test]
    fn rejects_invalid_salt_digest_and_iteration_cost() {
        let hasher = Sm3Hasher::default();
        for encoded in [
            "$sm3$999$00112233445566778899aabbccddeeff$e20fb6338127ece8520289d60baab8b0422e45c180f6c7a0e64adad98d04d891",
            "$sm3$1000$$e20fb6338127ece8520289d60baab8b0422e45c180f6c7a0e64adad98d04d891",
            "$sm3$1000$00112233445566778899aabbccddeeff$deadbeef",
            "$sm3$1000001$00112233445566778899aabbccddeeff$e20fb6338127ece8520289d60baab8b0422e45c180f6c7a0e64adad98d04d891",
        ] {
            assert!(!hasher.verify("Platform测试123!", &PasswordHash::from_raw(encoded.to_string())));
        }
    }
}
