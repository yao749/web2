-- 0051: 学生当前届别字段 + 留级特批申请审批表。
-- Do not execute without administrator approval and a verified backup.

-- 1. student 表新增 current_cohort_year（当前届别/年级），存量数据回填为原始入学年份
ALTER TABLE student
  ADD COLUMN current_cohort_year SMALLINT NULL
    COMMENT '当前所在届别；NULL 表示与 enrollment_year 相同'
    AFTER enrollment_year;

-- 回填：所有现有学生的当前届别 = 原始入学年份
UPDATE student SET current_cohort_year = enrollment_year WHERE current_cohort_year IS NULL;

-- 2. 留级特批申请表
CREATE TABLE student_retention_application (
  id                BIGINT       NOT NULL AUTO_INCREMENT,
  student_id        BIGINT       NOT NULL COMMENT 'student.id',
  student_no        VARCHAR(32)  NOT NULL COMMENT '申请时学号快照；学生删除后仍保留审计',
  student_name      VARCHAR(60)  NOT NULL COMMENT '申请时姓名快照；学生删除后仍保留审计',
  school_id         VARCHAR(32)  NOT NULL COMMENT '学校租户键',
  applicant_id      VARCHAR(32)  NOT NULL COMMENT '申请教师 user_id',
  applicant_name    VARCHAR(60)  NOT NULL DEFAULT '' COMMENT '申请教师姓名快照',
  reason            VARCHAR(500) NOT NULL COMMENT '申请原因',
  current_cohort    SMALLINT     NOT NULL COMMENT '申请时当前届别快照',
  target_cohort     SMALLINT     NOT NULL COMMENT '目标届别（留级后）',
  target_class_id   VARCHAR(32)  NOT NULL COMMENT '目标行政班 school_class.id',
  target_class_name VARCHAR(100) NOT NULL DEFAULT '' COMMENT '目标行政班名称快照',
  status            ENUM('PENDING','APPROVED','REJECTED') NOT NULL DEFAULT 'PENDING',
  reviewer_id       VARCHAR(32)  NULL COMMENT '审批管理员 user_id',
  reviewer_name     VARCHAR(60)  NULL COMMENT '审批管理员姓名快照',
  review_note       VARCHAR(200) NOT NULL DEFAULT '',
  reviewed_at       DATETIME     NULL,
  applied_cohort    SMALLINT     NULL COMMENT '审批通过后实际写入的届别',
  pending_student_id BIGINT GENERATED ALWAYS AS
    (CASE WHEN status='PENDING' THEN student_id ELSE NULL END) STORED
    COMMENT '同一学生仅允许一条待审批申请；历史审批后释放',
  created_at         DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at         DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  UNIQUE KEY uk_retention_pending_student (pending_student_id),
  KEY idx_retention_student  (student_id, status),
  KEY idx_retention_school   (school_id, status),
  KEY idx_retention_applicant(applicant_id, status),
  CONSTRAINT fk_retention_student FOREIGN KEY (student_id)
    REFERENCES student (id) ON DELETE RESTRICT,
  CONSTRAINT fk_retention_target_class FOREIGN KEY (target_class_id)
    REFERENCES school_class (id) ON DELETE RESTRICT,
  CONSTRAINT ck_retention_cohort CHECK (target_cohort < current_cohort),
  CONSTRAINT ck_retention_reviewed CHECK (
    (status = 'PENDING'  AND reviewed_at IS NULL) OR
    (status IN ('APPROVED','REJECTED') AND reviewed_at IS NOT NULL)
  )
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- 3. 同一学生只能有一个待审批留级申请。
--    生成列仅在 PENDING 时取 student_id，已审批/驳回记录释放唯一键；
--    应用层事务锁与数据库唯一约束共同防止重复申请。
-- 4. 审批审计不随学生或行政班删除而丢失：
--    学生仍须先清理留级申请，行政班只保留申请时的名称快照。