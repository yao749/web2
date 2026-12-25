use crate::error::{DomainError, DomainResult};
use crate::user::UserId;
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemId(i64);

impl ProblemId {
    pub fn new(value: i64) -> DomainResult<Self> {
        if value <= 0 {
            return Err(DomainError::invalid("题目编号无效"));
        }
        Ok(Self(value))
    }
    pub fn get(&self) -> i64 {
        self.0
    }
}

#[derive(Debug, Clone)]
pub struct ProgrammingProblem {
    pub id: ProblemId,
    pub title: String,
    pub description: Option<String>,
    pub difficulty: i8,
    pub time_limit_ms: i32,
    pub memory_limit_mb: i32,
    pub language_key: String,
    pub is_public: bool,
    pub creator_id: UserId,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewProgrammingProblem {
    pub title: String,
    pub description: Option<String>,
    pub difficulty: i8,
    pub time_limit_ms: i32,
    pub memory_limit_mb: i32,
    pub language_key: String,
    pub is_public: bool,
}

impl NewProgrammingProblem {
    pub fn validate(self) -> DomainResult<Self> {
        let title = self.title.trim();
        if title.is_empty() || title.chars().count() > 200 {
            return Err(DomainError::invalid("题目标题不能为空且不能超过 200 字"));
        }
        if !(1..=3).contains(&self.difficulty) {
            return Err(DomainError::invalid("难度只能是 1/2/3"));
        }
        if !(1..=60_000).contains(&self.time_limit_ms) {
            return Err(DomainError::invalid("时间限制需在 1~60000 ms"));
        }
        if !(1..=4096).contains(&self.memory_limit_mb) {
            return Err(DomainError::invalid("内存限制需在 1~4096 MB"));
        }
        let language = self.language_key.trim().to_ascii_lowercase();
        if language.is_empty()
            || language.len() > 32
            || !language
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
        {
            return Err(DomainError::invalid("编程语言标识无效"));
        }
        let description = self.description.map(|s| s.trim().to_string());
        if description
            .as_ref()
            .is_some_and(|s| s.chars().count() > 50_000)
        {
            return Err(DomainError::invalid("题目描述过长"));
        }
        Ok(Self {
            title: title.to_string(),
            language_key: language,
            description,
            ..self
        })
    }
}

#[derive(Debug, Clone)]
pub struct ProgrammingProblemSummary {
    pub id: ProblemId,
    pub title: String,
    pub description: Option<String>,
    pub difficulty: i8,
    pub time_limit_ms: i32,
    pub memory_limit_mb: i32,
    pub language_key: String,
    pub creator_id: UserId,
    pub created_at: DateTime<Utc>,
    /// 学生视角下该题所属的本人课程；教师题库列表为 `None`。
    /// 提交时服务端仍会重新校验课程、班级和分配关系，不能只信任该值。
    pub course_id: Option<String>,
}

/// A sample is explicitly displayable; private judge data never implements Serialize.
#[derive(Debug, Clone)]
pub struct ProgrammingTestCase {
    pub input: String,
    pub expected_output: String,
    pub score: i32,
    pub is_sample: bool,
}

#[derive(Debug, Clone)]
pub struct ProgrammingSample {
    pub input: String,
    pub expected_output: String,
}

pub fn validate_test_cases(
    cases: Vec<ProgrammingTestCase>,
) -> DomainResult<Vec<ProgrammingTestCase>> {
    // worker 默认 JUDGE_MAX_CASES=64，超过即拒绝，禁止静默截断导致漏判。
    if cases.len() > 64 {
        return Err(DomainError::invalid("最多 64 个测试点"));
    }
    let mut total_bytes = 0usize;
    for case in &cases {
        if !(0..=100).contains(&case.score)
            || case.input.len() > 262_144
            || case.expected_output.len() > 262_144
        {
            return Err(DomainError::invalid("测试点分值或数据大小超限"));
        }
        total_bytes += case.input.len() + case.expected_output.len();
    }
    if total_bytes > 1_048_576 {
        return Err(DomainError::invalid("测试点数据合计最多 1 MiB"));
    }
    // Preserve whitespace exactly: input/output are judge data, not prose.
    Ok(cases)
}

/// A practice submission uses platform identity and a client-generated retry key.
/// Source bytes are preserved; judge inputs/expected outputs are never part of this view.
#[derive(Debug, Clone)]
pub struct NewProgrammingSubmission {
    pub problem_id: ProblemId,
    pub course_id: String,
    pub request_key: String,
    pub language_key: String,
    pub source_code: String,
}

impl NewProgrammingSubmission {
    pub fn validate(self) -> DomainResult<Self> {
        for (value, max) in [(&self.course_id, 32), (&self.request_key, 64)] {
            if value.is_empty()
                || value.len() > max
                || !value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            {
                return Err(DomainError::invalid("课程编号或提交请求编号无效"));
            }
        }
        if !matches!(self.language_key.as_str(), "cpp" | "c" | "java" | "python") {
            return Err(DomainError::invalid("仅支持 cpp、c、java、python"));
        }
        if self.source_code.trim().is_empty()
            || self.source_code.len() > 65_536
            || self.source_code.contains('\0')
        {
            return Err(DomainError::invalid(
                "代码不能为空，最多 64 KiB 且不能包含 NUL",
            ));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgrammingCaseResult {
    pub case_no: i32,
    pub status: String,
    pub exec_time_ms: i32,
    pub exec_memory_kb: i32,
    pub score: i32,
}

#[derive(Debug, Clone)]
pub struct ProgrammingSubmissionView {
    pub submission_id: i64,
    pub problem_id: i64,
    pub course_id: String,
    pub language_key: String,
    pub status: String,
    pub score: i32,
    pub total: i32,
    pub created_at: DateTime<Utc>,
    /// 编译/运行错误信息；只对提交本人可见，不含测试点期望输出。
    pub compile_log: Option<String>,
    /// 逐测试点结果，仅含序号、状态、耗时、内存和得分，不含输入与期望输出。
    pub cases: Vec<ProgrammingCaseResult>,
}

#[cfg(test)]
mod submission_tests {
    use super::*;
    fn submission() -> NewProgrammingSubmission {
        NewProgrammingSubmission {
            problem_id: ProblemId::new(1).unwrap(),
            course_id: "course-1".into(),
            request_key: "retry-1".into(),
            language_key: "cpp".into(),
            source_code: " int main() {}\n".into(),
        }
    }
    #[test]
    fn submission_preserves_code_and_rejects_invalid_bounds() {
        assert_eq!(
            submission().validate().unwrap().source_code,
            " int main() {}\n"
        );
        assert_eq!(
            NewProgrammingSubmission {
                language_key: "c".into(),
                ..submission()
            }
            .validate()
            .unwrap()
            .language_key,
            "c"
        );
        for code in [" ".into(), "x".repeat(65_537), "bad\0source".into()] {
            assert!(NewProgrammingSubmission {
                source_code: code,
                ..submission()
            }
            .validate()
            .is_err());
        }
        for language in ["CPP", "sh", "../../python"] {
            assert!(NewProgrammingSubmission {
                language_key: language.into(),
                ..submission()
            }
            .validate()
            .is_err());
        }
        for key in ["", "../retry", "key with space"] {
            assert!(NewProgrammingSubmission {
                request_key: key.into(),
                ..submission()
            }
            .validate()
            .is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> NewProgrammingProblem {
        NewProgrammingProblem {
            title: "求和".into(),
            description: None,
            difficulty: 1,
            time_limit_ms: 1000,
            memory_limit_mb: 256,
            language_key: "cpp".into(),
            is_public: false,
        }
    }

    #[test]
    fn test_case_bounds_preserve_exact_bytes() {
        let case = ProgrammingTestCase {
            input: " 1 \\n".into(),
            expected_output: " 1\\n".into(),
            score: 100,
            is_sample: false,
        };
        let accepted = validate_test_cases(vec![case.clone()]).unwrap();
        assert_eq!(accepted[0].input, " 1 \\n");
        assert!(validate_test_cases(vec![case.clone(); 101]).is_err());
        assert!(validate_test_cases(vec![ProgrammingTestCase {
            input: "x".repeat(262_145),
            ..case.clone()
        }])
        .is_err());
        assert!(validate_test_cases(vec![ProgrammingTestCase { score: -1, ..case }]).is_err());
    }

    #[test]
    fn rejects_invalid_ids_and_resource_limits() {
        assert!(ProblemId::new(0).is_err());
        assert!(ProblemId::new(-1).is_err());
        assert_eq!(ProblemId::new(1).unwrap().get(), 1);
        for difficulty in [0, 4] {
            assert!(NewProgrammingProblem {
                difficulty,
                ..draft()
            }
            .validate()
            .is_err());
        }
        for time_limit_ms in [0, 60_001] {
            assert!(NewProgrammingProblem {
                time_limit_ms,
                ..draft()
            }
            .validate()
            .is_err());
        }
        for memory_limit_mb in [0, 4097] {
            assert!(NewProgrammingProblem {
                memory_limit_mb,
                ..draft()
            }
            .validate()
            .is_err());
        }
    }

    #[test]
    fn test_case_count_matches_worker_limit() {
        let case = ProgrammingTestCase {
            input: "".into(),
            expected_output: "".into(),
            score: 1,
            is_sample: false,
        };
        assert!(validate_test_cases(vec![case.clone(); 64]).is_ok());
        assert!(validate_test_cases(vec![case; 65]).is_err());
    }

    #[test]
    fn rejects_oversized_content_and_invalid_language_keys() {
        assert!(NewProgrammingProblem {
            title: "题".repeat(201),
            ..draft()
        }
        .validate()
        .is_err());
        assert!(NewProgrammingProblem {
            description: Some("字".repeat(50_001)),
            ..draft()
        }
        .validate()
        .is_err());
        for language_key in ["", "../cpp", "c++", "python 3", "中文"] {
            assert!(NewProgrammingProblem {
                language_key: language_key.into(),
                ..draft()
            }
            .validate()
            .is_err());
        }
    }

    #[test]
    fn validates_problem_bounds_and_normalizes_language() {
        let valid = NewProgrammingProblem {
            title: " Hello ".into(),
            description: Some(" desc ".into()),
            difficulty: 2,
            time_limit_ms: 1000,
            memory_limit_mb: 256,
            language_key: " CPP ".into(),
            is_public: false,
        }
        .validate()
        .unwrap();
        assert_eq!(valid.title, "Hello");
        assert_eq!(valid.language_key, "cpp");
        assert!(NewProgrammingProblem {
            title: " ".into(),
            description: None,
            difficulty: 2,
            time_limit_ms: 1000,
            memory_limit_mb: 256,
            language_key: "cpp".into(),
            is_public: false
        }
        .validate()
        .is_err());
    }
}
