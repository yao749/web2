-- 0054：成绩台账、考试逐题结果、错题本与班主任指派（先审查、备份并由管理员批准后执行）。
-- 1) 班主任：只在班级上存一个 head_teacher_id，班主任身份直接由该字段推导，不另设重复标记。
ALTER TABLE school_class
    ADD COLUMN head_teacher_id VARCHAR(32) NULL
        COMMENT '班主任 user_id；NULL=未指定；一班一人' AFTER owner_id,
    ADD KEY idx_class_head_teacher (head_teacher_id, status),
    ADD CONSTRAINT fk_class_head_teacher FOREIGN KEY (head_teacher_id)
        REFERENCES user (user_id) ON DELETE SET NULL;

-- 2) 考试逐题判分结果：交卷判分时由服务端写入，供错题本与成绩分析引用（不信任客户端）。
CREATE TABLE exam_question_result (
    id BIGINT NOT NULL AUTO_INCREMENT,
    submission_id VARCHAR(32) NOT NULL COMMENT 'course_exam_submission.submission_id',
    exam_id VARCHAR(32) NOT NULL COMMENT 'course_exam.exam_id',
    student_key VARCHAR(64) NOT NULL COMMENT '归一化学号',
    question_id VARCHAR(128) NOT NULL COMMENT '题目 id（DeckBlock.id）',
    q_type VARCHAR(12) NOT NULL DEFAULT '' COMMENT 'single/multi/fill/qa',
    answer TEXT NOT NULL COMMENT '学生作答（提交原文）',
    correct TINYINT(1) NOT NULL DEFAULT 0 COMMENT '是否答对：1 对 0 错/未答',
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (id),
    UNIQUE KEY uk_eqr_submission_question (submission_id, question_id),
    KEY idx_eqr_exam_student (exam_id, student_key),
    KEY idx_eqr_student_correct (student_key, correct),
    CONSTRAINT fk_eqr_submission FOREIGN KEY (submission_id)
        REFERENCES course_exam_submission (submission_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci
  COMMENT='考试逐题判分结果（交卷时写入，含未作答的题）';

-- 3) 错题本：课件/考试判错自动入本 + 学生自主录入共用一张表；学生移除用 status=removed。
CREATE TABLE wrong_question (
    id BIGINT NOT NULL AUTO_INCREMENT,
    student_key VARCHAR(64) NOT NULL COMMENT '归一化学号（与 deck/exam 的 student_key 一致）',
    student_name VARCHAR(60) NOT NULL DEFAULT '' COMMENT '最近一次写入时姓名（匿名通道核验用）',
    course_id VARCHAR(32) DEFAULT NULL COMMENT '所属课程；自录可不挂课程',
    source ENUM('deck','exam','manual') NOT NULL COMMENT '来源：课件判错/考试判错/学生自录',
    source_id VARCHAR(64) NOT NULL DEFAULT '' COMMENT 'deck=material_id，exam=exam_id，manual=空',
    question_id VARCHAR(128) NOT NULL DEFAULT '' COMMENT '题目 id；自录为生成的 uuid',
    q_type VARCHAR(12) NOT NULL DEFAULT '' COMMENT 'single/multi/fill/qa；自录为 manual',
    stem TEXT NOT NULL COMMENT '题干快照',
    options_json TEXT NULL COMMENT '选项 JSON 数组快照（选择题）',
    correct_answer TEXT NOT NULL COMMENT '可读标准答案快照',
    explanation TEXT NULL COMMENT '解析/备注（可空）',
    my_answer TEXT NOT NULL COMMENT '我的错误作答快照',
    status ENUM('active','removed') NOT NULL DEFAULT 'active' COMMENT 'active=本中；removed=学生移除',
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    PRIMARY KEY (id),
    UNIQUE KEY uk_wq_source (student_key, source, source_id, question_id),
    KEY idx_wq_student_status (student_key, status, course_id),
    KEY idx_wq_student_course (student_key, course_id, status, created_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci
  COMMENT='学生错题本：自动判错入本+自主录入，可标记移除，自录不参与自动统计';

-- 4) 成绩台账：在线考试与线下导入统一事实源；score_rate 是跨考试垂直比较口径。
CREATE TABLE grade_ledger (
    id BIGINT NOT NULL AUTO_INCREMENT,
    school_id VARCHAR(32) DEFAULT NULL COMMENT '学校；历史空=未归属',
    exam_name VARCHAR(200) NOT NULL COMMENT '考试名称',
    subject VARCHAR(20) NOT NULL DEFAULT '其他' COMMENT '科目',
    exam_date DATE NOT NULL COMMENT '考试日期',
    source ENUM('online','offline') NOT NULL COMMENT '来源：在线考试/线下导入',
    source_ref VARCHAR(64) NOT NULL DEFAULT '' COMMENT 'online=submission_id；offline=导入批次号',
    course_id VARCHAR(32) DEFAULT NULL COMMENT '关联课程；线下考试可空',
    exam_id VARCHAR(32) DEFAULT NULL COMMENT '在线考试 exam_id',
    student_key VARCHAR(64) NOT NULL COMMENT '归一化学号',
    student_name VARCHAR(60) NOT NULL DEFAULT '',
    class_id VARCHAR(32) DEFAULT NULL COMMENT '写入时行政班 id 快照',
    class_name VARCHAR(100) NOT NULL DEFAULT '' COMMENT '写入时行政班名称快照',
    score DECIMAL(8,2) NOT NULL DEFAULT 0 COMMENT '得分（原始分）',
    full_score DECIMAL(8,2) NOT NULL DEFAULT 100 COMMENT '满分',
    score_rate DECIMAL(7,6) NOT NULL DEFAULT 0 COMMENT '得分率 = score/full_score（0~1）',
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    PRIMARY KEY (id),
    UNIQUE KEY uk_grade_source_student (source, source_ref, student_key),
    KEY idx_grade_school_date (school_id, exam_date, subject),
    KEY idx_grade_student_date (student_key, exam_date),
    KEY idx_grade_class_date (class_id, exam_date, subject)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci
  COMMENT='成绩台账：在线+线下统一事实源，得分率用于跨考试垂直比较';

-- 5) 现有表查询索引：学生本人答卷批量查询按 (student_key, exam_id)；错题本查询按 (student_key, correct)。
ALTER TABLE course_exam_submission
    ADD KEY idx_csub_student_exam (student_key, exam_id);
ALTER TABLE deck_answer
    ADD KEY idx_deck_answer_student (student_key, correct);