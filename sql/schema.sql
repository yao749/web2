-- =============================================================================
-- 编程考试与做题平台 — 建表脚本（阶段 1 DDL）
-- 对应设计文档：docs/设计总结.md v0.6 第五章「数据库设计」
-- 目标库：MySQL 8.0
-- 字符集：utf8mb4 / utf8mb4_0900_ai_ci；引擎 InnoDB
-- =============================================================================

-- 单平台共享数据库基线：由调用方选择 MYSQL_DB，不创建/切换硬编码库名。
-- 只创建缺失表，绝不删除已有表或账号、题目、提交、成绩。
-- 新库：先执行本文件，再按文件名顺序执行 course-service/migrations/*.sql。
-- 存量库：本文件不会补齐已有表的列差异，须先备份并核对已执行迁移，不能盲目重放课程迁移。

-- -----------------------------------------------------------------------------
-- user：用户表（学生 / 教师 / 管理员统一入口）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `user` (
  `user_id`         VARCHAR(32)  NOT NULL                COMMENT '学号 / 工号',
  `password`        VARCHAR(255) NOT NULL                COMMENT 'BCrypt 加密；初始密码为强随机串',
  `pwd_version`     INT          NOT NULL DEFAULT 1      COMMENT '密码版本号（兼容/审计用）',
  `real_name`       VARCHAR(50)  NOT NULL DEFAULT ''     COMMENT '姓名',
  `school`          VARCHAR(100) NOT NULL DEFAULT ''     COMMENT '学校名称',
  `role`            ENUM('STUDENT','TEACHER','ADMIN') NOT NULL DEFAULT 'STUDENT' COMMENT '角色',
  `must_change_pwd` TINYINT      NOT NULL DEFAULT 1      COMMENT '首次登录强制改密：1 是 0 否',
  `pwd_fail_count`  TINYINT      NOT NULL DEFAULT 0      COMMENT '连续登录失败计数',
  `locked_until`    DATETIME     NULL                    COMMENT '锁定到期时间',
  `register_time`   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '注册时间',
  PRIMARY KEY (`user_id`),
  KEY `idx_user_role` (`role`),
  KEY `idx_user_school` (`school`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='用户表';

-- -----------------------------------------------------------------------------
-- class：班级表
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `class` (
  `class_id`   BIGINT       NOT NULL AUTO_INCREMENT      COMMENT '班级ID',
  `class_name` VARCHAR(100) NOT NULL                     COMMENT '班级名称',
  `teacher_id` VARCHAR(32)  NOT NULL                     COMMENT '授课教师',
  `school`     VARCHAR(100) NOT NULL DEFAULT ''          COMMENT '学校名称',
  PRIMARY KEY (`class_id`),
  KEY `idx_class_teacher` (`teacher_id`),
  CONSTRAINT `fk_class_teacher` FOREIGN KEY (`teacher_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='班级表';

-- -----------------------------------------------------------------------------
-- class_student：班级-学生关联表
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `class_student` (
  `class_id`   BIGINT      NOT NULL COMMENT '班级ID',
  `student_id` VARCHAR(32) NOT NULL COMMENT '学生ID',
  PRIMARY KEY (`class_id`, `student_id`),
  KEY `idx_cs_student` (`student_id`),
  CONSTRAINT `fk_cs_class` FOREIGN KEY (`class_id`)
    REFERENCES `class` (`class_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_cs_student` FOREIGN KEY (`student_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='班级-学生关联表';

-- -----------------------------------------------------------------------------
-- problem：题目表
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `problem` (
  `problem_id`   BIGINT       NOT NULL AUTO_INCREMENT    COMMENT '题目ID',
  `title`        VARCHAR(200) NOT NULL                   COMMENT '标题',
  `description`  TEXT         NULL                       COMMENT '题干（Markdown，渲染防 XSS；图片走对象存储 URL）',
  `difficulty`   TINYINT      NOT NULL DEFAULT 1         COMMENT '难度：1简单 2中等 3困难',
  `time_limit`   INT          NOT NULL                   COMMENT '时间限制 ms（运行阶段）',
  `memory_limit` INT          NOT NULL                   COMMENT '内存限制 MB（运行阶段）',
  `language`     VARCHAR(20)  NOT NULL DEFAULT 'cpp'     COMMENT '支持语言（cpp/java/python...），决定镜像与倍速',
  `is_public`    TINYINT      NOT NULL DEFAULT 1        COMMENT '是否公开（练习可见）：1 公开 0 仅考试用（防泄题）',
  `creator_id`   VARCHAR(32)  NOT NULL                   COMMENT '创建教师',
  `create_time`  DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '创建时间',
  PRIMARY KEY (`problem_id`),
  KEY `idx_problem_creator` (`creator_id`),
  KEY `idx_problem_language` (`language`),
  CONSTRAINT `fk_problem_creator` FOREIGN KEY (`creator_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='题目表';

-- -----------------------------------------------------------------------------
-- testcase：测试用例表（私有用例永不经 API 下发前端）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `testcase` (
  `case_id`         BIGINT NOT NULL AUTO_INCREMENT       COMMENT '用例ID',
  `problem_id`      BIGINT NOT NULL                      COMMENT '所属题目',
  `input`           TEXT   NULL                          COMMENT '输入',
  `expected_output` TEXT   NULL                          COMMENT '期望输出',
  `score`           INT    NOT NULL DEFAULT 0            COMMENT '该用例分值（支持部分给分）',
  `is_sample`       TINYINT NOT NULL DEFAULT 0           COMMENT '是否公开样例：1 是 0 否',
  `is_private`      TINYINT NOT NULL DEFAULT 0           COMMENT '是否私有用例：1 是 0 否（永不经 API 下发前端）',
  PRIMARY KEY (`case_id`),
  KEY `idx_case_problem` (`problem_id`),
  CONSTRAINT `fk_case_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `problem` (`problem_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='测试用例表';

-- -----------------------------------------------------------------------------
-- exam：考试表
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `exam` (
  `exam_id`     BIGINT       NOT NULL AUTO_INCREMENT     COMMENT '考试ID',
  `exam_name`   VARCHAR(200) NOT NULL                    COMMENT '考试名称',
  `start_time`  DATETIME     NOT NULL                    COMMENT '开始时间',
  `end_time`    DATETIME     NOT NULL                    COMMENT '结束时间',
  `anti_cheat`  TINYINT      NOT NULL DEFAULT 0          COMMENT '防作弊开关：1 开 0 关',
  `score_locked` TINYINT     NOT NULL DEFAULT 0          COMMENT '成绩已锁定：1 已（收卷且全部提交终态后）0 未',
  `creator_id`  VARCHAR(32)  NOT NULL                    COMMENT '创建教师',
  `create_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '创建时间',
  PRIMARY KEY (`exam_id`),
  KEY `idx_exam_creator` (`creator_id`),
  KEY `idx_exam_time` (`start_time`, `end_time`),
  CONSTRAINT `fk_exam_creator` FOREIGN KEY (`creator_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='考试表';

-- -----------------------------------------------------------------------------
-- exam_class：考试-班级多对多关联表
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `exam_class` (
  `exam_id`  BIGINT NOT NULL COMMENT '考试ID',
  `class_id` BIGINT NOT NULL COMMENT '班级ID',
  PRIMARY KEY (`exam_id`, `class_id`),
  KEY `idx_ec_class` (`class_id`),
  CONSTRAINT `fk_ec_exam` FOREIGN KEY (`exam_id`)
    REFERENCES `exam` (`exam_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_ec_class` FOREIGN KEY (`class_id`)
    REFERENCES `class` (`class_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='考试-班级关联表';

-- -----------------------------------------------------------------------------
-- exam_cheat_event：防作弊事件记录（合规告知后采集，辅助证据）
-- 事件类型：BLUR 失焦 / FOCUS 回焦 / VISIBILITY_HIDDEN 切屏隐藏 / FULLSCREEN_EXIT 退出全屏 / COPY 复制 / PASTE 粘贴
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `exam_cheat_event` (
  `id`         BIGINT       NOT NULL AUTO_INCREMENT      COMMENT '主键',
  `exam_id`    BIGINT       NOT NULL                     COMMENT '考试ID',
  `student_id` VARCHAR(32)  NOT NULL                     COMMENT '学生ID',
  `event_type` VARCHAR(32)  NOT NULL                     COMMENT '事件类型',
  `detail`     VARCHAR(255) NULL                         COMMENT '补充说明',
  `event_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '事件发生时间',
  PRIMARY KEY (`id`),
  KEY `idx_ce_exam` (`exam_id`),
  KEY `idx_ce_exam_student` (`exam_id`, `student_id`),
  CONSTRAINT `fk_ce_exam` FOREIGN KEY (`exam_id`)
    REFERENCES `exam` (`exam_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_ce_student` FOREIGN KEY (`student_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='防作弊事件记录表';

-- -----------------------------------------------------------------------------
-- exam_problem：考试-题目-分值
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `exam_problem` (
  `exam_id`    BIGINT NOT NULL COMMENT '考试ID',
  `problem_id` BIGINT NOT NULL COMMENT '题目ID',
  `score`      INT    NOT NULL DEFAULT 0 COMMENT '该题在本次考试中的分值',
  PRIMARY KEY (`exam_id`, `problem_id`),
  KEY `idx_ep_problem` (`problem_id`),
  CONSTRAINT `fk_ep_exam` FOREIGN KEY (`exam_id`)
    REFERENCES `exam` (`exam_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_ep_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `problem` (`problem_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='考试-题目分值表';

-- -----------------------------------------------------------------------------
-- submission：提交记录（状态机：PENDING→COMPILING→终态，终态不可逆）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `submission` (
  `submit_id`   BIGINT      NOT NULL AUTO_INCREMENT      COMMENT '提交ID',
  `student_id`  VARCHAR(32) NOT NULL                     COMMENT '学生ID',
  `problem_id`  BIGINT      NOT NULL                     COMMENT '题目ID',
  `exam_id`     BIGINT      NULL                         COMMENT '所属考试（练习提交为 NULL）',
  `code`        MEDIUMTEXT  NOT NULL                     COMMENT '源代码',
  `status`      ENUM('PENDING','COMPILING','AC','WA','TLE','MLE','RE','CE')
                            NOT NULL DEFAULT 'PENDING'   COMMENT '评测状态（终态不可逆）',
  `score`       INT         NOT NULL DEFAULT 0           COMMENT '本题得分 = Σ submission_case.score',
  `ai_feedback` TEXT        NULL                         COMMENT 'AI 讲解（异步写入，按错误签名缓存复用）',
  `ai_source`   VARCHAR(20) NULL                         COMMENT 'AI 来源：deepseek/ollama/rule（降级链实际后端）',
  `compile_log` MEDIUMTEXT  NULL                         COMMENT '编译/运行错误日志（CE 编译报错、RE 运行报错，供 AI 批改）',
  `code_hash`   CHAR(64)    NOT NULL                     COMMENT '代码 SHA256（配合幂等去重）',
  `create_time` DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '提交时间',
  PRIMARY KEY (`submit_id`),
  -- 提交幂等：同一学生+题目+考试+代码哈希 短时去重
  KEY `idx_sub_idem` (`student_id`, `problem_id`, `exam_id`, `code_hash`),
  -- 孤儿任务恢复：按状态 + 时间分页扫描中间态
  KEY `idx_sub_status_time` (`status`, `create_time`),
  KEY `idx_sub_problem` (`problem_id`),
  KEY `idx_sub_exam` (`exam_id`),
  CONSTRAINT `fk_sub_student` FOREIGN KEY (`student_id`)
    REFERENCES `user` (`user_id`),
  CONSTRAINT `fk_sub_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `problem` (`problem_id`),
  CONSTRAINT `fk_sub_exam` FOREIGN KEY (`exam_id`)
    REFERENCES `exam` (`exam_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='提交记录表';

-- -----------------------------------------------------------------------------
-- submission_case：逐用例评测明细
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `submission_case` (
  `id`           BIGINT NOT NULL AUTO_INCREMENT          COMMENT '主键',
  `submit_id`    BIGINT NOT NULL                         COMMENT '所属提交',
  `case_id`      BIGINT NOT NULL                         COMMENT '所属用例',
  `status`       ENUM('AC','WA','TLE','MLE','RE','CE','SKIP') NOT NULL COMMENT '该用例结果',
  `exec_time`    INT    NOT NULL DEFAULT 0               COMMENT '执行耗时 ms（CPU 时间）',
  `exec_memory`  INT    NOT NULL DEFAULT 0               COMMENT '执行内存 KB',
  `score`        INT    NOT NULL DEFAULT 0               COMMENT '该用例得分（支持部分给分）',
  PRIMARY KEY (`id`),
  KEY `idx_sc_submit` (`submit_id`),
  KEY `idx_sc_case` (`case_id`),
  CONSTRAINT `fk_sc_submit` FOREIGN KEY (`submit_id`)
    REFERENCES `submission` (`submit_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_sc_case` FOREIGN KEY (`case_id`)
    REFERENCES `testcase` (`case_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='逐用例评测明细表';

-- -----------------------------------------------------------------------------
-- score：学生-考试总分（交卷时锁存）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `score` (
  `id`          BIGINT      NOT NULL AUTO_INCREMENT      COMMENT '主键',
  `exam_id`     BIGINT      NOT NULL                     COMMENT '考试ID',
  `student_id`  VARCHAR(32) NOT NULL                     COMMENT '学生ID',
  `total_score` INT         NOT NULL DEFAULT 0           COMMENT '总分（收卷且全部终态后落定）',
  `submit_time` DATETIME    NOT NULL                     COMMENT '交卷（标记）时间',
  `submitted`   TINYINT     NOT NULL DEFAULT 1           COMMENT '是否学生主动交卷：1 是 0 自动收卷补录',
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_score_exam_student` (`exam_id`, `student_id`),
  KEY `idx_score_student` (`student_id`),
  CONSTRAINT `fk_score_exam` FOREIGN KEY (`exam_id`)
    REFERENCES `exam` (`exam_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_score_student` FOREIGN KEY (`student_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='学生-考试成绩锁存表';

-- -----------------------------------------------------------------------------
-- problem_attachment：题目附件（题干图片/附件，二进制走对象存储，详见设计 6.9）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `problem_attachment` (
  `id`           BIGINT       NOT NULL AUTO_INCREMENT     COMMENT '附件ID',
  `problem_id`   BIGINT       NOT NULL                    COMMENT '所属题目',
  `object_key`   VARCHAR(255) NOT NULL                    COMMENT '对象存储 key（不暴露给前端）',
  `file_name`    VARCHAR(255) NOT NULL DEFAULT ''         COMMENT '原始文件名',
  `content_type` VARCHAR(120) NOT NULL DEFAULT 'application/octet-stream' COMMENT 'MIME 类型',
  `size_bytes`   BIGINT       NOT NULL DEFAULT 0          COMMENT '字节数',
  `is_private`   TINYINT      NOT NULL DEFAULT 0          COMMENT '是否私有：1 仅教师可见 0 已登录可见',
  `uploader_id`  VARCHAR(32)  NOT NULL                    COMMENT '上传教师',
  `create_time`  DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '上传时间',
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_attach_key` (`object_key`),
  KEY `idx_attach_problem` (`problem_id`),
  CONSTRAINT `fk_attach_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `problem` (`problem_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_attach_uploader` FOREIGN KEY (`uploader_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='题目附件表';

-- -----------------------------------------------------------------------------
-- language_config：多语言评测配置（镜像名 / 编译额度 / 运行倍速 / 内存系数）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `language_config` (
  `language`              VARCHAR(20)  NOT NULL          COMMENT '语言标识（cpp/java/python...）',
  `display_name`          VARCHAR(50)  NOT NULL DEFAULT '' COMMENT '展示名',
  `image_name`            VARCHAR(100) NOT NULL          COMMENT '评测镜像名（如 judge-cpp:latest）',
  `compile_budget_sec`    INT          NOT NULL DEFAULT 10 COMMENT '编译额度（秒）',
  `run_time_multiplier`   DECIMAL(4,2) NOT NULL DEFAULT 1.00 COMMENT '运行时间倍速',
  `memory_multiplier`     DECIMAL(4,2) NOT NULL DEFAULT 1.00 COMMENT '内存系数',
  `enabled`               TINYINT      NOT NULL DEFAULT 1 COMMENT '是否启用：1 是 0 否',
  PRIMARY KEY (`language`),
  UNIQUE KEY `uk_lang_image` (`image_name`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='多语言评测配置表';

-- 初始语言配置（与 judge-image 对齐）
INSERT INTO `language_config`
  (`language`, `display_name`, `image_name`, `compile_budget_sec`, `run_time_multiplier`, `memory_multiplier`, `enabled`)
VALUES
  ('cpp',    'C++',    'judge-cpp:latest',    10, 1.00, 1.00, 1),
  ('java',   'Java',   'judge-java:latest',   20, 2.00, 1.50, 1),
  ('python', 'Python', 'judge-python:latest', 10, 3.00, 1.00, 1)
ON DUPLICATE KEY UPDATE `language` = VALUES(`language`);

-- =============================================================================
-- 阶段 10 新增表
-- =============================================================================

-- -----------------------------------------------------------------------------
-- exam_session：学生考试会话（记录首末 IP/UA + 题目乱序种子，支撑 IP/设备绑定与顺序随机化）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `exam_session` (
  `id`              BIGINT       NOT NULL AUTO_INCREMENT     COMMENT '主键',
  `exam_id`         BIGINT       NOT NULL                    COMMENT '考试ID',
  `student_id`      VARCHAR(32)  NOT NULL                    COMMENT '学生ID',
  `start_ip`        VARCHAR(64)  NOT NULL DEFAULT ''         COMMENT '首次进入 IP',
  `start_user_agent` VARCHAR(255) NOT NULL DEFAULT ''        COMMENT '首次进入 UA',
  `last_ip`         VARCHAR(64)  NOT NULL DEFAULT ''         COMMENT '最近一次 IP',
  `last_user_agent` VARCHAR(255) NOT NULL DEFAULT ''         COMMENT '最近一次 UA',
  `seq_seed`        INT          NOT NULL DEFAULT 0          COMMENT '题目乱序种子（按学生固定）',
  `ip_change_count` INT          NOT NULL DEFAULT 0          COMMENT 'IP/设备变更次数',
  `start_time`      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '首次进入时间',
  `update_time`     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP COMMENT '最近更新时间',
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_session_exam_student` (`exam_id`, `student_id`),
  KEY `idx_session_exam` (`exam_id`),
  CONSTRAINT `fk_session_exam` FOREIGN KEY (`exam_id`)
    REFERENCES `exam` (`exam_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_session_student` FOREIGN KEY (`student_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='学生考试会话表';

-- -----------------------------------------------------------------------------
-- submission_similarity：提交代码相似度（防作弊辅助，教师端核验）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `submission_similarity` (
  `id`           BIGINT       NOT NULL AUTO_INCREMENT       COMMENT '主键',
  `exam_id`      BIGINT       NULL                          COMMENT '所属考试（练习为 NULL）',
  `problem_id`   BIGINT       NOT NULL                      COMMENT '题目ID',
  `submit_id_a`  BIGINT       NOT NULL                      COMMENT '提交A（较小 submit_id）',
  `submit_id_b`  BIGINT       NOT NULL                      COMMENT '提交B（较大 submit_id）',
  `student_a`    VARCHAR(32)  NOT NULL                      COMMENT '学生A',
  `student_b`    VARCHAR(32)  NOT NULL                      COMMENT '学生B',
  `similarity`   DECIMAL(5,2) NOT NULL DEFAULT 0            COMMENT '相似度百分比 0~100',
  `create_time`  DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '计算时间',
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_sim_pair` (`submit_id_a`, `submit_id_b`),
  KEY `idx_sim_problem` (`problem_id`),
  KEY `idx_sim_exam` (`exam_id`),
  CONSTRAINT `fk_sim_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `problem` (`problem_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_sim_submit_a` FOREIGN KEY (`submit_id_a`)
    REFERENCES `submission` (`submit_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_sim_submit_b` FOREIGN KEY (`submit_id_b`)
    REFERENCES `submission` (`submit_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='提交代码相似度表';

-- -----------------------------------------------------------------------------
-- notification：站内信通知（考试发布/成绩发布/作弊告警等）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `notification` (
  `id`          BIGINT       NOT NULL AUTO_INCREMENT        COMMENT '主键',
  `user_id`     VARCHAR(32)  NOT NULL                       COMMENT '接收人',
  `type`        VARCHAR(32)  NOT NULL DEFAULT 'SYSTEM'      COMMENT '类型：SYSTEM/EXAM/SCORE/CHEAT',
  `title`       VARCHAR(200) NOT NULL DEFAULT ''            COMMENT '标题',
  `content`     VARCHAR(1000) NOT NULL DEFAULT ''           COMMENT '正文',
  `ref_type`    VARCHAR(32)  NULL                           COMMENT '关联对象类型（EXAM/PROBLEM...）',
  `ref_id`      VARCHAR(64)  NULL                           COMMENT '关联对象ID',
  `is_read`     TINYINT      NOT NULL DEFAULT 0             COMMENT '是否已读：1 是 0 否',
  `create_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '创建时间',
  PRIMARY KEY (`id`),
  KEY `idx_notify_user_read` (`user_id`, `is_read`),
  CONSTRAINT `fk_notify_user` FOREIGN KEY (`user_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='站内信通知表';

-- -----------------------------------------------------------------------------
-- tag：标签 / 知识点字典（type 区分 TAG 标签、KNOWLEDGE 知识点）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `tag` (
  `tag_id`      BIGINT       NOT NULL AUTO_INCREMENT        COMMENT '标签ID',
  `tag_name`    VARCHAR(50)  NOT NULL                       COMMENT '名称',
  `tag_type`    VARCHAR(16)  NOT NULL DEFAULT 'TAG'         COMMENT '类型：TAG 标签 / KNOWLEDGE 知识点',
  `creator_id`  VARCHAR(32)  NOT NULL                       COMMENT '创建者',
  `create_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '创建时间',
  PRIMARY KEY (`tag_id`),
  UNIQUE KEY `uk_tag_name_type` (`tag_name`, `tag_type`),
  CONSTRAINT `fk_tag_creator` FOREIGN KEY (`creator_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='标签/知识点字典表';

-- -----------------------------------------------------------------------------
-- problem_tag：题目-标签关联表
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `problem_tag` (
  `problem_id` BIGINT NOT NULL COMMENT '题目ID',
  `tag_id`     BIGINT NOT NULL COMMENT '标签ID',
  PRIMARY KEY (`problem_id`, `tag_id`),
  KEY `idx_pt_tag` (`tag_id`),
  CONSTRAINT `fk_pt_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `problem` (`problem_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_pt_tag` FOREIGN KEY (`tag_id`)
    REFERENCES `tag` (`tag_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='题目-标签关联表';

-- 阶段 10：稳定性索引补充（成绩统计 / 相似度扫描 / 通知查询）
CREATE INDEX `idx_sub_exam_student_problem` ON `submission` (`exam_id`, `student_id`, `problem_id`);
CREATE INDEX `idx_score_exam` ON `score` (`exam_id`);

-- 阶段 11.5 新增列（problem.is_public / exam.score_locked / score.submitted）已包含在上方各 CREATE TABLE 中。
-- 存量库升级请另行执行 `sql/stage11_5_score_async.sql`（幂等 ADD COLUMN，可重复执行）；
-- 本文件保持「全新安装即完整 DDL」，不再内嵌迁移段以免与建表定义重复。

-- =============================================================================
-- 阶段 11 新增表（题解与讨论区 / 学习闭环）
-- =============================================================================

-- -----------------------------------------------------------------------------
-- solution：题解表（官方题解 is_official=1；学生题解 is_official=0）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `solution` (
  `solution_id` BIGINT       NOT NULL AUTO_INCREMENT      COMMENT '题解ID',
  `problem_id`  BIGINT       NOT NULL                     COMMENT '所属题目',
  `author_id`   VARCHAR(32)  NOT NULL                     COMMENT '作者',
  `title`       VARCHAR(200) NOT NULL                     COMMENT '标题',
  `content`     TEXT         NULL                         COMMENT '题解正文（Markdown，渲染防 XSS）',
  `is_official` TINYINT      NOT NULL DEFAULT 0           COMMENT '是否官方题解：1 是 0 否',
  `is_public`   TINYINT      NOT NULL DEFAULT 1           COMMENT '是否公开：1 公开 0 私有',
  `like_count`  INT          NOT NULL DEFAULT 0           COMMENT '点赞数',
  `create_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '创建时间',
  `update_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP COMMENT '更新时间',
  PRIMARY KEY (`solution_id`),
  KEY `idx_sol_problem` (`problem_id`),
  KEY `idx_sol_official` (`is_official`),
  CONSTRAINT `fk_sol_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `problem` (`problem_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_sol_author` FOREIGN KEY (`author_id`)
    REFERENCES `user` (`user_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='题解表';

-- -----------------------------------------------------------------------------
-- solution_like：题解点赞表
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `solution_like` (
  `id`          BIGINT       NOT NULL AUTO_INCREMENT       COMMENT '主键',
  `solution_id` BIGINT       NOT NULL                      COMMENT '题解ID',
  `user_id`     VARCHAR(32)  NOT NULL                      COMMENT '点赞人',
  `create_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '点赞时间',
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_like_solution_user` (`solution_id`, `user_id`),
  CONSTRAINT `fk_like_solution` FOREIGN KEY (`solution_id`)
    REFERENCES `solution` (`solution_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_like_user` FOREIGN KEY (`user_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='题解点赞表';

-- -----------------------------------------------------------------------------
-- discussion：题目讨论区 / 题解评论（parent_id 为空=楼层，非空=回复该楼层）
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS `discussion` (
  `id`          BIGINT       NOT NULL AUTO_INCREMENT       COMMENT '主键',
  `problem_id`  BIGINT       NOT NULL                      COMMENT '所属题目',
  `solution_id` BIGINT       NULL                          COMMENT '关联题解（空：题目讨论区；非空：该题解下的评论）',
  `user_id`     VARCHAR(32)  NOT NULL                      COMMENT '发言者',
  `parent_id`   BIGINT       NULL                          COMMENT '回复对象（空：楼层；非空：回复某楼层）',
  `content`     TEXT         NOT NULL                      COMMENT '内容',
  `create_time` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP COMMENT '发表时间',
  PRIMARY KEY (`id`),
  KEY `idx_disc_problem` (`problem_id`),
  KEY `idx_disc_solution` (`solution_id`),
  CONSTRAINT `fk_disc_problem` FOREIGN KEY (`problem_id`)
    REFERENCES `problem` (`problem_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_disc_solution` FOREIGN KEY (`solution_id`)
    REFERENCES `solution` (`solution_id`) ON DELETE CASCADE,
  CONSTRAINT `fk_disc_user` FOREIGN KEY (`user_id`)
    REFERENCES `user` (`user_id`) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='题目讨论/题解评论表';
