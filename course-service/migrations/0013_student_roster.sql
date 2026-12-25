-- 0013：全校学生名册 + Excel 导入审批
-- 1) student：学号 + 入学年份 + 班级 唯一键，管理员维护的全校学生库
-- 2) student_import：导入批次。教师只能上传 Excel 送审（PENDING），
--    管理员批准后才写入 student；管理员自己上传则直接 APPROVED 并入库。

CREATE TABLE IF NOT EXISTS student (
  id              BIGINT       NOT NULL AUTO_INCREMENT,
  student_no      VARCHAR(32)  NOT NULL COMMENT '学号',
  enrollment_year SMALLINT     NOT NULL COMMENT '入学年份，如 2024',
  class_name      VARCHAR(100) NOT NULL COMMENT '班级名称',
  student_name    VARCHAR(60)  NOT NULL DEFAULT '' COMMENT '姓名',
  created_at      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at      DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  UNIQUE KEY uk_student (student_no, enrollment_year, class_name),
  KEY idx_student_class (class_name, enrollment_year)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='全校学生名册（Excel 导入，管理员审批维护）';

CREATE TABLE IF NOT EXISTS student_import (
  id           VARCHAR(32)  NOT NULL,
  teacher_id   VARCHAR(32)  NOT NULL COMMENT '提交教师',
  teacher_name VARCHAR(50)  NOT NULL DEFAULT '',
  file_name    VARCHAR(255) NOT NULL COMMENT '原始 Excel 文件名',
  status       ENUM('PENDING','APPROVED','REJECTED') NOT NULL DEFAULT 'PENDING',
  row_count    INT          NOT NULL DEFAULT 0,
  rows_json    MEDIUMTEXT   NOT NULL COMMENT '解析出的学生行（JSON），批准时据此入库',
  review_note  VARCHAR(200) NOT NULL DEFAULT '' COMMENT '审批备注',
  reviewed_by  VARCHAR(32)  NULL COMMENT '审批管理员',
  reviewed_at  DATETIME     NULL,
  created_at   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (id),
  KEY idx_import_status (status, created_at),
  KEY idx_import_teacher (teacher_id, created_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='学生名册导入批次（教师送审，管理员审批）';