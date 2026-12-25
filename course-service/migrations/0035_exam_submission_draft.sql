-- 考试作答草稿：学生作答过程中把整份答案快照写在这里，交卷时才转正到 answers_json。
-- 到点未交卷的草稿由 course-service 后台巡检自动判分（auto_submitted=1）。
ALTER TABLE course_exam_submission
  ADD COLUMN draft_answers_json MEDIUMTEXT NULL AFTER answers_json,
  ADD COLUMN draft_saved_at DATETIME NULL AFTER draft_answers_json,
  ADD COLUMN draft_version BIGINT NOT NULL DEFAULT 0 AFTER draft_saved_at,
  ADD COLUMN auto_submitted TINYINT(1) NOT NULL DEFAULT 0 AFTER late;

-- 巡检只扫未交卷且有草稿的行；submitted_at 放前面，draft_saved_at 用于快速过滤。
CREATE INDEX idx_exam_submission_draft
  ON course_exam_submission (submitted_at, draft_saved_at);
