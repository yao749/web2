-- 0030：课程名册与 OJ 身份/班级的显式映射（仅加表，不自动合并或改写数据）
--
-- 背景：课程 student.student_no 与 OJ user.user_id 通常可对应，但名册不等于已认证账号；
-- 课程 school_class.id 是字符串且含学年/生命周期，OJ class.class_id 是自增 BIGINT。
-- 禁止仅凭班级名称自动关联，避免同名班级导致考试名单、成绩权限错配。
--
-- 执行前需备份并确认该迁移尚未执行。映射必须由管理员/后续受控流程显式创建，
-- 本迁移不自动登录、同步密码或会话，也不改变 OJ 原有表和行为。
-- Migration 0031 adds ownership tracking for membership rows created by explicit sync;
-- it must be applied separately after this migration.

CREATE TABLE IF NOT EXISTS platform_student_identity (
  roster_student_id BIGINT NOT NULL COMMENT '课程全校名册 student.id，区分同学号的不同学年/班级记录',
  oj_user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL COMMENT 'OJ user.user_id；需由管理员确认身份对应关系',
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (roster_student_id),
  UNIQUE KEY uk_platform_student_oj_user (oj_user_id),
  CONSTRAINT fk_platform_identity_roster FOREIGN KEY (roster_student_id)
    REFERENCES student (id) ON DELETE CASCADE,
  CONSTRAINT fk_platform_identity_user FOREIGN KEY (oj_user_id)
    REFERENCES `user` (user_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程学生名册到 OJ 账号的显式身份映射';

CREATE TABLE IF NOT EXISTS platform_class_mapping (
  course_class_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL COMMENT '课程模块 school_class.id',
  oj_class_id BIGINT NOT NULL COMMENT 'OJ class.class_id',
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (course_class_id),
  UNIQUE KEY uk_platform_class_oj_class (oj_class_id),
  CONSTRAINT fk_platform_class_course FOREIGN KEY (course_class_id)
    REFERENCES school_class (id) ON DELETE CASCADE,
  CONSTRAINT fk_platform_class_oj FOREIGN KEY (oj_class_id)
    REFERENCES class (class_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程班级到 OJ 班级的显式映射';
