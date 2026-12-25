use std::sync::Arc;

use chrono::Utc;
use domain::course::CourseId;
use domain::error::{DomainError, DomainResult};
use domain::lesson::{Lesson, LiveSession, Material, MaterialKind, SessionStatus};
use domain::repository::{
    ClassRepository, CourseFileRepository, CourseRepository, LessonRepository, MaterialRepository,
    RosterRepository, SessionRepository,
};
use domain::user::TeacherAccount;

/// 课堂班级准入所需的仓储；独立于课件编辑依赖。
pub struct TeachingClassAccess {
    pub classes: Arc<dyn ClassRepository>,
    pub rosters: Arc<dyn RosterRepository>,
}

/// 上课 + 课件制作用例。
/// 课件有两种来源：平台上现做的页面型（page）和上传文件型（file，文件实体在 course_file）。
pub struct TeachingService {
    courses: Arc<dyn CourseRepository>,
    lessons: Arc<dyn LessonRepository>,
    materials: Arc<dyn MaterialRepository>,
    sessions: Arc<dyn SessionRepository>,
    files: Arc<dyn CourseFileRepository>,
    answers: Arc<dyn domain::repository::DeckAnswerRepository>,
    class_access: TeachingClassAccess,
}

/// 学生端看到的“正在上课”快照。
#[derive(Debug, Clone)]
pub struct LiveView {
    pub session: LiveSession,
    pub lesson_title: Option<String>,
    pub material: Option<Material>,
    /// 文件型课件对应的文件（用于拼预览地址）
    pub material_file: Option<domain::file::CourseFile>,
}

pub struct PageCommand {
    pub course_id: String,
    pub lesson_id: Option<String>,
    pub title: String,
    /// 教师版正文（含答案/讲解）
    pub content: String,
    /// 学生版正文（剔除教师专属块）；为空则学生看 content
    pub student_content: Option<String>,
    /// 可视化编辑器结构 JSON（用于二次编辑还原）
    pub editor_json: Option<String>,
}

/// 修改课件的入参（收敛散参数，避免超长签名）。
pub struct PageUpdate<'a> {
    pub title: &'a str,
    pub content: &'a str,
    pub student_content: Option<&'a str>,
    pub editor_json: Option<&'a str>,
    pub visible: Option<bool>,
    /// Some(Some(id)) 改挂课时；Some(None) 摘除；None 不动
    pub lesson_id: Option<Option<String>>,
}

impl TeachingService {
    pub fn new(
        courses: Arc<dyn CourseRepository>,
        lessons: Arc<dyn LessonRepository>,
        materials: Arc<dyn MaterialRepository>,
        sessions: Arc<dyn SessionRepository>,
        files: Arc<dyn CourseFileRepository>,
        answers: Arc<dyn domain::repository::DeckAnswerRepository>,
        class_access: TeachingClassAccess,
    ) -> Self {
        Self {
            courses,
            lessons,
            materials,
            sessions,
            files,
            answers,
            class_access,
        }
    }

    async fn owned_course(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<CourseId> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.is_owned_by(&teacher.id) {
            return Err(DomainError::Forbidden);
        }
        Ok(cid)
    }

