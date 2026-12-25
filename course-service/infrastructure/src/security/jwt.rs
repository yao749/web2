use std::time::{Duration, SystemTime, UNIX_EPOCH};

use domain::error::{DomainError, DomainResult};
use domain::ports::{Claims, TokenIssuer};
use domain::user::{Role, UserId};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
struct JwtPayload {
    sub: String,
    role: String,
    /// 单设备登录会话 ID；旧 token 没有该字段时按空串处理
    #[serde(default)]
    sid: String,
    exp: usize,
    iat: usize,
}

/// JWT（HS256）签发与校验。
pub struct JwtIssuer {
    encoding: EncodingKey,
    decoding: DecodingKey,
    ttl_secs: u64,
}

impl JwtIssuer {
    pub fn new(secret: &str, ttl_hours: u64) -> Self {
        Self {
            encoding: EncodingKey::from_secret(secret.as_bytes()),
            decoding: DecodingKey::from_secret(secret.as_bytes()),
            ttl_secs: ttl_hours * 3600,
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::from_secs(0))
        .as_secs()
}

impl TokenIssuer for JwtIssuer {
    fn issue(&self, claims: &Claims) -> DomainResult<String> {
        self.issue_with_ttl(claims, self.ttl_secs)
    }

    fn issue_with_ttl(&self, claims: &Claims, ttl_secs: u64) -> DomainResult<String> {
        let iat = now_secs() as usize;
        let payload = JwtPayload {
            sub: claims.user_id.as_str().to_string(),
            role: claims.role.as_str().to_string(),
            sid: claims.session_id.clone(),
            exp: iat + ttl_secs.max(60) as usize,
            iat,
        };
        encode(&Header::new(Algorithm::HS256), &payload, &self.encoding)
            .map_err(|e| DomainError::internal(e.to_string()))
    }

    fn verify(&self, token: &str) -> DomainResult<Claims> {
        let data = decode::<JwtPayload>(token, &self.decoding, &Validation::new(Algorithm::HS256))
            .map_err(|_| DomainError::Unauthorized)?;
        Ok(Claims {
            user_id: UserId::new(&data.claims.sub)?,
            role: Role::parse(&data.claims.role)?,
            session_id: data.claims.sid,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "test-secret-0123456789abcdef0123456789abcdef";

    fn claims(sid: &str) -> Claims {
        Claims {
            user_id: UserId::new("20261096").unwrap(),
            role: Role::Student,
            session_id: sid.to_string(),
        }
    }

    #[test]
    fn issue_verify_roundtrip_carries_sid() {
        let iss = JwtIssuer::new(SECRET, 12);
        let token = iss.issue(&claims("sess-abc")).unwrap();
        let got = iss.verify(&token).unwrap();
        assert_eq!(got.user_id.as_str(), "20261096");
        assert_eq!(got.role, Role::Student);
        assert_eq!(got.session_id, "sess-abc");
    }

    #[test]
    fn legacy_token_without_sid_defaults_to_empty() {
        // 上线单设备登录前签发的旧 token 没有 sid 字段，必须按空串兼容放行
        let iss = JwtIssuer::new(SECRET, 12);
        let now = now_secs() as usize;
        let legacy = serde_json::json!({
            "sub": "teacher1", "role": "TEACHER", "exp": now + 3600, "iat": now
        });
        let token = encode(
            &Header::new(Algorithm::HS256),
            &legacy,
            &EncodingKey::from_secret(SECRET.as_bytes()),
        )
        .unwrap();
        let got = iss.verify(&token).unwrap();
        assert_eq!(got.session_id, "");
        assert_eq!(got.role, Role::Teacher);
    }

    #[test]
    fn wrong_secret_or_garbage_is_unauthorized() {
        let iss = JwtIssuer::new(SECRET, 12);
        let token = iss.issue(&claims("s")).unwrap();
        let other = JwtIssuer::new("another-secret-0123456789abcdef0123456789", 12);
        assert!(matches!(
            other.verify(&token),
            Err(DomainError::Unauthorized)
        ));
        assert!(matches!(
            iss.verify("not-a-jwt"),
            Err(DomainError::Unauthorized)
        ));
    }

    #[test]
    fn expired_token_is_unauthorized() {
        let iss = JwtIssuer::new(SECRET, 0); // ttl=0 → 立即过期
        let token = iss.issue(&claims("s")).unwrap();
        // Validation 默认有 60s leeway，这里手动构造一个早已过期的 payload
        let past = serde_json::json!({
            "sub": "20261096", "role": "STUDENT", "sid": "s", "exp": 1, "iat": 1
        });
        let expired = encode(
            &Header::new(Algorithm::HS256),
            &past,
            &EncodingKey::from_secret(SECRET.as_bytes()),
        )
        .unwrap();
        assert!(matches!(
            iss.verify(&expired),
            Err(DomainError::Unauthorized)
        ));
        let _ = token;
    }
}
