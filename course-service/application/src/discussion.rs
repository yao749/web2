use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::deck::StudentInfo;
use chrono::Utc;
use domain::course::CourseId;
use domain::discussion::{DiscussionMessage, QuestionRef};
use domain::error::{DomainError, DomainResult};
use domain::repository::{CourseRepository, DiscussionRepository, RosterRepository};
use domain::user::TeacherAccount;

/// 渲染用的一条发言：消息本体 + 赞数 + 当前学生是否点过赞
#[derive(Debug, Clone)]
pub struct MessageView {
    pub message: DiscussionMessage,
    pub likes: i64,
    pub liked_by_me: bool,
}

/// 讨论区读写在应用层：开关存在课程实体上，消息与点赞各一张表。
#[derive(Clone)]
pub struct DiscussionService {
    courses: Arc<dyn CourseRepository>,
    messages: Arc<dyn DiscussionRepository>,
    roster: Arc<dyn RosterRepository>,
}

impl DiscussionService {
    pub fn new(
        courses: Arc<dyn CourseRepository>,
        messages: Arc<dyn DiscussionRepository>,
        roster: Arc<dyn RosterRepository>,
    ) -> Self {
        Self {
            courses,
            messages,
            roster,
        }
    }

    /// 把消息、总赞数、我点过的 id 合成渲染视图（赞数一次 GROUP BY 查完）
    async fn views(
        &self,
        cid: &CourseId,
        mine_key: Option<&str>,
    ) -> DomainResult<Vec<MessageView>> {
        let list = self.messages.list_by_course(cid, 200).await?;
        let counts: HashMap<i64, i64> = self.messages.like_counts(cid).await?.into_iter().collect();
        let mine: HashSet<i64> = match mine_key {
            Some(k) if !k.is_empty() => {
                self.messages.liked_ids(cid, k).await?.into_iter().collect()
            }
            _ => HashSet::new(),
        };
        Ok(list
            .into_iter()
            .map(|m| {
                let likes = counts.get(&m.id).copied().unwrap_or(0);
                let liked_by_me = mine.contains(&m.id);
                MessageView {
                    message: m,
                    likes,
                    liked_by_me,
                }
            })
            .collect())
    }

