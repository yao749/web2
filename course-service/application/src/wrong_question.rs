//! 错题本用例：学生按课程查看自己的错题、移除、自主录入。
//! 自动入本（课件/考试判错）由 DeckService / ExamService 在判分时写入，这里负责学生侧读写。
use std::sync::Arc;

use domain::deck::name_matches;
use domain::error::{DomainError, DomainResult};
use domain::repository::WrongQuestionRepository;
use domain::wrong_question::{
    NewWrongQuestion, WrongQuestion, MAX_ANSWER_CHARS, MAX_EXPLANATION_CHARS, MAX_MANUAL_OPTIONS,
    MAX_OPTION_CHARS, MAX_STEM_CHARS, SOURCE_MANUAL,
};

pub struct WrongQuestionService {
    repo: Arc<dyn WrongQuestionRepository>,
}

/// 学生自主录入一条错题的入参（题干必填，其余可空）。
pub struct ManualWrongQuestionInput {
    pub course_id: Option<String>,
    pub stem: String,
    pub options: Vec<String>,
    pub correct_answer: String,
    pub my_answer: String,
    pub explanation: String,
}

impl WrongQuestionService {
    pub fn new(repo: Arc<dyn WrongQuestionRepository>) -> Self {
        Self { repo }
    }

    /// 学生本人的错题列表（按课程过滤可选）；匿名通道提供姓名时必须与记录一致。
    pub async fn list(
        &self,
        student_key: &str,
        course_id: Option<&str>,
        expect_name: Option<&str>,
    ) -> DomainResult<Vec<WrongQuestion>> {
        let key = domain::deck::DeckAnswer::normalize_student_key(student_key);
        if key.is_empty() || key.chars().count() > domain::deck::DeckAnswer::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("学号格式不对"));
        }
        let rows = self.repo.list_active(&key, course_id).await?;
        // 匿名通道只凭学号不够：姓名必须与记录一致，防止枚举学号读走别人的错题本。
        if let Some(expect) = expect_name {
            if !rows.is_empty() && !rows.iter().all(|r| name_matches(expect, &r.student_name)) {
                return Err(DomainError::Forbidden);
            }
        }
        Ok(rows)
    }

    /// 学生自主录入：source=manual，题号由服务端生成，不参与自动统计。
    pub async fn add_manual(
        &self,
        student_key: &str,
        student_name: &str,
        input: ManualWrongQuestionInput,
    ) -> DomainResult<WrongQuestion> {
        let key = domain::deck::DeckAnswer::normalize_student_key(student_key);
        if key.is_empty() || key.chars().count() > domain::deck::DeckAnswer::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("学号格式不对"));
        }
        let name = student_name.trim().to_string();
        if name.is_empty() || name.chars().count() > domain::deck::DeckAnswer::MAX_STUDENT_NAME {
            return Err(DomainError::invalid("请填写 1~60 个字符的姓名"));
        }
        let stem = input.stem.trim().to_string();
        if stem.is_empty() || stem.chars().count() > MAX_STEM_CHARS {
            return Err(DomainError::invalid("请填写 1~8000 字的题干"));
        }
        let options: Vec<String> = input
            .options
            .into_iter()
            .map(|o| o.trim().to_string())
            .filter(|o| !o.is_empty())
            .collect();
        if options.len() > MAX_MANUAL_OPTIONS
            || options.iter().any(|o| o.chars().count() > MAX_OPTION_CHARS)
        {
            return Err(DomainError::invalid("选项最多 8 个，每个不超过 500 字"));
        }
        let correct_answer = input.correct_answer.trim().to_string();
        let my_answer = input.my_answer.trim().to_string();
        let explanation = input.explanation.trim().to_string();
        if correct_answer.chars().count() > MAX_ANSWER_CHARS
            || my_answer.chars().count() > MAX_ANSWER_CHARS
        {
            return Err(DomainError::invalid("答案内容过长"));
        }
        if explanation.chars().count() > MAX_EXPLANATION_CHARS {
            return Err(DomainError::invalid("解析最多 4000 字"));
        }
        let options_json = if options.is_empty() {
            None
        } else {
            Some(
                serde_json::to_string(&options)
                    .map_err(|e| DomainError::internal(e.to_string()))?,
            )
        };
        let row = NewWrongQuestion {
            student_key: key,
            student_name: name,
            course_id: input.course_id.filter(|c| !c.trim().is_empty()),
            source: SOURCE_MANUAL.to_string(),
            source_id: String::new(),
            question_id: format!("m-{}", uuid::Uuid::new_v4().simple()),
            q_type: "manual".to_string(),
            stem,
            options_json,
            correct_answer,
            explanation: if explanation.is_empty() {
                None
            } else {
                Some(explanation)
            },
            my_answer,
        };
        let id = self.repo.insert_manual(&row).await?;
        Ok(WrongQuestion {
            id,
            student_key: row.student_key,
            student_name: row.student_name,
            course_id: row.course_id,
            source: row.source,
            source_id: row.source_id,
            question_id: row.question_id,
            q_type: row.q_type,
            stem: row.stem,
            options_json: row.options_json,
            correct_answer: row.correct_answer,
            explanation: row.explanation,
            my_answer: row.my_answer,
            status: domain::wrong_question::STATUS_ACTIVE.to_string(),
            created_at: chrono::Utc::now(),
        })
    }

    /// 读取学生本人的一条有效错题（AI 讲解前校验归属，不返回已移除记录）。
    pub async fn get_for_student(&self, student_key: &str, id: i64) -> DomainResult<WrongQuestion> {
        let key = domain::deck::DeckAnswer::normalize_student_key(student_key);
        if key.is_empty() || key.chars().count() > domain::deck::DeckAnswer::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("学号格式不对"));
        }
        if id <= 0 {
            return Err(DomainError::invalid("错题编号无效"));
        }
        self.repo
            .list_active(&key, None)
            .await?
            .into_iter()
            .find(|q| q.id == id)
            .ok_or(DomainError::NotFound)
    }

    /// 学生从自己的错题本移除一条（标记 removed，不物理删除）。
    pub async fn remove(&self, student_key: &str, id: i64) -> DomainResult<()> {
        let key = domain::deck::DeckAnswer::normalize_student_key(student_key);
        if key.is_empty() {
            return Err(DomainError::invalid("学号格式不对"));
        }
        if self.repo.mark_removed(&key, id).await? {
            Ok(())
        } else {
            Err(DomainError::NotFound)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeRepo {
        rows: Mutex<Vec<WrongQuestion>>,
    }

    #[async_trait]
    impl WrongQuestionRepository for FakeRepo {
        async fn upsert_auto(&self, _rows: &[NewWrongQuestion]) -> DomainResult<u64> {
            Ok(0)
        }
        async fn list_active(
            &self,
            student_key: &str,
            course_id: Option<&str>,
        ) -> DomainResult<Vec<WrongQuestion>> {
            let rows = self.rows.lock().unwrap();
            Ok(rows
                .iter()
                .filter(|r| {
                    r.status == "active"
                        && r.student_key == student_key
                        && course_id
                            .map(|c| r.course_id.as_deref() == Some(c))
                            .unwrap_or(true)
                })
                .cloned()
                .collect())
        }
        async fn insert_manual(&self, row: &NewWrongQuestion) -> DomainResult<i64> {
            let mut rows = self.rows.lock().unwrap();
            let id = rows.len() as i64 + 1;
            rows.push(WrongQuestion {
                id,
                student_key: row.student_key.clone(),
                student_name: row.student_name.clone(),
                course_id: row.course_id.clone(),
                source: row.source.clone(),
                source_id: row.source_id.clone(),
                question_id: row.question_id.clone(),
                q_type: row.q_type.clone(),
                stem: row.stem.clone(),
                options_json: row.options_json.clone(),
                correct_answer: row.correct_answer.clone(),
                explanation: row.explanation.clone(),
                my_answer: row.my_answer.clone(),
                status: "active".to_string(),
                created_at: chrono::Utc::now(),
            });
            Ok(id)
        }
        async fn mark_removed(&self, student_key: &str, id: i64) -> DomainResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            if let Some(r) = rows
                .iter_mut()
                .find(|r| r.id == id && r.student_key == student_key && r.status == "active")
            {
                r.status = "removed".to_string();
                return Ok(true);
            }
            Ok(false)
        }
    }

    fn manual_input() -> ManualWrongQuestionInput {
        ManualWrongQuestionInput {
            course_id: Some("c1".into()),
            stem: "1+1=?".into(),
            options: vec!["1".into(), "2".into()],
            correct_answer: "2".into(),
            my_answer: "1".into(),
            explanation: String::new(),
        }
    }

    #[tokio::test]
    async fn manual_add_requires_stem_and_list_verifies_name_for_anonymous() {
        let svc = WrongQuestionService::new(Arc::new(FakeRepo::default()));
        let mut bad = manual_input();
        bad.stem = "   ".into();
        assert!(svc.add_manual("s001", "小明", bad).await.is_err());

        let added = svc
            .add_manual("s001", "小明", manual_input())
            .await
            .unwrap();
        assert_eq!(added.source, "manual");
        assert!(added.question_id.starts_with("m-"));

        let ok = svc.list("s001", Some("c1"), Some("小明")).await.unwrap();
        assert_eq!(ok.len(), 1);
        // 匿名通道姓名不符会被拒绝，避免枚举学号读走别人的错题本
        assert!(svc.list("s001", Some("c1"), Some("别人")).await.is_err());

        svc.remove("s001", added.id).await.unwrap();
        assert!(svc.list("s001", None, None).await.unwrap().is_empty());
        // 重复移除返回 NotFound
        assert!(svc.remove("s001", added.id).await.is_err());
    }

    #[tokio::test]
    async fn get_for_student_only_returns_own_active_item() {
        let repo = Arc::new(FakeRepo::default());
        repo.rows.lock().unwrap().push(WrongQuestion {
            id: 5,
            student_key: "20260101".into(),
            student_name: "小明".into(),
            course_id: Some("c1".into()),
            source: "manual".into(),
            source_id: String::new(),
            question_id: "q1".into(),
            q_type: "manual".into(),
            stem: "1+1=?".into(),
            options_json: None,
            correct_answer: "2".into(),
            explanation: None,
            my_answer: "3".into(),
            status: "active".into(),
            created_at: chrono::Utc::now(),
        });
        let svc = WrongQuestionService::new(repo);
        assert_eq!(svc.get_for_student("20260101", 5).await.unwrap().id, 5);
        assert!(matches!(
            svc.get_for_student("20260102", 5).await,
            Err(DomainError::NotFound)
        ));
        assert!(matches!(
            svc.get_for_student("20260101", 0).await,
            Err(DomainError::Invalid(_))
        ));
    }
}
