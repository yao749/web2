-- 单设备登录：每个账号只保留一个当前在线会话。
-- 新设备登录时覆盖 active_session_id，旧 token 里的 sid 不再匹配，旧设备立即失效。
ALTER TABLE user
  ADD COLUMN active_session_id varchar(64) NULL COMMENT '当前在线会话ID（单设备登录）' AFTER must_change_pwd,
  ADD COLUMN active_session_at datetime NULL COMMENT '当前会话登录时间' AFTER active_session_id;
