-- 0041: school-scoped roster and teacher imports (reviewed draft).
-- Do not execute on 127.0.0.1:3306/web2 or production without administrator approval.
-- Existing rows remain school_id=NULL (historical); new school-admin imports must write a school.

ALTER TABLE student
  ADD COLUMN school_id VARCHAR(32) NULL COMMENT '学校租户键；NULL=历史数据' AFTER id,
  ADD COLUMN school_scope_key VARCHAR(32)
    GENERATED ALWAYS AS (COALESCE(school_id, '')) STORED COMMENT '学校隔离键；历史数据归空租户',
  ADD KEY idx_student_school (school_id, class_name, enrollment_year),
  DROP INDEX uk_student,
  ADD UNIQUE KEY uk_student_school
    (school_scope_key, student_no, enrollment_year, class_name);

ALTER TABLE school_class
  ADD COLUMN school_id VARCHAR(32) NULL COMMENT '学校租户键；NULL=历史班级' AFTER id,
  ADD KEY idx_class_school (school_id, status, expires_at),
  ADD CONSTRAINT fk_class_school FOREIGN KEY (school_id)
    REFERENCES school (school_id) ON DELETE RESTRICT;

ALTER TABLE student_import
  ADD COLUMN school_id VARCHAR(32) NULL COMMENT '提交人学校；NULL=历史批次' AFTER teacher_name,
  ADD KEY idx_import_school (school_id, status, created_at),
  ADD CONSTRAINT fk_import_school FOREIGN KEY (school_id)
    REFERENCES school (school_id) ON DELETE RESTRICT;
