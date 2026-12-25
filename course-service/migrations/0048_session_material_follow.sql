-- 课堂会话的学生课件跟随开关。
-- Do not execute without administrator approval and a verified backup.
-- 默认开启，保持既有课堂自动跟随行为；关闭后学生可自主阅读。
ALTER TABLE class_session
  ADD COLUMN follow_enabled TINYINT(1) NOT NULL DEFAULT 1
    COMMENT '学生是否自动跟随教师切换课件：1=跟随，0=自主阅读' AFTER status;
