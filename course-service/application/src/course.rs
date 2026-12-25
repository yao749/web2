use std::sync::Arc;

use chrono::Utc;
use domain::course::{Course, CourseId, CourseStat};
use domain::error::{DomainError, DomainResult};
use domain::file::{CourseFile, FileKind};
use domain::platform_capability_port::PlatformCapabilityRepository;
use domain::repository::{CourseFileRepository, CourseRepository};
use domain::user::{Role, TeacherAccount, UserId};

/// 课程用例：列表、详情、开设、修改、公开/隐藏。
pub struct CourseService {
    courses: Arc<dyn CourseRepository>,
    files: Arc<dyn CourseFileRepository>,
    qualifications: Arc<dyn PlatformCapabilityRepository>,
}

pub struct CourseSummary {
    pub course: Course,
    pub file_count: usize,
    pub file_size: i64,
    /// 课时数 / 参与学生数 / 最近上课时间（教师端侧栏展示用）
    pub stat: CourseStat,
}

pub struct CourseDetail {
    pub course: Course,
    pub files: Vec<CourseFile>,
}

/// 修改课程的入参（收敛散参数，避免超长签名）。
pub struct CourseUpdate<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    pub description: &'a str,
    pub interactive_url: Option<&'a str>,
    pub visible: Option<bool>,
    pub subject: Option<&'a str>,
}

pub struct CreateCourseCommand {
    pub title: String,
    /// 科目：数学、物理、信息技术……（空则按“其他”）
    pub subject: String,
    pub subtitle: String,
    pub description: String,
    pub interactive_url: Option<String>,
}

impl CourseService {
    pub fn new(
        courses: Arc<dyn CourseRepository>,
        files: Arc<dyn CourseFileRepository>,
        qualifications: Arc<dyn PlatformCapabilityRepository>,
    ) -> Self {
        Self {
            courses,
            files,
            qualifications,
        }
    }

    async fn assert_subject_qualified(
        &self,
        teacher: &TeacherAccount,
        subject: &str,
    ) -> DomainResult<()> {
        let normalized = Course::normalize_subject(subject)?;
        if teacher.role == Role::Admin
            || self
                .qualifications
                .has_subject(teacher.id.as_str(), &normalized)
                .await?
        {
            Ok(())
        } else {
            Err(DomainError::Forbidden)
        }
    }

    pub async fn my_courses(&self, teacher: &TeacherAccount) -> DomainResult<Vec<CourseSummary>> {
        let list = self.courses.list_by_teacher(&teacher.id).await?;
        let stats = self.courses.stats_by_teacher(&teacher.id).await?;
        let mut out = Vec::with_capacity(list.len());
        for course in list {
            let files = self.files.list_by_course(&course.id, false).await?;
            let stat = stats.get(course.id.as_str()).cloned().unwrap_or_default();
            out.push(CourseSummary {
                file_size: files.iter().map(|f| f.size).sum(),
                file_count: files.len(),
                stat,
                course,
            });
        }
        Ok(out)
    }

    pub async fn public_courses(&self) -> DomainResult<Vec<CourseSummary>> {
        let list = self.courses.list_public().await?;
        let mut out = Vec::with_capacity(list.len());
        for course in list {
            let files = self.files.list_by_course(&course.id, true).await?;
            out.push(CourseSummary {
                file_size: files.iter().map(|f| f.size).sum(),
                file_count: files.len(),
                stat: CourseStat::default(),
                course,
            });
        }
        Ok(out)
    }

    /// 学生视角：只返回公开课程里可见的课件。
    pub async fn public_detail(&self, id: &str) -> DomainResult<CourseDetail> {
        let cid = CourseId::new(id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .filter(|c| c.visible)
            .ok_or(DomainError::NotFound)?;
        let files = self.files.list_by_course(&cid, true).await?;
        Ok(CourseDetail { course, files })
    }

    /// 教师视角：自己的课，含隐藏课件。
    pub async fn teacher_detail(
        &self,
        teacher: &TeacherAccount,
        id: &str,
    ) -> DomainResult<CourseDetail> {
        let cid = CourseId::new(id)?;
        let course = self.owner_course(teacher, &cid).await?;
        let files = self.files.list_by_course(&cid, false).await?;
        Ok(CourseDetail { course, files })
    }

    pub async fn create(
        &self,
        teacher: &TeacherAccount,
        cmd: CreateCourseCommand,
    ) -> DomainResult<Course> {
        if !matches!(teacher.role, Role::Teacher | Role::Intern | Role::Admin) {
            return Err(DomainError::Forbidden);
        }
        self.assert_subject_qualified(teacher, &cmd.subject).await?;
        let id = CourseId::new(&new_id())?;
        let course = Course::create(
            id,
            UserId::new(teacher.id.as_str())?,
            &cmd.title,
            &cmd.subtitle,
            &cmd.description,
            cmd.interactive_url.as_deref(),
            &cmd.subject,
        )?;
        self.courses.insert(&course).await?;
        Ok(course)
    }

    pub async fn update(
        &self,
        teacher: &TeacherAccount,
        id: &str,
        p: CourseUpdate<'_>,
    ) -> DomainResult<Course> {
        let cid = CourseId::new(id)?;
        let mut course = self.owner_course(teacher, &cid).await?;
        course.rename(p.title, p.subtitle)?;
        if let Some(s) = p.subject {
            self.assert_subject_qualified(teacher, s).await?;
            course.set_subject(s)?;
        }
        course.description = p.description.trim().chars().take(500).collect();
        course.interactive_url = match p.interactive_url {
            Some(u) if !u.trim().is_empty() => {
                let u = u.trim();
                if !(u.starts_with("http://") || u.starts_with("https://")) {
                    return Err(DomainError::invalid(
                        "互动地址必须以 http:// 或 https:// 开头",
                    ));
                }
                Some(u.to_string())
            }
            _ => None,
        };
        if let Some(v) = p.visible {
            course.visible = v;
        }
        self.courses.update(&course).await?;
        Ok(course)
    }

    /// 删除课程（数据库级联由仓储在同一事务里做；磁盘文件由调用方先逐个删）。
    pub async fn delete_course(&self, teacher: &TeacherAccount, id: &str) -> DomainResult<()> {
        let cid = CourseId::new(id)?;
        self.owner_course(teacher, &cid).await?;
        self.courses.delete(&cid).await
    }

    pub async fn owner_course(
        &self,
        teacher: &TeacherAccount,
        id: &CourseId,
    ) -> DomainResult<Course> {
        let course = self.courses.find(id).await?.ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) && !matches!(teacher.role, Role::Admin) {
            return Err(DomainError::Forbidden);
        }
        Ok(course)
    }

    pub async fn default_kind(name: &str) -> FileKind {
        FileKind::from_name(name)
    }

    pub fn now() -> chrono::DateTime<chrono::Utc> {
        Utc::now()
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_string()
}
