-- 0021：一门课程可以挂多个教学班
-- 只做课程与班级的关联，班级成员仍由 school_class / student 维护。
-- 看板、名单继续按课程汇总，后续需要可按 class_id 细分。

CREATE TABLE IF NOT EXISTS course_class (
  course_id  VARCHAR(32) NOT NULL COMMENT '课程编号',
  class_id   VARCHAR(32) NOT NULL COMMENT '班级编号（school_class.id）',
  created_at DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (course_id, class_id),
  KEY idx_course_class_class (class_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='课程-教学班关联';