    /// 学生视角：课程可见才返回；讨论区没开也返回空列表 + open=false
    ///
    /// `student_key` 用来标注“我点过哪些赞”，空/超长时按未登录处理（只显示赞数）。
    pub async fn public_view(
        &self,
        course_id: &str,
        student_key: Option<&str>,
    ) -> DomainResult<(bool, Vec<MessageView>)> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let key = student_key
            .map(DiscussionMessage::normalize_key)
            .filter(|k| !k.is_empty() && k.chars().count() <= DiscussionMessage::MAX_STUDENT_KEY);
        let list = self.views(&cid, key.as_deref()).await?;
        Ok((course.discussion_open, list))
    }

    /// 学生视角的「共享部分」：开关 + 消息 + 赞数，不含「我赞过哪些」。
    /// 这一份对所有学生都一样，适合放进进程缓存；个人点赞状态用 `liked_ids` 单独取（很少变）。
    pub async fn public_shared(
        &self,
        course_id: &str,
        limit: i64,
    ) -> DomainResult<(bool, Vec<MessageView>)> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let list = self.messages.list_by_course(&cid, limit).await?;
        let counts: HashMap<i64, i64> =
            self.messages.like_counts(&cid).await?.into_iter().collect();
        let views = list
            .into_iter()
            .map(|m| MessageView {
                likes: counts.get(&m.id).copied().unwrap_or(0),
                message: m,
                liked_by_me: false,
            })
            .collect();
        Ok((course.discussion_open, views))
    }

    /// 某人在本课点过赞的消息 id（一人一条一票，列表很短）
    pub async fn liked_ids(&self, course_id: &str, student_key: &str) -> DomainResult<Vec<i64>> {
        let cid = CourseId::new(course_id)?;
        let key = DiscussionMessage::normalize_key(student_key);
        if key.is_empty() || key.chars().count() > DiscussionMessage::MAX_STUDENT_KEY {
            return Ok(Vec::new());
        }
        self.messages.liked_ids(&cid, &key).await
    }

    /// 学生发言：课程可见 + 讨论区已开放
    ///
    /// `q` 是“就某道错题提问”的上下文；带题时正文可以为空，自动用默认文案。
    pub async fn post(
        &self,
        course_id: &str,
        student: StudentInfo,
        body: &str,
        q: QuestionRef,
    ) -> DomainResult<DiscussionMessage> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        if !course.discussion_open {
            return Err(DomainError::invalid("老师还没开放讨论区"));
        }
        let key = DiscussionMessage::normalize_key(&student.key);
        if key.is_empty() || key.chars().count() > DiscussionMessage::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("请填写 1~64 个字符的学号"));
        }
        let name = student.name.trim().to_string();
        if name.is_empty() || name.chars().count() > DiscussionMessage::MAX_STUDENT_NAME {
            return Err(DomainError::invalid("请填写 1~60 个字符的姓名"));
        }
        crate::identity::assert_roster_name(self.roster.as_ref(), course_id, &key, &name).await?;
        self.assert_known_author(&cid, &key, &name).await?;
        let q = q.clean()?;
        let body = if body.trim().is_empty() {
            if q.question_id.is_none() && q.question_text.is_none() {
                DiscussionMessage::validate_body(body)?;
            }
            DiscussionMessage::ASK_DEFAULT.to_string()
        } else {
            DiscussionMessage::validate_body(body)?
        };
        let msg = DiscussionMessage {
            id: 0,
            course_id: cid,
            student_key: key,
            student_name: name,
            body,
            material_id: q.material_id,
            question_id: q.question_id,
            question_text: q.question_text,
            student_answer: q.student_answer,
            reply_to: None,
            is_teacher: false,
            created_at: Utc::now(),
        };
        let id = self.messages.insert(&msg).await?;
        Ok(DiscussionMessage { id, ..msg })
    }

    /// 点赞 / 取消点赞：讨论区已开放才允许，一人一条一票（重复点不叠加）
    pub async fn like(
        &self,
        course_id: &str,
        message_id: i64,
        student: StudentInfo,
        liked: bool,
    ) -> DomainResult<(bool, i64)> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        if !course.discussion_open {
            return Err(DomainError::invalid("老师还没开放讨论区"));
        }
        let key = DiscussionMessage::normalize_key(&student.key);
        if key.is_empty() || key.chars().count() > DiscussionMessage::MAX_STUDENT_KEY {
            return Err(DomainError::invalid("请填写 1~64 个字符的学号"));
        }
        let name = student.name.trim().to_string();
        if name.is_empty() || name.chars().count() > DiscussionMessage::MAX_STUDENT_NAME {
            return Err(DomainError::invalid("请填写 1~60 个字符的姓名"));
        }
        crate::identity::assert_roster_name(self.roster.as_ref(), course_id, &key, &name).await?;
        self.assert_known_author(&cid, &key, &name).await?;
        if !self.messages.exists(&cid, message_id).await? {
            return Err(DomainError::NotFound);
        }
        let n = self
            .messages
            .set_like(&cid, message_id, &key, liked)
            .await?;
        Ok((liked, n))
    }

    /// 这个学号在本课已有发言时，姓名必须与历史发言一致，防止匿名顶用别人的学号。
    async fn assert_known_author(&self, cid: &CourseId, key: &str, name: &str) -> DomainResult<()> {
        let list = self.messages.list_by_course(cid, 500).await?;
        let known: Vec<_> = list
            .iter()
            .filter(|m| !m.is_teacher && DiscussionMessage::normalize_key(&m.student_key) == key)
            .collect();
        if !known.is_empty()
            && !known
                .iter()
                .any(|m| domain::deck::name_matches(name, &m.student_name))
        {
            return Err(DomainError::Forbidden);
        }
        Ok(())
    }

    /// 教师视角：看消息 + 当前开关状态（带每条赞数，不看“我点没点”）
    pub async fn teacher_view(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<(bool, Vec<MessageView>)> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        let list = self.views(&cid, None).await?;
        Ok((course.discussion_open, list))
    }

    /// 教师回复：不要求讨论区已开放（方便先答疑再开放），以 `teacher:<工号>` 作为 key，
    /// 避免和学生自报学号撞车。
    pub async fn teacher_post(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        body: &str,
        reply_to: Option<i64>,
    ) -> DomainResult<DiscussionMessage> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        // 引用回复必须指向本课程里真实存在的发言，避免跨课程引用/悬空 id
        if let Some(target) = reply_to {
            if !self.messages.exists(&cid, target).await? {
                return Err(DomainError::NotFound);
            }
        }
        let body = DiscussionMessage::validate_body(body)?;
        let msg = DiscussionMessage {
            id: 0,
            course_id: cid,
            student_key: format!("teacher:{}", teacher.id.as_str()),
            student_name: teacher.real_name.clone(),
            body,
            material_id: None,
            question_id: None,
            question_text: None,
            student_answer: None,
            reply_to,
            is_teacher: true,
            created_at: Utc::now(),
        };
        let id = self.messages.insert(&msg).await?;
        Ok(DiscussionMessage { id, ..msg })
    }

    /// 教师删帖：只能删自己课程下的发言，删掉时一并清掉点赞。
    pub async fn teacher_delete(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        message_id: i64,
    ) -> DomainResult<()> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        if !self.messages.exists(&cid, message_id).await? {
            return Err(DomainError::NotFound);
        }
        self.messages.delete_message(&cid, message_id).await
    }

    /// 教师开关讨论区（只影响发言权限，已有消息保留）
    pub async fn set_open(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        open: bool,
    ) -> DomainResult<bool> {
        let cid = CourseId::new(course_id)?;
        let mut course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        course.discussion_open = open;
        self.courses.update(&course).await?;
        Ok(course.discussion_open)
    }
}
