-- 0017：课程转让（教师发起，管理员审批）
-- 批准后才变更 course.teacher_id；拒绝只改批次状态。同课同时只允许一条待审。

CREATE TABLE IF NOT EXISTS course_transfer (
  id             VARCHAR(32)  NOT NULL,
  course_id      VARCHAR(32)  NOT NULL,
  course_title   VARCHAR(200) NOT NULL DEFAULT '',
  from_teacher   VARCHAR(32)  NOT NULL COMMENT '转让方',
  from_name      VARCHAR(50)  NOT NULL DEFAULT '',
  to_teacher     VARCHAR(32)  NOT NULL COMMENT '接收方',
  to_name        VARCHAR(50)  NOT NULL DEFAULT '',
  status         ENUM('PENDING','APPROVED','REJECTED') NOT NULL DEFAULT 'PENDING',
  note           VARCHAR(200) NOT NULL DEFAULT '' COMMENT '转让说明',
  review_note    VARCHAR(200) NOT NULL DEFAULT '',
  reviewed_by    VARCHAR(32)  NULL,
  reviewed_at    DATETIME     NULL,
  created_at     DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  KEY idx_transfer_course (course_id, status),
  KEY idx_transfer_from (from_teacher, created_at),
  KEY idx_transfer_to (to_teacher, status),
  KEY idx_transfer_status (status, created_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='课程转让申请（管理员审批）';