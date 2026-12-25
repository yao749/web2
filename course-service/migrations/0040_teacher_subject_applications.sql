-- 0040: school-scoped teacher subject applications and qualifications.
-- Review and back up before explicit execution. Never auto-run at startup.
-- NULL school_id preserves the existing platform-admin qualification semantics.
ALTER TABLE teacher_subject_qualification
  ADD COLUMN school_id VARCHAR(32) NULL COMMENT 'NULL=平台级；非空=学校范围' AFTER subject,
  DROP PRIMARY KEY,
  ADD COLUMN qualification_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY FIRST,
  ADD COLUMN school_scope VARCHAR(32) COLLATE utf8mb4_0900_ai_ci GENERATED ALWAYS AS (COALESCE(school_id, '')) STORED,
  ADD UNIQUE KEY uk_tsq_scope (teacher_id, subject, school_scope),
  ADD KEY idx_tsq_school (school_id, teacher_id),
  -- 与 0037 的学校成员约束保持一致：学校存在引用时禁止直接删除。
  ADD CONSTRAINT fk_tsq_school FOREIGN KEY (school_id) REFERENCES school (school_id) ON DELETE RESTRICT;

CREATE TABLE IF NOT EXISTS teacher_subject_application (
  application_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  school_id VARCHAR(32) NOT NULL,
  teacher_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  subject VARCHAR(80) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  reason VARCHAR(500) NOT NULL,
  status ENUM('pending','approved','rejected') NOT NULL DEFAULT 'pending',
  reviewed_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NULL,
  review_note VARCHAR(500) NOT NULL DEFAULT '',
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  reviewed_at DATETIME NULL,
  KEY idx_tsa_school_status (school_id, status, application_id),
  KEY idx_tsa_teacher (teacher_id, created_at),
  CONSTRAINT fk_tsa_school FOREIGN KEY (school_id) REFERENCES school (school_id) ON DELETE RESTRICT,
  CONSTRAINT fk_tsa_teacher FOREIGN KEY (teacher_id) REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_tsa_reviewer FOREIGN KEY (reviewed_by) REFERENCES `user` (user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;
