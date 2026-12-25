use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// 实习生转正或续期申请。转正批准后取消使用期限；续期批准后采用管理员确认的到期日。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InternRequestKind {
    Convert,
    Renew,
}

impl InternRequestKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Convert => "CONVERT",
            Self::Renew => "RENEW",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct InternRequest {
    pub id: i64,
    pub user_id: String,
    pub real_name: String,
    pub school: String,
    pub kind: InternRequestKind,
    pub reason: String,
    pub requested_expires_at: Option<DateTime<Utc>>,
    pub current_expires_at: Option<DateTime<Utc>>,
    pub approved_expires_at: Option<DateTime<Utc>>,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub review_note: Option<String>,
}
