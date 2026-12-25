-- 课程文件分类：'material' = 资料（学生和教师都能下载），'plan' = 教案/教学设计（仅教师可见）。
-- 默认 material 兼容历史数据；plan 强制 visible=0，学生端永远拿不到。
ALTER TABLE course_file ADD COLUMN category VARCHAR(16) NOT NULL DEFAULT 'material' AFTER kind;
