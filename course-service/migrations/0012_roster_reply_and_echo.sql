-- 0012：课程学生名单 + 讨论区“针对某条回复”
-- 1) course_student：教师粘贴的班级名单，用于看板算“谁还没提交/没来”
-- 2) course_discussion.reply_to：教师回复指向具体某条发言，学生端可显示引用

CREATE TABLE IF NOT EXISTS course_student (
  id           BIGINT      NOT NULL AUTO_INCREMENT,
  course_id    VARCHAR(32) NOT NULL,
  student_key  VARCHAR(64) NOT NULL COMMENT '归一化学号（小写去空格）',
  student_name VARCHAR(60) NOT NULL DEFAULT '',
  created_at   DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  UNIQUE KEY uk_course_student (course_id, student_key),
  KEY idx_course_student_course (course_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='课程学生名单（教师维护，用于考勤/未提交统计）';

ALTER TABLE course_discussion ADD COLUMN reply_to BIGINT NULL COMMENT '教师回复指向的发言 id';
