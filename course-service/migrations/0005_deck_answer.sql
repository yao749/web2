-- 课堂课件（可视化 HTML 课件）的学生作答记录
-- 同一份课件 + 同一学生 + 同一题只保留最新一次作答

CREATE TABLE IF NOT EXISTS deck_answer (
  id           BIGINT       NOT NULL AUTO_INCREMENT PRIMARY KEY,
  material_id  VARCHAR(32)  NOT NULL,
  course_id    VARCHAR(32)  NOT NULL,
  student_key  VARCHAR(64)  NOT NULL,
  student_name VARCHAR(60)  NOT NULL,
  question_id  VARCHAR(32)  NOT NULL,
  q_type       VARCHAR(12)  NOT NULL,
  answer       TEXT         NOT NULL,
  correct      TINYINT(1)   NOT NULL DEFAULT 0,
  created_at   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  UNIQUE KEY uk_deck_answer (material_id, student_key, question_id),
  KEY idx_deck_material (material_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
