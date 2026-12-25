-- 讨论区支持教师发言：加一个 is_teacher 标记，学生端据此显示“老师”徽标
ALTER TABLE course_discussion
  ADD COLUMN is_teacher TINYINT NOT NULL DEFAULT 0 COMMENT '教师发言 1 / 学生 0'
  AFTER student_answer;
