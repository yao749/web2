-- 0008：讨论区点赞
-- 学生对某条发言（尤其是老师/同学对自己错题提问的回复）点赞，一人对一条只能点一次，可取消。

CREATE TABLE IF NOT EXISTS course_discussion_like (
  id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  course_id VARCHAR(32) NOT NULL,
  message_id BIGINT NOT NULL,
  student_key VARCHAR(64) NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  UNIQUE KEY uk_msg_student (message_id, student_key),
  KEY idx_course_msg (course_id, message_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
