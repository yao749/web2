-- 课程科目：同一位老师可以同时教数学、物理等，课程需要按科目归类。
-- 默认“其他”是为了兼容历史课程，真正的科目由教师端新建/编辑时写入。
ALTER TABLE course ADD COLUMN subject VARCHAR(20) NOT NULL DEFAULT '其他' AFTER teacher_id;
