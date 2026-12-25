#![forbid(unsafe_code)]
//! 第五章五子棋配对用例：权限校验、名册准入、邀请/回应/落子的编排。
//!
//! 业务规则与状态迁移在 `domain::gomoku`，持久化在基础设施层实现的 `GomokuRepository`；
//! 这里只做“谁能操作、按什么顺序调用”的用例编排。

use std::sync::Arc;

use domain::error::{DomainError, DomainResult};
use domain::gomoku::{self, GomokuRepository, GomokuSnapshot, PairState, RosterEntry};
use domain::user::{Role, TeacherAccount};

pub struct GomokuService {
    repo: Arc<dyn GomokuRepository>,
}

impl GomokuService {
    pub fn new(repo: Arc<dyn GomokuRepository>) -> Self {
        Self { repo }
    }

    fn ensure_student(account: &TeacherAccount) -> DomainResult<()> {
        if account.role != Role::Student {
            return Err(DomainError::invalid("请使用学生账号进入五子棋"));
        }
        Ok(())
    }

    async fn ensure_member(&self, course_id: &str, account_id: &str) -> DomainResult<()> {
        if !self.repo.is_roster_member(course_id, account_id).await? {
            return Err(DomainError::invalid("只有本课程学生可以配对"));
        }
        Ok(())
    }

    /// 读取当前账号的五子棋首页快照：可邀请的同学名册（不含自己）、配对对象、收到的邀请与当前棋局。
    pub async fn state(
        &self,
        account: &TeacherAccount,
        course_id: &str,
        material_id: &str,
    ) -> DomainResult<GomokuSnapshot> {
        Self::ensure_student(account)?;
        let me = account.id.as_str();
        self.ensure_member(course_id, me).await?;
        let state = self.repo.read_state(course_id, material_id, me).await?;
        let roster: Vec<RosterEntry> = self
            .repo
            .roster_names(course_id)
            .await?
            .into_iter()
            .filter(|entry| entry.account != me)
            .collect();
        Ok(GomokuSnapshot {
            account: me.to_string(),
            name: account.real_name.clone(),
            roster,
            partner: state.partner_of(me).to_string(),
            invites: state.incoming_invites(me),
            game: state.game_of(me).cloned(),
        })
    }

    /// 邀请同学配对：双方都必须是本课程在册学生，且都尚未完成配对。
    pub async fn invite(
        &self,
        account: &TeacherAccount,
        course_id: &str,
        material_id: &str,
        target: &str,
    ) -> DomainResult<()> {
        if account.role != Role::Student || !gomoku::valid_account(target) {
            return Err(DomainError::invalid("配对账号无效"));
        }
        let me = account.id.as_str();
        if me == target {
            return Err(DomainError::invalid("不能邀请自己"));
        }
        self.ensure_member(course_id, me).await?;
        self.ensure_member(course_id, target).await?;
        let mine = self.repo.read_state(course_id, material_id, me).await?;
        if mine.is_paired(me) {
            return Err(DomainError::invalid("你已经完成配对，不能再邀请其他人"));
        }
        let now = chrono::Utc::now().timestamp();
        let accounts = vec![me.to_string(), target.to_string()];
        self.repo
            .mutate_state(course_id, material_id, &accounts, &move |state| {
                // 事务内按最新状态复核配对情况并写入邀请。
                gomoku::invite(state, me, target, now)
            })
            .await?;
        Ok(())
    }

    /// 回应收到的邀请：`accept = true` 建立配对并开新局，拒绝只撤掉邀请。
    pub async fn respond(
        &self,
        account: &TeacherAccount,
        course_id: &str,
        material_id: &str,
        from: &str,
        accept: bool,
    ) -> DomainResult<bool> {
        if account.role != Role::Student || !gomoku::valid_account(from) {
            return Err(DomainError::invalid("配对账号无效"));
        }
        let me = account.id.as_str();
        self.ensure_member(course_id, me).await?;
        self.ensure_member(course_id, from).await?;
        let now = chrono::Utc::now().timestamp();
        let accounts = vec![me.to_string(), from.to_string()];
        self.repo
            .mutate_state(course_id, material_id, &accounts, &move |state| {
                gomoku::respond(state, me, from, accept, now)
            })
            .await?;
        Ok(accept)
    }

