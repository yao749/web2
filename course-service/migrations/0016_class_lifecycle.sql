-- 0016：班级一年有效期 + 到期自动解绑
-- 1) school_class：班级实体。owner_id 为科任老师ID；NULL 表示管理员维护的全校班级。
--    存活时间 = created_at + 1 年（expires_at）。到期由后台清扫置 expired 并解绑学生。
-- 2) student.class_id：学生当前绑定的班级；到期解绑置 NULL（学生仍保留在全校库）。
-- 3) 存量数据回填：按 (class_name, enrollment_year) 建管理员班级（owner NULL），有效期从今起一年。

CREATE TABLE IF NOT EXISTS school_class (
  id              VARCHAR(32)  NOT NULL,
  class_name      VARCHAR(100) NOT NULL COMMENT '班级名称',
  enrollment_year SMALLINT     NOT NULL COMMENT '入学年份',
  owner_id        VARCHAR(32)  NULL COMMENT '科任老师ID；NULL=管理员全校班级',
  status          ENUM('active','expired') NOT NULL DEFAULT 'active',
  created_at      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  expires_at      DATETIME     NOT NULL COMMENT 'created_at + 1 年',
  expired_at      DATETIME     NULL,
  PRIMARY KEY (id),
  KEY idx_class_lookup (class_name, enrollment_year, status),
  KEY idx_class_owner (owner_id, status),
  KEY idx_class_due (status, expires_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='班级（一年有效期，到期自动解绑）';

ALTER TABLE student
  ADD COLUMN class_id VARCHAR(32) NULL COMMENT '当前绑定班级；到期解绑置NULL' AFTER class_name,
  ADD KEY idx_student_classid (class_id);

-- 回填存量班级（管理员全校），有效期从今起一年
INSERT INTO school_class (id, class_name, enrollment_year, owner_id, status, created_at, expires_at)
SELECT REPLACE(UUID(), '-', ''), s.class_name, s.enrollment_year, NULL, 'active', NOW(),
       DATE_ADD(NOW(), INTERVAL 1 YEAR)
FROM (SELECT DISTINCT class_name, enrollment_year FROM student) s;

UPDATE student st
JOIN school_class c
  ON c.class_name = st.class_name
 AND c.enrollment_year = st.enrollment_year
 AND c.owner_id IS NULL
SET st.class_id = c.id;