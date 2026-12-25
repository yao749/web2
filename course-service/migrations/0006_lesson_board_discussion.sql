-- 0006：课堂看板数据 + 课程讨论区（2026-11-24）
-- 1) 课程级讨论区开关：默认关闭，教师开启后学生才能发言
-- 2) 讨论消息表：学生自报学号/姓名，按课程聚合并按时间排序

ALTER TABLE course ADD COLUMN discussion_open TINYINT(1) NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS course_discussion (
  id BIGINT NOT NULL AUTO_INCREMENT,
  course_id VARCHAR(32) NOT NULL,
  student_key VARCHAR(64) NOT NULL,
  student_name VARCHAR(60) NOT NULL,
  body VARCHAR(600) NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  KEY idx_course_time (course_id, created_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
