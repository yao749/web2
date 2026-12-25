-- 0007：讨论区支持“针对某道错题提问”
-- 学生从作答结果里挑一道错题发起提问，消息带上课件/题目/题干/自己的答案，
-- 教师端就能直接看到“哪份课件的哪道题、学生写了什么”，不用再问一遍。

ALTER TABLE course_discussion
  ADD COLUMN material_id VARCHAR(64) NULL AFTER body,
  ADD COLUMN question_id VARCHAR(64) NULL AFTER material_id,
  ADD COLUMN question_text VARCHAR(300) NULL AFTER question_id,
  ADD COLUMN student_answer VARCHAR(200) NULL AFTER question_text;

CREATE INDEX idx_course_material ON course_discussion (course_id, material_id);
