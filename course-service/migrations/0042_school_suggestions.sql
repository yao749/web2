-- 0042: school-scoped teacher suggestions (reviewed draft).
-- Do not execute without administrator approval and a verified backup.
-- Historical rows remain school_id=NULL and visible only to the platform admin.

ALTER TABLE teacher_suggestion
  ADD COLUMN school_id VARCHAR(32) NULL COMMENT '提交人学校；NULL=历史建议' AFTER teacher_name,
  ADD KEY idx_suggestion_school (school_id, status, created_at),
  ADD CONSTRAINT fk_suggestion_school FOREIGN KEY (school_id)
    REFERENCES school (school_id) ON DELETE RESTRICT;
