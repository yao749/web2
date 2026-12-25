-- 0046: 多班成员模型（reviewed draft，禁止自动执行）。
-- 依赖：现有 school_class / student / course_class / course_student；
--       若已执行 0041，则沿用其 school_id；本脚本不重复添加该列。
-- 目标：学生资料一份、行政班归属一份、实际班级成员关系多条。
-- course_student 仅保留不在所关联班级内的课程例外学生。

SET NAMES utf8mb4;

-- 0) 必须在任何 DDL 前拒绝有歧义的旧课程名单；SIGNAL 会终止当前执行。
--    未匹配 student 的匿名/外部例外学生允许保留，不参与自动去重。
SET @duplicate_student_no_count := (
  SELECT COUNT(*) FROM (
    SELECT student_no FROM student GROUP BY student_no HAVING COUNT(*) > 1
  ) AS duplicates
);
SET @ambiguous_roster_count := (
  SELECT COUNT(*) FROM course_student cs
  JOIN student s ON s.student_no = cs.student_key
  WHERE NOT (BINARY s.student_name = BINARY cs.student_name)
);
SET @unresolved_roster_count := (
  SELECT COUNT(*) FROM course_student cs
  LEFT JOIN student s ON s.student_no = cs.student_key
  WHERE s.id IS NULL
);
-- 匿名例外保留，但若它实为某行政班成员而姓名缺失，自动按学号补名有风险。
-- 这里只把“存在未匹配记录”列为人工检查项，不直接拒绝；清理语句本身不会命中这些记录。
SET @unsafe_cleanup := (@duplicate_student_no_count > 0)
  OR (@ambiguous_roster_count > 0);

-- MySQL 不允许在 IF 外直接使用 SIGNAL，使用动态 PREPARE 触发标准错误。
SET @abort_sql := IF(@unsafe_cleanup = 1,
  'SIGNAL SQLSTATE ''45000'' SET MESSAGE_TEXT = ''0046 拒绝执行：旧课程名单存在跨校相同学号或姓名不一致，请先显式核对并整理''',
  'DO 0');
PREPARE abort_stmt FROM @abort_sql;
EXECUTE abort_stmt;
DEALLOCATE PREPARE abort_stmt;
SELECT @duplicate_student_no_count AS duplicate_student_nos,
       @ambiguous_roster_count AS ambiguous_rosters,
       @unresolved_roster_count AS unresolved_rosters;

-- 1) 班级类型：行政班 / 兴趣班或社团。存量班级保持原语义。
ALTER TABLE school_class
  ADD COLUMN class_type ENUM('homeroom','interest')
    NOT NULL DEFAULT 'homeroom' AFTER class_name,
  ADD COLUMN description VARCHAR(500) NOT NULL DEFAULT '' AFTER enrollment_year,
  ADD KEY idx_class_type_lookup (class_type, class_name, enrollment_year, status);

-- 2) 保留原 class_id 作为兼容字段，新增语义明确的 home_class_id。
--    home_class_id 由 class_id 生成，旧代码仍可读写 class_id，新代码只读行政班归属。
ALTER TABLE student
  ADD COLUMN home_class_id VARCHAR(32)
    GENERATED ALWAYS AS (class_id) STORED COMMENT '行政班；兴趣班成员写入 class_member' AFTER class_id,
  ADD KEY idx_student_home_class (home_class_id, id);

-- 3) 班级成员关系：一个学生可加入多个兴趣班，退出保留历史。
CREATE TABLE class_member (
  id BIGINT NOT NULL AUTO_INCREMENT,
  class_id VARCHAR(32) NOT NULL COMMENT 'school_class.id',
  student_id BIGINT NOT NULL COMMENT 'student.id',
  status ENUM('active','left') NOT NULL DEFAULT 'active',
  joined_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  left_at DATETIME NULL,
  note VARCHAR(200) NOT NULL DEFAULT '',
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  UNIQUE KEY uk_class_member (class_id, student_id),
  KEY idx_member_student_status (student_id, status, class_id),
  CONSTRAINT fk_cm_class FOREIGN KEY (class_id)
    REFERENCES school_class (id) ON DELETE CASCADE,
  CONSTRAINT fk_cm_student FOREIGN KEY (student_id)
    REFERENCES student (id) ON DELETE CASCADE,
  CONSTRAINT ck_cm_left_time CHECK (
    (status = 'active' AND left_at IS NULL) OR
    (status = 'left' AND left_at IS NOT NULL)
  )
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci
  COMMENT='班级成员；支持行政班和多个兴趣班，退出不删除学生资料';

-- 4) 行政班历史成员也纳入统一关系，确保看板和权限查询只依赖 class_member。
INSERT INTO class_member (class_id, student_id, status, joined_at, left_at, note)
SELECT sc.id AS class_id, s.id AS student_id, 'active' AS status,
       s.created_at AS joined_at, NULL AS left_at,
       '由 0046 从历史行政班归属迁移' AS note
FROM student s
JOIN school_class sc ON sc.id = s.class_id AND sc.class_type = 'homeroom'
ON DUPLICATE KEY UPDATE note = '由 0046 从历史行政班归属迁移';

-- 5) 课程全量名单迁移为例外名单：仅当学生不属于该课程任何关联班级时保留。
--    第 0 步已拒绝跨校相同学号和姓名不一致；未匹配 student 的匿名例外原样保留。
UPDATE course_student cs
JOIN course_class cc ON cc.course_id = cs.course_id
JOIN student s ON s.student_no = cs.student_key
JOIN class_member cm ON cm.class_id = cc.class_id
  AND cm.student_id = s.id AND cm.status = 'active'
SET cs.student_name = s.student_name;

DELETE cs
FROM course_student cs
JOIN course_class cc ON cc.course_id = cs.course_id
JOIN student s ON s.student_no = cs.student_key
JOIN class_member cm ON cm.class_id = cc.class_id
  AND cm.student_id = s.id AND cm.status = 'active';

-- 6) 有效课程名单视图：关联班级的当前成员 + 课程例外学生。
--    前置检查已拒绝跨校相同学号等歧义，视图仅折叠可明确识别的同一学生。
CREATE OR REPLACE VIEW v_course_roster AS
SELECT cs.course_id, cs.student_key, cs.student_name, 'exception' AS source,
       CAST(NULL AS SIGNED) AS student_id, NULL AS class_id
FROM course_student cs
UNION
SELECT cc.course_id, s.student_no, s.student_name, 'class_member' AS source,
       s.id AS student_id, cm.class_id
FROM course_class cc
JOIN class_member cm ON cm.class_id = cc.class_id AND cm.status = 'active'
JOIN student s ON s.id = cm.student_id
JOIN school_class sc ON sc.id = cm.class_id AND sc.status = 'active';

CREATE OR REPLACE VIEW v_class_member_active AS
SELECT cm.id, cm.class_id, cm.student_id, cm.joined_at, cm.left_at, cm.note,
       sc.class_name, sc.class_type, sc.enrollment_year, sc.owner_id,
       s.student_no, s.student_name, s.home_class_id
FROM class_member cm
JOIN school_class sc ON sc.id = cm.class_id
JOIN student s ON s.id = cm.student_id
WHERE cm.status = 'active' AND sc.status = 'active';

-- 说明：
-- * class_id 保留为旧代码兼容字段；新业务禁止用它表达兴趣班归属。
-- * 新兴趣班必须 class_type='interest'，成员只写 class_member。
-- * 学生登录账号仍通过既有显式绑定表关联，禁止按学号或姓名自动授权。
-- * 本迁移不回填 school_id；若 0041 已执行，新数据仍由应用服务写入学校键。