    /// 落子：只有已配对的学生可以对当前对局落子，最终返回更新后的合并状态。
    pub async fn play(
        &self,
        account: &TeacherAccount,
        course_id: &str,
        material_id: &str,
        index: usize,
    ) -> DomainResult<PairState> {
        if account.role != Role::Student || index >= gomoku::CELLS {
            return Err(DomainError::invalid("落子位置无效"));
        }
        let me = account.id.as_str();
        self.ensure_member(course_id, me).await?;
        let mine = self.repo.read_state(course_id, material_id, me).await?;
        let partner = mine.partner_of(me).to_string();
        if partner.is_empty() {
            return Err(DomainError::invalid("请先完成配对"));
        }
        let accounts = vec![me.to_string(), partner];
        self.repo
            .mutate_state(course_id, material_id, &accounts, &move |state| {
                gomoku::play(state, me, index)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use domain::gomoku::GomokuRepository;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// 内存仓储：只验证服务编排与领域规则联动，不依赖数据库。
    struct MemGomoku {
        roster: Vec<RosterEntry>,
        rows: Mutex<HashMap<(String, String), PairState>>,
    }

    impl MemGomoku {
        fn new(accounts: &[(&str, &str)]) -> Self {
            Self {
                roster: accounts
                    .iter()
                    .map(|(account, name)| RosterEntry {
                        account: (*account).to_string(),
                        name: (*name).to_string(),
                    })
                    .collect(),
                rows: Mutex::new(HashMap::new()),
            }
        }
    }

    #[async_trait]
    impl GomokuRepository for MemGomoku {
        async fn roster_names(&self, _course_id: &str) -> DomainResult<Vec<RosterEntry>> {
            Ok(self.roster.clone())
        }

        async fn is_roster_member(&self, _course_id: &str, account_id: &str) -> DomainResult<bool> {
            Ok(self.roster.iter().any(|r| r.account == account_id))
        }

        async fn read_state(
            &self,
            course_id: &str,
            material_id: &str,
            account_id: &str,
        ) -> DomainResult<PairState> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&(course_id.to_string(), format!("{material_id}:{account_id}")))
                .cloned()
                .unwrap_or_default())
        }

        async fn mutate_state(
            &self,
            course_id: &str,
            material_id: &str,
            accounts: &[String],
            mutate: &(dyn for<'s> Fn(&'s mut PairState) -> DomainResult<()> + Send + Sync),
        ) -> DomainResult<PairState> {
            let mut keys = accounts.to_vec();
            keys.sort();
            keys.dedup();
            let mut guard = self.rows.lock().unwrap();
            let mut merged = PairState::default();
            for account in &keys {
                let key = (course_id.to_string(), format!("{material_id}:{account}"));
                if let Some(row) = guard.get(&key) {
                    merged.merge_from(row);
                }
            }
            mutate(&mut merged)?;
            for account in &keys {
                guard.insert(
                    (course_id.to_string(), format!("{material_id}:{account}")),
                    merged.clone(),
                );
            }
            Ok(merged)
        }
    }

    fn account(id: &str, role: Role) -> TeacherAccount {
        TeacherAccount {
            id: domain::user::UserId::new(id).unwrap(),
            real_name: "测试".to_string(),
            school: String::new(),
            role,
            password_hash: domain::user::PasswordHash::from_raw(String::new()),
            approval: domain::user::ApprovalStatus::Approved,
            locked_until: None,
            active_session_id: None,
            email: None,
            email_verified: false,
            access_expires_at: None,
            account_closed: false,
        }
    }

    #[tokio::test]
    async fn pairing_and_moving_runs_through_service() {
        let repo = Arc::new(MemGomoku::new(&[
            ("20260101", "学生01"),
            ("20260102", "学生02"),
            ("20260103", "学生03"),
        ]));
        let service = GomokuService::new(repo);
        let a = account("20260101", Role::Student);
        let b = account("20260102", Role::Student);
        let outsider = account("20269999", Role::Student);

        // 非本课程学生不能进入
        assert!(service.state(&outsider, "c1", "m1").await.is_err());
        // 教师账号不能进入五子棋
        assert!(service
            .state(&account("t10003", Role::Teacher), "c1", "m1")
            .await
            .is_err());

        service.invite(&a, "c1", "m1", "20260102").await.unwrap();
        let snap = service.state(&b, "c1", "m1").await.unwrap();
        assert_eq!(snap.invites, vec!["20260101".to_string()]);
        assert_eq!(snap.roster.len(), 2);

        service
            .respond(&b, "c1", "m1", "20260101", true)
            .await
            .unwrap();
        let snap = service.state(&a, "c1", "m1").await.unwrap();
        assert_eq!(snap.partner, "20260102");
        assert!(snap.game.is_some());

        // 先手 20260101 落子，后手 20260102 不能抢下
        assert!(service.play(&b, "c1", "m1", 0).await.is_err());
        let updated = service.play(&a, "c1", "m1", 40).await.unwrap();
        assert_eq!(updated.game_of("20260101").unwrap().moves.len(), 1);
        // 已配对后不能再邀请第三人
        assert!(service.invite(&a, "c1", "m1", "20260103").await.is_err());
    }
}
