-- 0057：教师端「全屏课件」状态同步到课堂会话。
-- 教师进入/退出全屏大屏时更新该字段，学生端轮询 /follow 后自动进入/退出全屏课件视图。
-- 默认 0，不影响旧客户端；课程结束后随会话状态失效。
ALTER TABLE class_session
  ADD COLUMN stage_fullscreen TINYINT(1) NOT NULL DEFAULT 0
    COMMENT '教师端是否正在全屏展示课件：1=是，0=否' AFTER follow_enabled;