    async fn owned_material(&self, teacher: &TeacherAccount, id: &str) -> DomainResult<Material> {
        let m = self
            .materials
            .find(id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.owned_course(teacher, m.course_id.as_str()).await?;
        Ok(m)
    }

    // ---------------- 课时 ----------------

    pub async fn list_lessons(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<Vec<Lesson>> {
        let cid = self.owned_course(teacher, course_id).await?;
        self.lessons.list_by_course(&cid, false).await
    }

    pub async fn public_lessons(&self, course_id: &str) -> DomainResult<Vec<Lesson>> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        self.lessons.list_by_course(&cid, true).await
    }

    pub async fn create_lesson(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        title: &str,
        summary: &str,
    ) -> DomainResult<Lesson> {
        let cid = self.owned_course(teacher, course_id).await?;
        let lesson = Lesson {
            id: uuid::Uuid::new_v4().simple().to_string(),
            course_id: cid.clone(),
            title: Lesson::validate_title(title)?,
            summary: summary.trim().chars().take(500).collect(),
            sort_no: self.lessons.next_sort(&cid).await?,
            visible: true,
            created_at: Utc::now(),
        };
        self.lessons.insert(&lesson).await?;
        Ok(lesson)
    }

    pub async fn update_lesson(
        &self,
        teacher: &TeacherAccount,
        lesson_id: &str,
        title: &str,
        summary: &str,
        visible: Option<bool>,
    ) -> DomainResult<Lesson> {
        let mut lesson = self
            .lessons
            .find(lesson_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.owned_course(teacher, lesson.course_id.as_str())
            .await?;
        lesson.title = Lesson::validate_title(title)?;
        lesson.summary = summary.trim().chars().take(500).collect();
        if let Some(v) = visible {
            lesson.visible = v;
        }
        self.lessons.update(&lesson).await?;
        Ok(lesson)
    }

    /// 删除课时：里面挂的课件不删，只解除归属（避免误删教师做好的内容）。
    /// 返回被删的课时，调用方据此失效对应课程的缓存。
    pub async fn delete_lesson(
        &self,
        teacher: &TeacherAccount,
        lesson_id: &str,
    ) -> DomainResult<Lesson> {
        let lesson = self
            .lessons
            .find(lesson_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.owned_course(teacher, lesson.course_id.as_str())
            .await?;
        self.materials.clear_lesson(lesson_id).await?;
        self.lessons.delete(lesson_id).await?;
        Ok(lesson)
    }

    /// 调整课时顺序：dir = -1 上移、1 下移。
    /// 先把同课程课时按 (sort_no, created_at) 归一化成 0..n，再交换相邻两项，
    /// 这样历史数据里全是 0 的也能一次点动。
    pub async fn move_lesson(
        &self,
        teacher: &TeacherAccount,
        lesson_id: &str,
        dir: i32,
    ) -> DomainResult<Vec<Lesson>> {
        let lesson = self
            .lessons
            .find(lesson_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let cid = self
            .owned_course(teacher, lesson.course_id.as_str())
            .await?;
        let mut list = self.lessons.list_by_course(&cid, false).await?;
        list.sort_by_key(|l| (l.sort_no, l.created_at));
        let idx = list
            .iter()
            .position(|l| l.id == lesson_id)
            .ok_or(DomainError::NotFound)?;
        let target = if dir < 0 {
            idx.checked_sub(1)
        } else if idx + 1 < list.len() {
            Some(idx + 1)
        } else {
            None
        };
        if let Some(t) = target {
            for (i, l) in list.iter_mut().enumerate() {
                l.sort_no = i as i32;
            }
            let a = list[idx].sort_no;
            let b = list[t].sort_no;
            list[idx].sort_no = b;
            list[t].sort_no = a;
            let moved_a = list[idx].clone();
            let moved_b = list[t].clone();
            self.lessons.update(&moved_a).await?;
            self.lessons.update(&moved_b).await?;
        }
        list.sort_by_key(|l| (l.sort_no, l.created_at));
        Ok(list)
    }

    // ---------------- 课件条目 ----------------

    pub async fn list_materials(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<Vec<Material>> {
        let cid = self.owned_course(teacher, course_id).await?;
        self.materials.list_by_course(&cid, false).await
    }

    pub async fn public_materials(
        &self,
        course_id: &str,
    ) -> DomainResult<(Vec<Lesson>, Vec<Material>)> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let lessons = self.lessons.list_by_course(&cid, true).await?;
        let mut materials = self.materials.list_by_course(&cid, true).await?;
        // 学生端只下发学生版：教师专属的答案/讲解/编辑器结构都不出站
        for m in materials.iter_mut() {
            student_view_material(m);
        }
        Ok((lessons, materials))
    }

    pub async fn create_page(
        &self,
        teacher: &TeacherAccount,
        cmd: PageCommand,
    ) -> DomainResult<Material> {
        let cid = self.owned_course(teacher, &cmd.course_id).await?;
        if let Some(lid) = &cmd.lesson_id {
            let lesson = self.lessons.find(lid).await?.ok_or(DomainError::NotFound)?;
            if lesson.course_id.as_str() != cid.as_str() {
                return Err(DomainError::invalid("课时不属于这门课程"));
            }
        }
        Material::check_content(&cmd.content)?;
        if let Some(sc) = &cmd.student_content {
            Material::check_content(sc)?;
        }
        if let Some(j) = &cmd.editor_json {
            Material::check_content(j)?;
        }
        let material = Material {
            id: uuid::Uuid::new_v4().simple().to_string(),
            course_id: cid.clone(),
            lesson_id: cmd.lesson_id.clone(),
            title: Material::validate_title(&cmd.title)?,
            kind: MaterialKind::Page,
            content: sanitize_html(&cmd.content),
            student_content: cmd.student_content.as_deref().map(sanitize_html),
            editor_json: cmd.editor_json.clone(),
            file_id: None,
            sort_no: self
                .materials
                .next_sort(&cid, cmd.lesson_id.as_deref())
                .await?,
            visible: true,
            created_at: Utc::now(),
        };
        self.materials.insert(&material).await?;
        Ok(material)
    }

    pub async fn update_page(
        &self,
        teacher: &TeacherAccount,
        material_id: &str,
        p: PageUpdate<'_>,
    ) -> DomainResult<Material> {
        let mut m = self.owned_material(teacher, material_id).await?;
        if m.kind != MaterialKind::Page {
            return Err(DomainError::invalid("上传型课件不支持在平台里编辑内容"));
        }
        Material::check_content(p.content)?;
        if let Some(sc) = p.student_content {
            Material::check_content(sc)?;
        }
        if let Some(j) = p.editor_json {
            Material::check_content(j)?;
        }
        m.title = Material::validate_title(p.title)?;
        m.content = sanitize_html(p.content);
        if let Some(sc) = p.student_content {
            m.student_content = Some(sanitize_html(sc));
        }
        if let Some(j) = p.editor_json {
            m.editor_json = Some(j.to_string());
        }
        if let Some(v) = p.visible {
            m.visible = v;
        }
        if let Some(target) = p.lesson_id {
            match target {
                Some(lid) => {
                    let lesson = self
                        .lessons
                        .find(&lid)
                        .await?
                        .ok_or(DomainError::NotFound)?;
                    if lesson.course_id.as_str() != m.course_id.as_str() {
                        return Err(DomainError::invalid("课时不属于这门课程"));
                    }
                    m.lesson_id = Some(lid);
                }
                None => m.lesson_id = None,
            }
        }
        self.materials.update(&m).await?;
        Ok(m)
    }

    /// 把已上传的文件挂成一个课件条目（原有上传能力保留，只是多了归属）
    pub async fn attach_file(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        lesson_id: Option<String>,
        title: &str,
        file_id: &str,
    ) -> DomainResult<Material> {
        let cid = self.owned_course(teacher, course_id).await?;
        let file = self
            .files
            .find(file_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        if file.course_id.as_str() != cid.as_str() {
            return Err(DomainError::invalid("文件不属于这门课程"));
        }
        if let Some(lid) = &lesson_id {
            let lesson = self.lessons.find(lid).await?.ok_or(DomainError::NotFound)?;
            if lesson.course_id.as_str() != cid.as_str() {
                return Err(DomainError::invalid("课时不属于这门课程"));
            }
        }
        let title = if title.trim().is_empty() {
            file.original_name.clone()
        } else {
            Material::validate_title(title)?
        };
        let material = Material {
            id: uuid::Uuid::new_v4().simple().to_string(),
            course_id: cid.clone(),
            lesson_id: lesson_id.clone(),
            title,
            kind: MaterialKind::File,
            content: String::new(),
            student_content: None,
            editor_json: None,
            file_id: Some(file.id.clone()),
            sort_no: self.materials.next_sort(&cid, lesson_id.as_deref()).await?,
            visible: true,
            created_at: Utc::now(),
        };
        self.materials.insert(&material).await?;
        Ok(material)
    }

    pub async fn set_material_visible(
        &self,
        teacher: &TeacherAccount,
        material_id: &str,
        visible: bool,
    ) -> DomainResult<Material> {
        let mut m = self.owned_material(teacher, material_id).await?;
        m.visible = visible;
        self.materials.update(&m).await?;
        Ok(m)
    }

    /// 删除课件条目。返回被删的那条，调用方据此失效对应课程的缓存。
    pub async fn delete_material(
        &self,
        teacher: &TeacherAccount,
        material_id: &str,
    ) -> DomainResult<Material> {
        let m = self.owned_material(teacher, material_id).await?;
        self.materials.delete(material_id).await?;
        // 级联清掉这份课件的作答，避免孤儿行残留在统计/排名里
        self.answers.delete_by_material(material_id).await?;
        Ok(m)
    }

    /// 调整课件顺序：只在它所属的课时（或“课程资料区”）内上移/下移。
    pub async fn move_material(
        &self,
        teacher: &TeacherAccount,
        material_id: &str,
        dir: i32,
    ) -> DomainResult<Vec<Material>> {
        let m = self
            .materials
            .find(material_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        let cid = self.owned_course(teacher, m.course_id.as_str()).await?;
        let mut list = self.materials.list_by_course(&cid, false).await?;
        let group: Vec<usize> = list
            .iter()
            .enumerate()
            .filter(|(_, x)| x.lesson_id == m.lesson_id)
            .map(|(i, _)| i)
            .collect();
        if group.is_empty() {
            return Err(DomainError::NotFound);
        }
        let mut group = group;
        group.sort_by_key(|&i| (list[i].sort_no, list[i].created_at));
        let pos = group
            .iter()
            .position(|&i| list[i].id == material_id)
            .ok_or(DomainError::NotFound)?;
        let target = if dir < 0 {
            pos.checked_sub(1)
        } else if pos + 1 < group.len() {
            Some(pos + 1)
        } else {
            None
        };
        if let Some(t) = target {
            for (k, &i) in group.iter().enumerate() {
                list[i].sort_no = k as i32;
            }
            let a = group[pos];
            let b = group[t];
            let sa = list[a].sort_no;
            let sb = list[b].sort_no;
            list[a].sort_no = sb;
            list[b].sort_no = sa;
            let moved_a = list[a].clone();
            let moved_b = list[b].clone();
            self.materials.update(&moved_a).await?;
            self.materials.update(&moved_b).await?;
        }
        list.sort_by_key(|x| (x.sort_no, x.created_at));
        Ok(list)
    }

    // ---------------- 上课 ----------------

    /// 开始上课：同一门课只能有一个 LIVE 会话，旧会话自动结束。
    pub async fn start(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
        lesson_id: Option<String>,
        material_id: Option<String>,
        follow_enabled: bool,
        class_id: Option<String>,
    ) -> DomainResult<LiveSession> {
        let cid = self.owned_course(teacher, course_id).await?;
        let class_id = match class_id {
            Some(id) => {
                let id = id.trim().to_string();
                if id.is_empty() {
                    None
                } else {
                    let allowed = self
                        .class_access
                        .classes
                        .list_for_course(cid.as_str(), teacher.id.as_str())
                        .await?
                        .into_iter()
                        .any(|c| c.id == id && !c.is_expired());
                    if !allowed {
                        return Err(DomainError::invalid("上课班级不属于本课程或已失效"));
                    }
                    Some(id)
                }
            }
            None => None,
        };
        // 课件校验完成后再结束旧课，避免错误请求中断正在进行的课堂。

        // 没指定课件时，默认从这节课第一个可见课件开始；
        // 显式指定时也要校验“属于本课 + 学生可见”，避免把别的课/隐藏课件投出去
        let material_id = match material_id {
            Some(id) => {
                let m = self
                    .materials
                    .find(&id)
                    .await?
                    .ok_or(DomainError::NotFound)?;
                if m.course_id.as_str() != cid.as_str() {
                    return Err(DomainError::invalid("课件不属于这门课程"));
                }
                if !m.visible {
                    return Err(DomainError::invalid("课件已隐藏，先放出再投屏"));
                }
                Some(id)
            }
            None => match &lesson_id {
                Some(lid) => {
                    let lesson = self.lessons.find(lid).await?.ok_or(DomainError::NotFound)?;
                    if lesson.course_id != cid {
                        return Err(DomainError::invalid("课时不属于这门课程"));
                    }
                    self.materials
                        .list_by_lesson(lid)
                        .await?
                        .into_iter()
                        .find(|m| m.visible && m.course_id == cid)
                        .map(|m| m.id)
                }
                None => None,
            },
        };

        self.sessions.end_all(&cid, &teacher.id).await?;
        let session = LiveSession {
            id: uuid::Uuid::new_v4().simple().to_string(),
            course_id: cid,
            class_id,
            lesson_id,
            material_id,
            teacher_id: teacher.id.clone(),
            status: SessionStatus::Live,
            follow_enabled,
            stage_fullscreen: false,
            started_at: Utc::now(),
            ended_at: None,
        };
        self.sessions.insert(&session).await?;
        Ok(session)
    }

    /// 翻到指定课件（学生端下一次轮询就会跟着切）
    pub async fn goto(
        &self,
        teacher: &TeacherAccount,
        session_id: &str,
        material_id: Option<String>,
    ) -> DomainResult<LiveSession> {
        let mut s = self
            .sessions
            .find(session_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.owned_course(teacher, s.course_id.as_str()).await?;
        if s.status != SessionStatus::Live {
            return Err(DomainError::invalid("这次课已经结束了"));
        }
        if let Some(mid) = &material_id {
            let m = self
                .materials
                .find(mid)
                .await?
                .ok_or(DomainError::NotFound)?;
            if m.course_id.as_str() != s.course_id.as_str() {
                return Err(DomainError::invalid("课件不属于这门课程"));
            }
            if !m.visible {
                return Err(DomainError::invalid("课件已隐藏，先放出再投屏"));
            }
            // 投屏到别的课时的课件时，会话的“当前课时”跟着走，学生端标题才一致
            s.lesson_id = m.lesson_id.clone();
        }
        s.material_id = material_id;
        self.sessions.update(&s).await?;
        Ok(s)
    }

    /// 开关学生课件跟随。状态保存在课堂会话中，教师重新开课时默认开启。
    pub async fn set_follow(
        &self,
        teacher: &TeacherAccount,
        session_id: &str,
        follow_enabled: bool,
    ) -> DomainResult<LiveSession> {
        let mut s = self
            .sessions
            .find(session_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.owned_course(teacher, s.course_id.as_str()).await?;
        if s.status != SessionStatus::Live {
            return Err(DomainError::invalid("这次课已经结束了"));
        }
        s.follow_enabled = follow_enabled;
        self.sessions.update(&s).await?;
        Ok(s)
    }

    /// 同步教师端「全屏课件」开关。状态保存在课堂会话中，学生端轮询后自动进入或退出全屏课件视图。
    pub async fn set_stage_fullscreen(
        &self,
        teacher: &TeacherAccount,
        session_id: &str,
        stage_fullscreen: bool,
    ) -> DomainResult<LiveSession> {
        let mut s = self
            .sessions
            .find(session_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.owned_course(teacher, s.course_id.as_str()).await?;
        if s.status != SessionStatus::Live {
            return Err(DomainError::invalid("这次课已经结束了"));
        }
        s.stage_fullscreen = stage_fullscreen;
        self.sessions.update(&s).await?;
        Ok(s)
    }

    pub async fn end(
        &self,
        teacher: &TeacherAccount,
        session_id: &str,
    ) -> DomainResult<LiveSession> {
        let mut s = self
            .sessions
            .find(session_id)
            .await?
            .ok_or(DomainError::NotFound)?;
        self.owned_course(teacher, s.course_id.as_str()).await?;
        s.status = SessionStatus::Ended;
        s.ended_at = Some(Utc::now());
        self.sessions.update(&s).await?;
        Ok(s)
    }

    /// 收尾僵尸会话：教师关浏览器/断电后记录会一直停在 LIVE，学生端永远显示“正在上课”。
    /// 返回受影响的课程 id，调用方据此递增版本号并清缓存。
    pub async fn expire_stale_sessions(&self) -> DomainResult<Vec<String>> {
        self.sessions.expire_stale().await
    }

    /// 教师端：这门课当前的 LIVE 状态（没有就返回 None）。
    ///
    /// 教师端每 12 秒调一次，顺便当心跳用：只有教师还在这个页面上，会话才算活着。
    /// 学生端不续期（否则 5000 个学生能把一条死掉的课一直“续”着）。
    pub async fn teacher_live(
        &self,
        teacher: &TeacherAccount,
        course_id: &str,
    ) -> DomainResult<Option<LiveView>> {
        let cid = self.owned_course(teacher, course_id).await?;
        let session = match self.sessions.active_by_course(&cid).await? {
            Some(s) => s,
            None => return Ok(None),
        };
        // 心跳失败不该让整个请求失败：最多是这条会话被判掉线，下次开课会重建
        if let Err(e) = self.sessions.touch(&session.id).await {
            tracing::warn!("会话心跳写入失败（{}）：{e}", session.id);
        }
        Ok(Some(self.resolve_view(session).await?))
    }

    /// 学生端：这门课正在上课就返回当前课件，否则 None
    pub async fn public_live(&self, course_id: &str) -> DomainResult<Option<LiveView>> {
        let cid = CourseId::new(course_id)?;
        let course = self
            .courses
            .find(&cid)
            .await?
            .ok_or(DomainError::NotFound)?;
        if !course.visible {
            return Err(DomainError::NotFound);
        }
        let session = match self.sessions.active_by_course(&cid).await? {
            Some(s) => s,
            None => return Ok(None),
        };
        let mut view = self.resolve_view(session).await?;
        if let Some(m) = view.material.as_mut() {
            student_view_material(m);
        }
        // 学生端只投“可见”的课件：投屏后又被隐藏的，不再下发内容
        let hidden = match (&view.material, &view.material_file) {
            (Some(m), Some(f)) => !m.visible || !f.visible,
            (Some(m), None) => !m.visible,
            _ => false,
        };
        if hidden {
            view.material = None;
            view.material_file = None;
        }
        Ok(Some(view))
    }

    /// 指定班级课堂只向该班在册且显式绑定平台账号的学生开放。
    pub async fn student_can_see_session(
        &self,
        course_id: &str,
        class_id: Option<&str>,
        platform_user_id: &str,
    ) -> DomainResult<bool> {
        let Some(class_id) = class_id else {
            return Ok(true);
        };
        let cid = CourseId::new(course_id)?;
        Ok(self
            .class_access
            .rosters
            .class_student_key(&cid, class_id, platform_user_id)
            .await?
            .is_some())
    }

    async fn resolve_view(&self, session: LiveSession) -> DomainResult<LiveView> {
        let lesson_title = match &session.lesson_id {
            Some(lid) => self.lessons.find(lid).await?.map(|l| l.title),
            None => None,
        };
        let mut material = None;
        let mut material_file = None;
        if let Some(mid) = &session.material_id {
            if let Some(m) = self.materials.find(mid).await? {
                if let Some(fid) = &m.file_id {
                    material_file = self.files.find(fid).await?;
                }
                material = Some(m);
            }
        }
        Ok(LiveView {
            session,
            lesson_title,
            material,
            material_file,
        })
    }
}

/// 把页面课件转换成「学生可下发」的形态：只留学生版正文，教师专属数据全部丢弃
fn student_view_material(m: &mut Material) {
    if m.kind == MaterialKind::Page {
        let merged = m.student_view_content().to_string();
        m.content = merged;
        m.student_content = None;
        m.editor_json = None;
    }
}

/// 页面课件 HTML 白名单清洗。必须按 HTML5 解析树处理，不能依赖字符串删除。
/// 默认允许的教学标签之外，仅开放基本排版、图片、音视频、表格与预排版；
/// iframe/object/embed/svg/math/style/form 等活动或可嵌入文档内容全部禁止。
pub fn sanitize_html(raw: &str) -> String {
    let mut builder = ammonia::Builder::default();
    builder
        .tags(
            [
                "p",
                "br",
                "hr",
                "div",
                "span",
                "b",
                "strong",
                "i",
                "em",
                "u",
                "s",
                "del",
                "sub",
                "sup",
                "mark",
                "small",
                "h1",
                "h2",
                "h3",
                "h4",
                "h5",
                "h6",
                "ul",
                "ol",
                "li",
                "blockquote",
                "pre",
                "code",
                "kbd",
                "a",
                "img",
                "figure",
                "figcaption",
                "table",
                "caption",
                "thead",
                "tbody",
                "tfoot",
                "tr",
                "th",
                "td",
                "details",
                "summary",
                "video",
                "source",
                "audio",
                "track",
            ]
            .into_iter()
            .collect(),
        )
        .url_relative(ammonia::UrlRelative::PassThrough)
        .url_schemes(["http", "https", "mailto"].into_iter().collect())
        .add_tag_attributes(
            "img",
            ["src", "alt", "width", "height", "loading"].as_slice(),
        )
        .add_tag_attributes("a", ["href", "title", "target"].as_slice())
        .add_tag_attributes(
            "video",
            ["src", "poster", "controls", "width", "height"].as_slice(),
        )
        .add_tag_attributes("audio", ["src", "controls"].as_slice())
        .add_tag_attributes("source", ["src", "type", "media"].as_slice())
        .add_tag_attributes(
            "track",
            ["src", "kind", "srclang", "label", "default"].as_slice(),
        )
        .add_tag_attributes("td", ["colspan", "rowspan"].as_slice())
        .add_tag_attributes("th", ["colspan", "rowspan", "scope"].as_slice())
        .add_tag_attributes("details", ["open"].as_slice())
        .add_tag_attributes("ol", ["start", "type"].as_slice())
        .add_tag_attributes("li", ["value"].as_slice())
        .generic_attributes(["class", "title", "lang", "dir"].into_iter().collect())
        .clean_content_tags(["script", "style"].into_iter().collect());
    builder.clean(raw).to_string()
}

#[cfg(test)]
mod sanitize_tests {
    use super::sanitize_html;

    #[test]
    fn removes_script_blocks() {
        let out = sanitize_html("<p>ok</p><script>alert(1)</script><b>x</b>");
        assert_eq!(out, "<p>ok</p><b>x</b>");
    }

    #[test]
    fn removes_nested_script_bypass() {
        // 删一次会重新拼出 <script>，必须循环删到没有
        let out = sanitize_html("<scr<script>x</script>ipt>alert(1)</script>");
        assert!(!out.to_ascii_lowercase().contains("<script"));
    }

    #[test]
    fn strips_event_attributes_but_keeps_normal_attrs() {
        let out = sanitize_html(r#"<img src="a.png" onclick="evil()" onerror='bad()'>"#);
        assert!(!out.contains("onclick"));
        assert!(!out.contains("onerror"));
        assert!(out.contains(r#"src="a.png""#));
        let out2 = sanitize_html(r#"<div data-on="x" class="note">t</div>"#);
        assert!(out2.contains(r#"class="note""#));
    }

    #[test]
    fn strips_javascript_protocol_case_insensitive() {
        let out = sanitize_html(r#"<a href="JaVaScRiPt:alert(1)">x</a>"#);
        assert!(!out.to_ascii_lowercase().contains("javascript:"));
        assert!(out.contains(">x</a>"));
    }

    #[test]
    fn blocks_event_entity_and_active_content_bypasses() {
        let payloads = [
            r#"<svg/onload="alert(1)">"#,
            r#"<a href="jav&#x61;script:alert(1)">x</a>"#,
            r#"<img src=x OnErRoR=alert(1)>"#,
            r#"<iframe srcdoc="<script>alert(1)</script>"></iframe>"#,
            r#"<object data="data:text/html,<script>alert(1)</script>"></object>"#,
        ];
        for payload in payloads {
            let out = sanitize_html(payload).to_ascii_lowercase();
            assert!(!out.contains("onerror"), "{payload} -> {out}");
            assert!(!out.contains("onload"), "{payload} -> {out}");
            assert!(!out.contains("javascript:"), "{payload} -> {out}");
            assert!(!out.contains("srcdoc"), "{payload} -> {out}");
            assert!(!out.contains("<iframe"), "{payload} -> {out}");
            assert!(!out.contains("<svg"), "{payload} -> {out}");
            assert!(!out.contains("<object"), "{payload} -> {out}");
            assert!(!out.contains("<script"), "{payload} -> {out}");
        }
    }

    #[test]
    fn keeps_plain_content_intact() {
        let html = "<h1>标题</h1><p>正文 &amp; 符号</p>";
        assert_eq!(sanitize_html(html), html);
    }
}
