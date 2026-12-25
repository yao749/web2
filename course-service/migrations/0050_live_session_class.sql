-- 0050: 上课会话关联本次教学班。
-- Do not execute without administrator approval and a verified backup.
-- NULL 保留旧课程“整门课课堂”的兼容语义；新课堂由应用层校验班级已关联本课程。
-- 禁止删除仍被课堂引用的班级，避免 ON DELETE SET NULL 把班级课堂扩大为整门课可见。
ALTER TABLE class_session
  ADD COLUMN class_id VARCHAR(32) NULL COMMENT '本次上课班级；NULL 表示整门课课堂' AFTER course_id,
  ADD KEY idx_class_session_course_class (course_id, class_id, status, started_at),
  ADD CONSTRAINT fk_class_session_class FOREIGN KEY (class_id)
    REFERENCES school_class (id) ON DELETE RESTRICT;
