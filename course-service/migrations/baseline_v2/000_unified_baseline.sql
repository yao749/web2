-- =============================================================================
-- web2 统一平台数据库基线 v2
-- =============================================================================
-- 用途：新建库或隔离库一次性建出「课程平台 + 平台原生编程」的统一结构。
-- 定位：独立基线，不属于 0001~0035 编号迁移序列；禁止对存量库直接重放。
-- 目标：68 张表 -> 39 张表（减少 29 张），去掉双题库/双提交/双考试/双班级
--       以及同一 user 表之间的往返身份映射。
--
-- 前置约定（必须遵守）
--   1. 本文件只用于「空库初始化」或「隔离库验证」，不得在 127.0.0.1:3306/web2 上直接执行。
--   2. 存量库切换必须先全库备份、在隔离实例验证恢复，并由管理员批准。
--   3. 本基线与当前 Rust 仓储存在少量字段/表名差异，切换前须完成对应仓储改造，
--      差异清单见同目录 readme.txt 的「代码改造清单」。
--   4. 不创建账号、不改密码。管理员账号由初始化程序显式写入。
--
-- 字符集统一 utf8mb4 / utf8mb4_0900_ai_ci，引擎统一 InnoDB。
-- =============================================================================

SET NAMES utf8mb4;
SET FOREIGN_KEY_CHECKS = 0;

-- =============================================================================
-- 一、身份、会话与审计（5 张）
-- =============================================================================

