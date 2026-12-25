-- 0013：上课会话心跳（last_seen_at）
--
-- 背景：教师关浏览器 / 断电时不会有“下课”请求，class_session 里那条记录会一直停在 LIVE，
-- 学生端就永远显示“正在上课”。之前的办法是按 started_at 判一个 6 小时窗口，粒度太粗。
-- 现在由教师端的轮询（GET /api/teacher/courses/:id/live，12 秒一次）续期 last_seen_at，
-- 空闲超过 LIVE_SESSION_IDLE_MINUTES（默认 45 分钟）即判定掉线、自动结束。

ALTER TABLE class_session
  ADD COLUMN last_seen_at DATETIME NULL
  COMMENT '教师端最近一次心跳（UTC 朴素时间）' AFTER started_at;

-- 巡检按 status + last_seen_at 扫，走这个索引
ALTER TABLE class_session ADD KEY idx_session_live (status, last_seen_at);

-- 存量数据：还在 LIVE 的行按 started_at 补一次心跳，
-- 否则新逻辑会把它们当成“从未心跳过”而立刻判死（虽然结果也是结束，但时间点不好解释）
UPDATE class_session SET last_seen_at = started_at WHERE last_seen_at IS NULL;
