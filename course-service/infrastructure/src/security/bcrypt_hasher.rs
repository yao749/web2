use domain::error::{DomainError, DomainResult};
use domain::ports::PasswordHasher;
use domain::user::PasswordHash;

/// BCrypt 口令加密（与平台 Java 侧的 BCrypt 兼容）。
pub struct BcryptHasher {
    cost: u32,
}

impl BcryptHasher {
    pub fn new(cost: u32) -> Self {
        Self { cost }
    }
}

impl Default for BcryptHasher {
    fn default() -> Self {
        Self { cost: 10 }
    }
}

impl PasswordHasher for BcryptHasher {
    fn hash(&self, raw: &str) -> DomainResult<PasswordHash> {
        if raw.is_empty() {
            return Err(DomainError::invalid("口令不能为空"));
        }
        let hashed =
            bcrypt::hash(raw, self.cost).map_err(|e| DomainError::internal(e.to_string()))?;
        Ok(PasswordHash::from_raw(hashed))
    }

    fn verify(&self, raw: &str, hashed: &PasswordHash) -> bool {
        bcrypt::verify(raw, hashed.as_str()).unwrap_or(false)
    }
}