-- 统一账号表：学生 / 教师 / 管理员共用一套身份。
-- v2 不再为「平台账号」与「旧 OJ 账号」维护两张映射表：一个自然人只有一个 user_id。
CREATE TABLE IF NOT EXISTS `user` (
  `user_id`           VARCHAR(32)  NOT NULL                COMMENT '学号 / 工号',
  `password`          VARCHAR(255) NOT NULL                COMMENT '口令哈希，禁止明文',
  `pwd_version`       INT          NOT NULL DEFAULT 1      COMMENT '口令版本，改密后递增以失效旧会话',
  `real_name`         VARCHAR(50)  NOT NULL DEFAULT ''     COMMENT '姓名',
  `school`            VARCHAR(100) NOT NULL DEFAULT ''     COMMENT '学校名称',
  `email`             VARCHAR(254) NULL                    COMMENT '邮箱，可空但唯一',
  `email_verified`    TINYINT      NOT NULL DEFAULT 0      COMMENT '邮箱是否已验证',
  `role`              ENUM('STUDENT','TEACHER','ADMIN') NOT NULL DEFAULT 'STUDENT' COMMENT '角色',
  `approval_status`   ENUM('PENDING','APPROVED','REJECTED') NOT NULL DEFAULT 'APPROVED' COMMENT '教师注册审批状态',
  `must_change_pwd`   TINYINT      NOT NULL DEFAULT 1      COMMENT '首次登录是否强制改密',
  `active_session_id` VARCHAR(64)  NULL                    COMMENT '兼容字段：最近一次登录的 sid',
  `active_session_at` DATETIME     NULL                    COMMENT '兼容字段：最近一次登录时间',
  `pwd_fail_count`    TINYINT      NOT NULL DEFAULT 0      COMMENT '连续登录失败次数',
  `locked_until`      DATETIME     NULL                    COMMENT '锁定到期时间',
  `register_time`     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '注册时间',
  PRIMARY KEY (`user_id`),
  UNIQUE KEY `uk_user_email` (`email`),
  KEY `idx_user_role` (`role`),
  KEY `idx_user_role_approval` (`role`, `approval_status`),
  KEY `idx_user_school` (`school`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='统一账号';

-- 多设备登录会话。一个账号可多行；revoked_at 非空表示已下线。
CREATE TABLE IF NOT EXISTS `user_session` (
  `id`             BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
  `sid`            CHAR(32)     NOT NULL                COMMENT '令牌中的会话标识，32 位十六进制',
  `user_id`        VARCHAR(32)  NOT NULL                COMMENT '学号 / 工号',
  `role`           VARCHAR(16)  NOT NULL                COMMENT 'STUDENT / TEACHER / ADMIN',
  `device_id`      VARCHAR(64)  NOT NULL                COMMENT '服务端签发的设备标识',
  `device_label`   VARCHAR(120) NULL                    COMMENT '展示用设备名',
  `ip`             VARCHAR(45)  NULL                    COMMENT '登录 / 最近活跃 IP',
  `ua`             VARCHAR(255) NULL                    COMMENT 'User-Agent 截断',
  `created_at`     DATETIME     NOT NULL                COMMENT '登录时间（UTC）',
  `last_seen_at`   DATETIME     NOT NULL                COMMENT '最近活跃（UTC）',
  `expires_at`     DATETIME     NOT NULL                COMMENT '绝对过期时间（UTC）',
  `remember_me`    TINYINT      NOT NULL DEFAULT 0      COMMENT '是否记住此设备',
  `trusted_until`  DATETIME     NULL                    COMMENT '信任设备到期（UTC）',
  `revoked_at`     DATETIME     NULL                    COMMENT '下线时间（UTC）',
  `revoked_by`     VARCHAR(64)  NULL                    COMMENT '谁下的线：本人 / 管理员 / 系统',
  `revoke_reason`  VARCHAR(32)  NULL                    COMMENT 'logout / self_revoke / admin_revoke / password_change / password_reset / session_limit',
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_session_sid` (`sid`),
  KEY `idx_session_user_active` (`user_id`, `revoked_at`, `expires_at`),
  KEY `idx_session_last_seen` (`last_seen_at`),
  KEY `idx_session_device` (`device_id`),
  KEY `idx_session_expires` (`expires_at`),
  CONSTRAINT `fk_session_user` FOREIGN KEY (`user_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='登录会话 / 设备';

-- 邮箱验证码：只存哈希，不存明文验证码。
CREATE TABLE IF NOT EXISTS `email_code` (
  `id`         BIGINT       NOT NULL AUTO_INCREMENT,
  `email`      VARCHAR(254) NOT NULL                COMMENT '收件邮箱',
  `purpose`    VARCHAR(8)   NOT NULL                COMMENT '用途：注册 / 找回等',
  `code_hash`  CHAR(64)     NOT NULL                COMMENT '验证码哈希',
  `expires_at` DATETIME     NOT NULL                COMMENT '过期时间',
  `used`       TINYINT      NOT NULL DEFAULT 0      COMMENT '是否已消费',
  `tries`      INT          NOT NULL DEFAULT 0      COMMENT '校验尝试次数',
  `created_at` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `idx_email_code` (`email`, `purpose`, `used`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='邮箱验证码';

-- HTTP 请求级操作日志：允许未登录或系统操作（user_id 可空）。
CREATE TABLE IF NOT EXISTS `operation_log` (
  `id`          BIGINT      NOT NULL AUTO_INCREMENT,
  `user_id`     VARCHAR(32) NULL                    COMMENT '操作者，可空',
  `role`        VARCHAR(16) NULL                    COMMENT '操作时角色',
  `action`      VARCHAR(64) NULL                    COMMENT '动作',
  `detail`      VARCHAR(512) NULL                   COMMENT '摘要',
  `ip`          VARCHAR(64) NULL                    COMMENT '来源 IP',
  `result`      VARCHAR(16) NULL                    COMMENT '结果',
  `duration_ms` BIGINT      NULL                    COMMENT '耗时毫秒',
  `create_time` DATETIME    NULL,
  PRIMARY KEY (`id`),
  KEY `idx_ol_time` (`create_time`),
  KEY `idx_ol_user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='请求级操作日志';

-- v2 合并表：原 platform_mapping_audit + platform_capability_audit
--              + platform_student_roster_identity_audit 三张审计表合一。
-- 统一记录「管理员显式变更」：能力授予、学科资格、名册身份绑定、课程分配等。
-- 三种旧表的差异用 target_type + target_id 表达，不再分表。
CREATE TABLE IF NOT EXISTS `admin_audit_log` (
  `id`           BIGINT      NOT NULL AUTO_INCREMENT,
  `actor_id`     VARCHAR(32) NOT NULL               COMMENT '操作管理员',
  `action`       VARCHAR(40) NOT NULL               COMMENT '动作键，如 GRANT_CAPABILITY / MAP_ROSTER_IDENTITY',
  `target_type`  VARCHAR(32) NOT NULL DEFAULT ''    COMMENT '目标类型：USER / STUDENT / COURSE / PROBLEM',
  `target_id`    VARCHAR(64) NOT NULL DEFAULT ''    COMMENT '目标标识',
  `details_json` JSON        NULL                   COMMENT '上下文明细，敏感字段须先脱敏',
  `created_at`   DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `idx_admin_audit_created` (`created_at`),
  KEY `idx_admin_audit_actor` (`actor_id`, `created_at`),
  KEY `idx_admin_audit_target` (`target_type`, `target_id`),
  CONSTRAINT `fk_admin_audit_actor` FOREIGN KEY (`actor_id`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='管理员显式变更审计';

-- =============================================================================
-- 二、全校名册与教学班（4 张）
-- =============================================================================

-- 全校学生名册。不是登录账号表。
-- v2 关键改动：显式把「名册记录 -> 登录账号」的绑定放在本表 platform_user_id 上，
--   取代原 platform_student_roster_identity / platform_student_identity 两张映射表。
--   绑定只能由管理员显式执行；禁止按姓名、学号或班级名自动推断。
CREATE TABLE IF NOT EXISTS `student` (
  `id`               BIGINT       NOT NULL AUTO_INCREMENT,
  `student_no`       VARCHAR(32)  NOT NULL                COMMENT '学号（外部标识，不等于 user_id）',
  `enrollment_year`  SMALLINT     NOT NULL                COMMENT '入学年份',
  `class_name`       VARCHAR(100) NOT NULL                COMMENT '导入时的班级名，仅作历史留痕',
  `class_id`         VARCHAR(32)  NULL                    COMMENT '当前绑定教学班，到期解绑置 NULL',
  `student_name`     VARCHAR(60)  NOT NULL DEFAULT '',
  `platform_user_id` VARCHAR(32)  NULL                    COMMENT '显式绑定的登录账号，NULL=未绑定',
  `mapped_by`        VARCHAR(32)  NULL                    COMMENT '执行绑定动作的管理员',
  `mapped_at`        DATETIME     NULL                    COMMENT '绑定时间',
  `created_at`       DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`       DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_student` (`student_no`, `enrollment_year`, `class_name`),
  UNIQUE KEY `uk_student_platform_user` (`platform_user_id`),
  KEY `idx_student_class` (`class_name`, `enrollment_year`),
  KEY `idx_student_classid` (`class_id`),
  CONSTRAINT `fk_student_class` FOREIGN KEY (`class_id`)
    REFERENCES `school_class` (`id`) ON DELETE SET NULL,
  CONSTRAINT `fk_student_platform_user` FOREIGN KEY (`platform_user_id`)
    REFERENCES `user` (`user_id`) ON DELETE SET NULL,
  CONSTRAINT `fk_student_mapped_by` FOREIGN KEY (`mapped_by`)
    REFERENCES `user` (`user_id`) ON DELETE SET NULL
  -- 绑定字段的一致性由服务端事务强制：platform_user_id / mapped_by / mapped_at
  -- 必须同时为空或同时有值。MySQL 8 禁止 CHECK 引用 ON DELETE SET NULL 外键列，
  -- 因此不在此定义 ck_student_platform_binding。
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='全校学生名册';

-- 名册导入批次：教师送审、管理员审批。待审数据在 rows_json。
CREATE TABLE IF NOT EXISTS `student_import` (
  `id`           VARCHAR(32)  NOT NULL,
  `teacher_id`   VARCHAR(32)  NOT NULL,
  `teacher_name` VARCHAR(50)  NOT NULL DEFAULT '',
  `file_name`    VARCHAR(255) NOT NULL DEFAULT '',
  `status`       ENUM('PENDING','APPROVED','REJECTED') NOT NULL DEFAULT 'PENDING',
  `row_count`    INT          NOT NULL DEFAULT 0,
  `rows_json`    MEDIUMTEXT   NOT NULL,
  `review_note`  VARCHAR(200) NOT NULL DEFAULT '',
  `reviewed_by`  VARCHAR(32)  NULL,
  `reviewed_at`  DATETIME     NULL,
  `created_at`   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `idx_import_status` (`status`, `created_at`),
  KEY `idx_import_teacher` (`teacher_id`, `created_at`),
  CONSTRAINT `fk_import_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT,
  CONSTRAINT `fk_import_reviewer` FOREIGN KEY (`reviewed_by`)
    REFERENCES `user` (`user_id`) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='名册导入批次';

-- 教学班：一年有效期，到期由后台清扫置 expired 并解绑学生。
-- owner_id 为科任教师；NULL 表示管理员维护的全校班级。
CREATE TABLE IF NOT EXISTS `school_class` (
  `id`              VARCHAR(32)  NOT NULL,
  `class_name`      VARCHAR(100) NOT NULL,
  `enrollment_year` SMALLINT     NOT NULL,
  `owner_id`        VARCHAR(32)  NULL                   COMMENT '科任教师；NULL=管理员全校班级',
  `status`          ENUM('active','expired') NOT NULL DEFAULT 'active',
  `created_at`      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `expires_at`      DATETIME     NOT NULL               COMMENT 'created_at + 1 年',
  `expired_at`      DATETIME     NULL,
  PRIMARY KEY (`id`),
  KEY `idx_class_lookup` (`class_name`, `enrollment_year`, `status`),
  KEY `idx_class_owner` (`owner_id`, `status`),
  KEY `idx_class_due` (`status`, `expires_at`),
  CONSTRAINT `fk_class_owner` FOREIGN KEY (`owner_id`)
    REFERENCES `user` (`user_id`) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教学班（一年有效期）';

-- 课程与教学班多对多。
CREATE TABLE IF NOT EXISTS `course_class` (
  `course_id`  VARCHAR(32) NOT NULL,
  `class_id`   VARCHAR(32) NOT NULL,
  `created_at` DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`course_id`, `class_id`),
  KEY `idx_course_class_class` (`class_id`),
  CONSTRAINT `fk_cc_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_cc_class` FOREIGN KEY (`class_id`)
    REFERENCES `school_class` (`id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程-教学班';

-- =============================================================================
-- 三、课程、课时、课件与课堂（7 张）
-- =============================================================================

CREATE TABLE IF NOT EXISTS `course` (
  `course_id`       VARCHAR(32)  NOT NULL                COMMENT '课程编号',
  `teacher_id`      VARCHAR(32)  NOT NULL                COMMENT '开课教师工号',
  `subject`         VARCHAR(20)  NOT NULL DEFAULT '其他'  COMMENT '学科',
  `title`           VARCHAR(120) NOT NULL,
  `subtitle`        VARCHAR(160) NOT NULL DEFAULT '',
  `description`     VARCHAR(1000) NOT NULL DEFAULT '',
  `interactive_url` VARCHAR(255) NULL                    COMMENT '互动课堂地址',
  `visible`         TINYINT(1)   NOT NULL DEFAULT 1      COMMENT '学生是否可见',
  `discussion_open` TINYINT(1)   NOT NULL DEFAULT 0      COMMENT '讨论区开关',
  `created_at`      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`course_id`),
  KEY `idx_course_teacher` (`teacher_id`),
  KEY `idx_course_subject` (`subject`),
  CONSTRAINT `fk_course_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程';

CREATE TABLE IF NOT EXISTS `course_lesson` (
  `lesson_id`  VARCHAR(32)  NOT NULL,
  `course_id`  VARCHAR(32)  NOT NULL,
  `title`      VARCHAR(120) NOT NULL,
  `summary`    VARCHAR(500) NOT NULL DEFAULT '',
  `sort_no`    INT          NOT NULL DEFAULT 0,
  `visible`    TINYINT(1)   NOT NULL DEFAULT 1,
  `created_at` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`lesson_id`),
  KEY `idx_lesson_course` (`course_id`, `sort_no`),
  CONSTRAINT `fk_lesson_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课时';

-- 文件元数据。真实字节落在 UPLOAD_ROOT，库内只存相对路径。
CREATE TABLE IF NOT EXISTS `course_file` (
  `file_id`       VARCHAR(32)  NOT NULL                COMMENT '文件编号',
  `course_id`     VARCHAR(32)  NOT NULL,
  `original_name` VARCHAR(160) NOT NULL,
  `stored_path`   VARCHAR(255) NOT NULL                COMMENT '相对 UPLOAD_ROOT 的路径',
  `size`          BIGINT       NOT NULL DEFAULT 0      COMMENT '原始字节数',
  `kind`          VARCHAR(16)  NOT NULL DEFAULT 'other' COMMENT 'pdf/image/video/text/office/archive/other',
  `category`      VARCHAR(16)  NOT NULL DEFAULT 'material' COMMENT 'material / cert 等用途分类',
  `sha256`        CHAR(64)     NULL                    COMMENT '原始内容 SHA-256，用于去重',
  `compressed`    TINYINT(1)   NOT NULL DEFAULT 0      COMMENT '磁盘上是否 gzip 压缩',
  `stored_size`   BIGINT       NULL                    COMMENT '磁盘实际占用字节数',
  `visible`       TINYINT(1)   NOT NULL DEFAULT 1,
  `created_at`    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`file_id`),
  KEY `idx_file_course` (`course_id`),
  KEY `idx_file_dedup` (`course_id`, `sha256`),
  CONSTRAINT `fk_file_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程文件元数据';

-- 课件条目：page=平台内制作（HTML），file=上传文件。
-- content=教师版渲染；student_content=学生版（剔除教师专属块，学生接口只下发这份）。
CREATE TABLE IF NOT EXISTS `course_material` (
  `material_id`     VARCHAR(32)  NOT NULL,
  `course_id`       VARCHAR(32)  NOT NULL,
  `lesson_id`       VARCHAR(32)  NULL                    COMMENT 'NULL=放在课程资料区',
  `title`           VARCHAR(160) NOT NULL,
  `kind`            VARCHAR(8)   NOT NULL DEFAULT 'page' COMMENT 'page / file',
  `content`         MEDIUMTEXT   NULL                    COMMENT '教师版内容',
  `student_content` MEDIUMTEXT   NULL                    COMMENT '学生版内容',
  `editor_json`     MEDIUMTEXT   NULL                    COMMENT '编辑器结构，供二次编辑',
  `file_id`         VARCHAR(32)  NULL                    COMMENT 'kind=file 时关联 course_file',
  `sort_no`         INT          NOT NULL DEFAULT 0,
  `visible`         TINYINT(1)   NOT NULL DEFAULT 1,
  `created_at`      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`material_id`),
  KEY `idx_material_course` (`course_id`, `lesson_id`, `sort_no`),
  KEY `idx_material_file` (`file_id`),
  CONSTRAINT `fk_material_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_material_lesson` FOREIGN KEY (`lesson_id`)
    REFERENCES `course_lesson` (`lesson_id`) ON DELETE SET NULL,
  CONSTRAINT `fk_material_file` FOREIGN KEY (`file_id`)
    REFERENCES `course_file` (`file_id`) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课件（页面型 / 文件型）';

-- 上课会话：教师点「上课」产生，学生端跟随当前课件。last_seen_at 用于心跳。
CREATE TABLE IF NOT EXISTS `class_session` (
  `session_id`   VARCHAR(32) NOT NULL,
  `course_id`    VARCHAR(32) NOT NULL,
  `lesson_id`    VARCHAR(32) NULL,
  `material_id`  VARCHAR(32) NULL,
  `teacher_id`   VARCHAR(32) NOT NULL,
  `status`       VARCHAR(8)  NOT NULL DEFAULT 'LIVE' COMMENT 'LIVE / ENDED',
  `started_at`   DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `last_seen_at` DATETIME    NULL,
  `ended_at`     DATETIME    NULL,
  PRIMARY KEY (`session_id`),
  KEY `idx_session_course` (`course_id`, `status`),
  KEY `idx_session_teacher` (`teacher_id`, `status`),
  KEY `idx_session_live` (`status`, `last_seen_at`),
  CONSTRAINT `fk_session_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_session_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='上课会话';

-- 课程学生名单：教师维护，用于考勤和未提交统计。
-- student_key 为课程内外部标识，不强制指向 user；与全校名册的绑定是另一回事。
CREATE TABLE IF NOT EXISTS `course_student` (
  `id`           BIGINT      NOT NULL AUTO_INCREMENT,
  `course_id`    VARCHAR(32) NOT NULL,
  `student_key`  VARCHAR(64) NOT NULL,
  `student_name` VARCHAR(60) NOT NULL DEFAULT '',
  `created_at`   DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_course_student` (`course_id`, `student_key`),
  KEY `idx_course_student_course` (`course_id`),
  CONSTRAINT `fk_cs_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程学生名单';

-- 课程转让申请：管理员审批，不直接改 course.teacher_id。
CREATE TABLE IF NOT EXISTS `course_transfer` (
  `id`           VARCHAR(32)  NOT NULL,
  `course_id`    VARCHAR(32)  NOT NULL,
  `course_title` VARCHAR(200) NOT NULL DEFAULT '',
  `from_teacher` VARCHAR(32)  NOT NULL,
  `from_name`    VARCHAR(50)  NOT NULL DEFAULT '',
  `to_teacher`   VARCHAR(32)  NOT NULL,
  `to_name`      VARCHAR(50)  NOT NULL DEFAULT '',
  `status`       ENUM('PENDING','APPROVED','REJECTED') NOT NULL DEFAULT 'PENDING',
  `note`         VARCHAR(200) NOT NULL DEFAULT '',
  `review_note`  VARCHAR(200) NOT NULL DEFAULT '',
  `reviewed_by`  VARCHAR(32)  NULL,
  `reviewed_at`  DATETIME     NULL,
  `created_at`   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `idx_transfer_course` (`course_id`, `status`),
  KEY `idx_transfer_from` (`from_teacher`, `created_at`),
  KEY `idx_transfer_to` (`to_teacher`, `status`),
  KEY `idx_transfer_status` (`status`, `created_at`),
  CONSTRAINT `fk_transfer_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_transfer_from` FOREIGN KEY (`from_teacher`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT,
  CONSTRAINT `fk_transfer_to` FOREIGN KEY (`to_teacher`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT,
  CONSTRAINT `fk_transfer_reviewer` FOREIGN KEY (`reviewed_by`)
    REFERENCES `user` (`user_id`) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程转让申请';

-- =============================================================================
-- 四、课堂互动（3 张）
-- =============================================================================

CREATE TABLE IF NOT EXISTS `course_discussion` (
  `id`             BIGINT       NOT NULL AUTO_INCREMENT,
  `course_id`      VARCHAR(32)  NOT NULL,
  `student_key`    VARCHAR(64)  NOT NULL,
  `student_name`   VARCHAR(60)  NOT NULL DEFAULT '',
  `body`           VARCHAR(600) NOT NULL,
  `material_id`    VARCHAR(64)  NULL,
  `question_id`    VARCHAR(64)  NULL,
  `question_text`  VARCHAR(300) NULL,
  `student_answer` VARCHAR(200) NULL,
  `is_teacher`     TINYINT      NOT NULL DEFAULT 0,
  `reply_to`       BIGINT       NULL                    COMMENT '教师回复指向的发言 id',
  `created_at`     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `idx_course_material` (`course_id`, `material_id`),
  KEY `idx_course_time` (`course_id`, `created_at`),
  KEY `idx_discussion_reply` (`reply_to`),
  CONSTRAINT `fk_discussion_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_discussion_reply` FOREIGN KEY (`reply_to`)
    REFERENCES `course_discussion` (`id`) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程讨论区';

CREATE TABLE IF NOT EXISTS `course_discussion_like` (
  `id`          BIGINT      NOT NULL AUTO_INCREMENT,
  `course_id`   VARCHAR(32) NOT NULL,
  `message_id`  BIGINT      NOT NULL,
  `student_key` VARCHAR(64) NOT NULL,
  `created_at`  DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_msg_student` (`message_id`, `student_key`),
  KEY `idx_course_msg` (`course_id`, `message_id`),
  CONSTRAINT `fk_like_message` FOREIGN KEY (`message_id`)
    REFERENCES `course_discussion` (`id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='课程讨论点赞';

-- 互动课件题目作答：一个学生对一道题只有一份答案。
CREATE TABLE IF NOT EXISTS `deck_answer` (
  `id`           BIGINT      NOT NULL AUTO_INCREMENT,
  `material_id`  VARCHAR(32) NOT NULL,
  `course_id`    VARCHAR(32) NOT NULL,
  `student_key`  VARCHAR(64) NOT NULL,
  `student_name` VARCHAR(60) NOT NULL DEFAULT '',
  `question_id`  VARCHAR(32) NOT NULL,
  `q_type`       VARCHAR(12) NOT NULL DEFAULT '',
  `answer`       TEXT        NOT NULL,
  `correct`      TINYINT(1)  NOT NULL DEFAULT 0,
  `created_at`   DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`   DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_deck_answer` (`material_id`, `student_key`, `question_id`),
  KEY `idx_deck_course` (`course_id`),
  CONSTRAINT `fk_deck_material` FOREIGN KEY (`material_id`)
    REFERENCES `course_material` (`material_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='互动课件作答';

-- =============================================================================
-- 五、平台考试（2 张）
-- =============================================================================
-- 说明：旧 OJ 的 exam / exam_problem / exam_class / exam_session / score /
--       exam_cheat_event 在 v2 中不保留；平台考试只有这两张表。
--       题目结构存 doc_json（single/multi/fill/qa）。

CREATE TABLE IF NOT EXISTS `course_exam` (
  `exam_id`       VARCHAR(32)  NOT NULL,
  `course_id`     VARCHAR(32)  NOT NULL,
  `title`         VARCHAR(120) NOT NULL,
  `duration_min`  INT UNSIGNED NOT NULL DEFAULT 30,
  `status`        VARCHAR(10)  NOT NULL DEFAULT 'draft' COMMENT 'draft / open / closed',
  `doc_json`      MEDIUMTEXT   NOT NULL                 COMMENT '题目结构',
  `paper_file_id` VARCHAR(32)  NULL                     COMMENT '来源试卷文件',
  `created_at`    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`exam_id`),
  KEY `idx_cexam_course` (`course_id`),
  CONSTRAINT `fk_exam_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_exam_paper_file` FOREIGN KEY (`paper_file_id`)
    REFERENCES `course_file` (`file_id`) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='平台考试定义';

-- 一名学生一场考试一行。started_at 是服务端权威开考时间，倒计时以此为准。
-- 草稿在 draft_answers_json；交卷时转正到 answers_json。
CREATE TABLE IF NOT EXISTS `course_exam_submission` (
  `submission_id`      VARCHAR(32) NOT NULL,
  `exam_id`            VARCHAR(32) NOT NULL,
  `student_key`        VARCHAR(64) NOT NULL,
  `student_name`       VARCHAR(60) NOT NULL DEFAULT '',
  `started_at`         DATETIME    NOT NULL,
  `submitted_at`       DATETIME    NULL,
  `answers_json`       MEDIUMTEXT  NOT NULL,
  `draft_answers_json` MEDIUMTEXT  NULL,
  `draft_saved_at`     DATETIME    NULL,
  `draft_version`      BIGINT      NOT NULL DEFAULT 0,
  `score`              INT         NOT NULL DEFAULT 0,
  `total`              INT         NOT NULL DEFAULT 0,
  `late`               TINYINT     NOT NULL DEFAULT 0   COMMENT '超过倒计时才交卷',
  `auto_submitted`     TINYINT(1)  NOT NULL DEFAULT 0   COMMENT '到点由服务端自动交卷',
  PRIMARY KEY (`submission_id`),
  UNIQUE KEY `uk_csub_exam_student` (`exam_id`, `student_key`),
  KEY `idx_csub_exam` (`exam_id`),
  KEY `idx_exam_submission_draft` (`submitted_at`, `draft_saved_at`),
  CONSTRAINT `fk_csub_exam` FOREIGN KEY (`exam_id`)
    REFERENCES `course_exam` (`exam_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='平台考试作答';

-- =============================================================================
-- 六、平台原生编程与判题（6 张）
-- =============================================================================
-- 说明：旧 OJ 的 problem / testcase / submission / submission_case /
--       submission_similarity / problem_attachment 在 v2 中不保留。
--       language_config 保留，因为判题镜像与倍速配置属于判题域，不是 OJ 冗余。

-- 判题语言配置：镜像名、编译额度、运行倍速、内存系数。
CREATE TABLE IF NOT EXISTS `language_config` (
  `language`            VARCHAR(20)  NOT NULL,
  `display_name`        VARCHAR(50)  NOT NULL DEFAULT '',
  `image_name`          VARCHAR(100) NOT NULL,
  `compile_budget_sec`  INT          NOT NULL DEFAULT 10,
  `run_time_multiplier` DECIMAL(4,2) NOT NULL DEFAULT 1.00,
  `memory_multiplier`   DECIMAL(4,2) NOT NULL DEFAULT 1.00,
  `enabled`             TINYINT      NOT NULL DEFAULT 1,
  PRIMARY KEY (`language`),
  UNIQUE KEY `uk_lang_image` (`image_name`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='判题语言配置';

CREATE TABLE IF NOT EXISTS `programming_problem` (
  `problem_id`      BIGINT       NOT NULL AUTO_INCREMENT,
  `title`           VARCHAR(200) NOT NULL,
  `description`     MEDIUMTEXT   NULL,
  `difficulty`      TINYINT      NOT NULL,
  `time_limit_ms`   INT          NOT NULL,
  `memory_limit_mb` INT          NOT NULL,
  `language_key`    VARCHAR(32)  NOT NULL,
  `is_public`       TINYINT(1)   NOT NULL DEFAULT 0,
  `creator_id`      VARCHAR(32)  NOT NULL,
  `created_at`      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  `archived_at`     DATETIME     NULL                    COMMENT '软归档；非空表示已退役',
  PRIMARY KEY (`problem_id`),
  KEY `idx_problem_creator_created` (`creator_id`, `created_at`, `problem_id`),
  KEY `idx_problem_public_created` (`is_public`, `created_at`, `problem_id`),
  CONSTRAINT `fk_problem_creator` FOREIGN KEY (`creator_id`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT,
  CONSTRAINT `ck_problem_difficulty` CHECK (`difficulty` BETWEEN 1 AND 3),
  CONSTRAINT `ck_problem_time` CHECK (`time_limit_ms` BETWEEN 1 AND 60000),
  CONSTRAINT `ck_problem_memory` CHECK (`memory_limit_mb` BETWEEN 1 AND 4096)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='平台原生编程题';

-- 测试点用 BLOB 保存精确字节，避免文本编码改变判题结果。
-- 公开读取另有约束：只有已发布题目且 is_sample=1 的测试点可下发。
CREATE TABLE IF NOT EXISTS `programming_test_case` (
  `case_id`         BIGINT      NOT NULL AUTO_INCREMENT,
  `problem_id`      BIGINT      NOT NULL,
  `input_data`      MEDIUMBLOB  NOT NULL,
  `expected_output` MEDIUMBLOB  NOT NULL,
  `score`           INT         NOT NULL DEFAULT 0,
  `is_sample`       TINYINT(1)  NOT NULL DEFAULT 0,
  `is_private`      TINYINT(1)  NOT NULL DEFAULT 1,
  `created_at`      DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`case_id`),
  KEY `idx_case_problem` (`problem_id`, `case_id`),
  CONSTRAINT `fk_case_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `programming_problem` (`problem_id`) ON DELETE RESTRICT,
  CONSTRAINT `ck_case_score` CHECK (`score` BETWEEN 0 AND 100),
  CONSTRAINT `ck_case_visibility` CHECK (`is_private` = 1 OR `is_sample` = 1)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='编程测试点';

-- 只有出题教师本人能把题目分配到自己名下、且学科为信息技术的课程。
CREATE TABLE IF NOT EXISTS `programming_course_assignment` (
  `problem_id`  BIGINT      NOT NULL,
  `course_id`   VARCHAR(32) NOT NULL,
  `assigned_by` VARCHAR(32) NOT NULL,
  `created_at`  DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`problem_id`, `course_id`),
  KEY `idx_assignment_course` (`course_id`, `problem_id`),
  KEY `idx_assignment_teacher` (`assigned_by`),
  CONSTRAINT `fk_assignment_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `programming_problem` (`problem_id`) ON DELETE RESTRICT,
  CONSTRAINT `fk_assignment_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_assignment_teacher` FOREIGN KEY (`assigned_by`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='编程题-课程分配';

-- 提交与判题队列。Redis 只是派发信号，本表与快照行才是事实来源。
-- lease_token / lease_until 是 worker 租约，防止重复领取。
CREATE TABLE IF NOT EXISTS `programming_submission` (
  `submission_id`   BIGINT      NOT NULL AUTO_INCREMENT,
  `student_id`      VARCHAR(32) NOT NULL,
  `problem_id`      BIGINT      NOT NULL,
  `course_id`       VARCHAR(32) NOT NULL,
  `exam_id`         VARCHAR(32) NULL                    COMMENT '预留给编程考试，当前未接入',
  `request_key`     VARCHAR(64) NOT NULL                COMMENT '客户端幂等键',
  `source_hash`     BINARY(32)  NOT NULL                COMMENT '源码 SHA-256',
  `language_key`    VARCHAR(32) NOT NULL,
  `source_code`     MEDIUMBLOB  NOT NULL,
  `time_limit_ms`   INT         NOT NULL,
  `memory_limit_mb` INT         NOT NULL,
  `status`          VARCHAR(16) NOT NULL DEFAULT 'QUEUED',
  `score`           INT         NOT NULL DEFAULT 0,
  `total_score`     INT         NOT NULL DEFAULT 0,
  `compile_log`     MEDIUMTEXT  NULL,
  `created_at`      DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `started_at`      DATETIME    NULL,
  `finished_at`     DATETIME    NULL,
  `attempts`        INT         NOT NULL DEFAULT 0,
  `lease_token`     CHAR(32)    NULL,
  `lease_until`     DATETIME    NULL,
  PRIMARY KEY (`submission_id`),
  UNIQUE KEY `uk_submission_retry` (`student_id`, `request_key`),
  KEY `idx_submission_pending` (`status`, `submission_id`),
  KEY `idx_submission_student_pending` (`student_id`, `status`),
  KEY `idx_submission_student` (`student_id`, `created_at`, `submission_id`),
  KEY `idx_submission_exam` (`exam_id`, `status`),
  KEY `idx_submission_problem` (`problem_id`),
  CONSTRAINT `fk_submission_student` FOREIGN KEY (`student_id`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT,
  CONSTRAINT `fk_submission_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `programming_problem` (`problem_id`) ON DELETE RESTRICT,
  CONSTRAINT `fk_submission_course` FOREIGN KEY (`course_id`)
    REFERENCES `course` (`course_id`) ON DELETE RESTRICT,
  CONSTRAINT `ck_submission_status` CHECK (
    `status` IN ('QUEUED','RUNNING','AC','WA','TLE','MLE','RE','CE')
  ),
  CONSTRAINT `ck_submission_score` CHECK (
    `score` >= 0 AND `total_score` >= 0 AND `score` <= `total_score`
  )
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='编程提交与判题队列';

-- v2 合并表：原 programming_submission_judge_case + programming_submission_case 合成一张。
-- 理由：两表主键完全相同（submission_id, case_no），是同一行生命周期的两个阶段——
--   提交时写入冻结快照（input/expected/expected_score），
--   判题后回写结果（status/exec_time/exec_memory/score）。
-- 合并后一次 JOIN 取全，且避免快照与结果行数不一致。
-- status IS NULL 表示「快照已冻结、尚未判题」。
CREATE TABLE IF NOT EXISTS `programming_submission_case` (
  `submission_id`   BIGINT      NOT NULL,
  `case_no`         INT         NOT NULL                COMMENT '快照内的用例序号，从 1 开始',
  `input_data`      MEDIUMBLOB  NOT NULL                COMMENT '提交时冻结的输入',
  `expected_output` MEDIUMBLOB  NOT NULL                COMMENT '提交时冻结的期望输出，worker 不得信任客户端',
  `expected_score`  INT         NOT NULL DEFAULT 0      COMMENT '快照时该用例满分',
  `status`          VARCHAR(16) NULL                    COMMENT '用例结果；NULL=尚未判题',
  `exec_time_ms`    INT         NOT NULL DEFAULT 0,
  `exec_memory_kb`  INT         NOT NULL DEFAULT 0,
  `score`           INT         NOT NULL DEFAULT 0      COMMENT '该用例实际得分',
  PRIMARY KEY (`submission_id`, `case_no`),
  CONSTRAINT `fk_sub_case_submission` FOREIGN KEY (`submission_id`)
    REFERENCES `programming_submission` (`submission_id`) ON DELETE CASCADE,
  CONSTRAINT `ck_sub_case_status` CHECK (
    `status` IS NULL OR `status` IN ('AC','WA','TLE','MLE','RE','CE','SKIP')
  )
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='提交用例快照与逐用例结果';

-- =============================================================================
-- 七、教师能力、资格与个人配置（9 张）
-- =============================================================================

-- 能力字典：教师可被授予的模块能力。
CREATE TABLE IF NOT EXISTS `platform_capability_catalog` (
  `capability_key` VARCHAR(64)  NOT NULL,
  `title`          VARCHAR(100) NOT NULL,
  `enabled`        TINYINT(1)   NOT NULL DEFAULT 1,
  `created_at`     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`capability_key`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='能力字典';

-- 教师能力授权。授予时校验角色=TEACHER；编程能力还要求「信息技术」学科资格。
CREATE TABLE IF NOT EXISTS `teacher_platform_capability` (
  `teacher_id`     VARCHAR(32) NOT NULL,
  `capability_key` VARCHAR(64) NOT NULL,
  `granted_by`     VARCHAR(32) NOT NULL,
  `granted_at`     DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`teacher_id`, `capability_key`),
  KEY `idx_teacher_capability_key` (`capability_key`),
  KEY `idx_teacher_capability_actor` (`granted_by`),
  CONSTRAINT `fk_tpc_user` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_tpc_catalog` FOREIGN KEY (`capability_key`)
    REFERENCES `platform_capability_catalog` (`capability_key`),
  CONSTRAINT `fk_tpc_actor` FOREIGN KEY (`granted_by`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教师能力授权';

-- 教师学科资格。
CREATE TABLE IF NOT EXISTS `teacher_subject_qualification` (
  `teacher_id` VARCHAR(32) NOT NULL,
  `subject`    VARCHAR(80) NOT NULL,
  `granted_by` VARCHAR(32) NOT NULL,
  `granted_at` DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`teacher_id`, `subject`),
  KEY `idx_tsq_actor` (`granted_by`),
  CONSTRAINT `fk_tsq_user` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_tsq_actor` FOREIGN KEY (`granted_by`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教师学科资格';

-- 教师证书 / 证明材料元数据，只存路径不存字节。
CREATE TABLE IF NOT EXISTS `teacher_certificate` (
  `id`            VARCHAR(32)  NOT NULL,
  `teacher_id`    VARCHAR(32)  NOT NULL,
  `title`         VARCHAR(80)  NOT NULL,
  `category`      VARCHAR(30)  NOT NULL DEFAULT '未分类',
  `original_name` VARCHAR(160) NOT NULL,
  `stored_path`   VARCHAR(255) NOT NULL,
  `size`          BIGINT       NOT NULL DEFAULT 0,
  `created_at`    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `idx_cert_teacher` (`teacher_id`, `category`, `created_at`),
  CONSTRAINT `fk_cert_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教师证书';

CREATE TABLE IF NOT EXISTS `teacher_suggestion` (
  `id`           VARCHAR(32)  NOT NULL,
  `teacher_id`   VARCHAR(32)  NOT NULL,
  `teacher_name` VARCHAR(80)  NOT NULL DEFAULT '',
  `category`     VARCHAR(20)  NOT NULL DEFAULT '',
  `content`      VARCHAR(2000) NOT NULL,
  `status`       VARCHAR(16)  NOT NULL DEFAULT 'PENDING',
  `created_at`   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  `handled_at`   DATETIME     NULL,
  PRIMARY KEY (`id`),
  KEY `idx_suggestion_status` (`status`, `created_at`),
  KEY `idx_suggestion_teacher` (`teacher_id`, `created_at`),
  CONSTRAINT `fk_suggestion_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教师建议';

-- 教师端主题 / 背景，每位教师一行。
CREATE TABLE IF NOT EXISTS `teacher_theme` (
  `teacher_id`    VARCHAR(32)      NOT NULL,
  `stored_path`   VARCHAR(255)     NOT NULL DEFAULT '',
  `original_name` VARCHAR(160)     NOT NULL DEFAULT '',
  `size`          BIGINT           NOT NULL DEFAULT 0,
  `bg_fit`        VARCHAR(16)      NOT NULL DEFAULT 'cover',
  `bg_dim`        TINYINT UNSIGNED NOT NULL DEFAULT 18,
  `created_at`    DATETIME         NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`    DATETIME         NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`teacher_id`),
  CONSTRAINT `fk_theme_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教师主题';

-- 教师课表，每位教师一行，条目存 entries_json。
CREATE TABLE IF NOT EXISTS `teacher_schedule` (
  `teacher_id`     VARCHAR(32)  NOT NULL,
  `title`          VARCHAR(160) NOT NULL DEFAULT '我的课表',
  `source_kind`    VARCHAR(16)  NOT NULL DEFAULT 'excel',
  `original_name`  VARCHAR(160) NOT NULL DEFAULT '',
  `stored_path`    VARCHAR(255) NOT NULL DEFAULT '',
  `size`           BIGINT       NOT NULL DEFAULT 0,
  `entries_json`   LONGTEXT     NOT NULL,
  `remind_minutes` INT          NOT NULL DEFAULT 15,
  `created_at`     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at`     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`teacher_id`),
  CONSTRAINT `fk_schedule_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教师课表';

-- 教师个人 AI / 本地 Agent 配置。含密钥字段，接口返回必须脱敏。
CREATE TABLE IF NOT EXISTS `teacher_ai_config` (
  `teacher_id`    VARCHAR(32)  NOT NULL,
  `enabled`       TINYINT(1)   NOT NULL DEFAULT 0,
  `provider`      VARCHAR(16)  NOT NULL DEFAULT 'external' COMMENT 'external / agent / hybrid',
  `base_url`      VARCHAR(300) NOT NULL DEFAULT '',
  `api_key`       VARCHAR(300) NOT NULL DEFAULT '',
  `model`         VARCHAR(120) NOT NULL DEFAULT '',
  `system_prompt` TEXT         NOT NULL,
  `agent_url`     VARCHAR(300) NOT NULL DEFAULT '',
  `agent_token`   VARCHAR(300) NOT NULL DEFAULT '',
  `agent_name`    VARCHAR(120) NOT NULL DEFAULT '',
  `updated_at`    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  `created_at`    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`teacher_id`),
  CONSTRAINT `fk_taic_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教师 AI 配置';

-- 全局 AI 配置单例，id 恒为 1。
CREATE TABLE IF NOT EXISTS `ai_config` (
  `id`            TINYINT      NOT NULL,
  `enabled`       TINYINT(1)   NOT NULL DEFAULT 0,
  `base_url`      VARCHAR(300) NOT NULL DEFAULT '',
  `api_key`       VARCHAR(300) NOT NULL DEFAULT '',
  `model`         VARCHAR(120) NOT NULL DEFAULT '',
  `system_prompt` TEXT         NOT NULL,
  `updated_at`    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  CONSTRAINT `ck_ai_config_singleton` CHECK (`id` = 1)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='全局 AI 配置';

-- =============================================================================
-- 八、课堂网络控制（2 张）
-- =============================================================================

CREATE TABLE IF NOT EXISTS `network_control_config` (
  `teacher_id`        VARCHAR(32) NOT NULL,
  `enabled`           TINYINT(1)  NOT NULL DEFAULT 0,
  `device_name`       VARCHAR(80) NOT NULL DEFAULT '',
  `device_key_hash`   CHAR(64)    NOT NULL DEFAULT ''    COMMENT '设备密钥 SHA-256，不存明文',
  `poll_interval_sec` INT         NOT NULL DEFAULT 10,
  `default_allow`     TINYINT(1)  NOT NULL DEFAULT 1,
  `updated_at`        DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  `created_at`        DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`teacher_id`),
  UNIQUE KEY `uk_network_device_key_hash` (`device_key_hash`),
  CONSTRAINT `fk_ncc_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='上网控制设备配置';

-- active_slot=1 表示生效中，撤销或到期置 NULL；唯一索引兜底并发下发。
CREATE TABLE IF NOT EXISTS `network_access_rules` (
  `id`           VARCHAR(32)  NOT NULL,
  `teacher_id`   VARCHAR(32)  NOT NULL,
  `target_type`  VARCHAR(8)   NOT NULL                COMMENT 'mac / ip',
  `target`       VARCHAR(64)  NOT NULL                COMMENT '归一化后的 MAC 或 IP',
  `target_label` VARCHAR(80)  NOT NULL DEFAULT '',
  `allow`        TINYINT(1)   NOT NULL DEFAULT 0      COMMENT '1=放行 0=禁止',
  `reason`       VARCHAR(200) NOT NULL DEFAULT '',
  `expires_at`   DATETIME     NULL                    COMMENT 'NULL=长期',
  `active_slot`  TINYINT(1)   NULL                    COMMENT '生效中=1，否则 NULL',
  `created_at`   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `revoked_at`   DATETIME     NULL,
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_network_active_target` (`teacher_id`, `target_type`, `target`, `active_slot`),
  KEY `idx_network_rules_teacher` (`teacher_id`, `created_at`),
  KEY `idx_network_rules_active` (`teacher_id`, `revoked_at`, `expires_at`),
  CONSTRAINT `fk_nar_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='上网控制规则';

-- =============================================================================
-- 九、通知（1 张）
-- =============================================================================

CREATE TABLE IF NOT EXISTS `notification` (
  `id`          BIGINT       NOT NULL AUTO_INCREMENT,
  `user_id`     VARCHAR(32)  NOT NULL,
  `type`        VARCHAR(32)  NOT NULL DEFAULT 'SYSTEM' COMMENT 'SYSTEM / EXAM / SCORE / CHEAT',
  `title`       VARCHAR(200) NOT NULL DEFAULT '',
  `content`     VARCHAR(1000) NOT NULL DEFAULT '',
  `ref_type`    VARCHAR(32)  NULL                    COMMENT '关联对象类型',
  `ref_id`      VARCHAR(64)  NULL                    COMMENT '关联对象 ID',
  `is_read`     TINYINT      NOT NULL DEFAULT 0,
  `create_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`id`),
  KEY `idx_notify_user_read` (`user_id`, `is_read`),
  CONSTRAINT `fk_notify_user` FOREIGN KEY (`user_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='站内信';

SET FOREIGN_KEY_CHECKS = 1;

-- =============================================================================
-- 十、基础字典数据（幂等）
-- =============================================================================

INSERT IGNORE INTO `platform_capability_catalog` (`capability_key`, `title`) VALUES
  ('programming', '编程与评测'),
  ('chemistry_virtual_lab', '化学虚拟实验'),
  ('physics_virtual_lab', '物理虚拟实验');

INSERT INTO `language_config`
  (`language`, `display_name`, `image_name`, `compile_budget_sec`, `run_time_multiplier`, `memory_multiplier`, `enabled`)
VALUES
  ('cpp',    'C++',    'judge-cpp:latest',    10, 1.00, 1.00, 1),
  ('java',   'Java',   'judge-java:latest',   20, 2.00, 1.50, 1),
  ('python', 'Python', 'judge-python:latest', 10, 3.00, 1.00, 1)
ON DUPLICATE KEY UPDATE `display_name` = VALUES(`display_name`);

INSERT IGNORE INTO `ai_config` (`id`, `enabled`, `system_prompt`) VALUES (1, 0, '');