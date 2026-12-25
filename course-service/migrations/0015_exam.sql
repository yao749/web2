-- 考试模块：考试定义 + 学生考试提交（带服务端权威开考时间，用于倒计时）
-- 表名加 course_ 前缀：库里另有其它系统的 exam / exam_class 等表，避免撞名。
CREATE TABLE IF NOT EXISTS course_exam (
  exam_id       VARCHAR(32)  NOT NULL PRIMARY KEY,
  course_id     VARCHAR(32)  NOT NULL,
  title         VARCHAR(120) NOT NULL,
  duration_min  INT UNSIGNED NOT NULL DEFAULT 30,
  status        VARCHAR(10)  NOT NULL DEFAULT 'draft',   -- draft / open / closed
  doc_json      MEDIUMTEXT   NOT NULL,                   -- 复用课件题目结构（single/multi/fill/qa）
  paper_file_id VARCHAR(32)  NULL,                       -- 来源试卷文件（可空=手动出题）
  created_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  KEY idx_cexam_course (course_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

CREATE TABLE IF NOT EXISTS course_exam_submission (
  submission_id VARCHAR(32) NOT NULL PRIMARY KEY,
  exam_id       VARCHAR(32) NOT NULL,
  student_key   VARCHAR(64) NOT NULL,
  student_name  VARCHAR(60) NOT NULL,
  started_at    DATETIME    NOT NULL,                    -- 服务端开考时间，倒计时以此为准
  submitted_at  DATETIME    NULL,
  answers_json  MEDIUMTEXT  NOT NULL,
  score         INT         NOT NULL DEFAULT 0,
  total         INT         NOT NULL DEFAULT 0,
  late          TINYINT     NOT NULL DEFAULT 0,          -- 超过倒计时才交卷
  KEY idx_csub_exam (exam_id),
  UNIQUE KEY uk_csub_exam_student (exam_id, student_key)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;