-- 0033_user_session.sql
-- 登录会话表：一个账号可有多台设备在线，支持设备列表、远程下线与信任设备。
-- 与 user.active_session_id（仅保留最后一次登录）并存，后者继续作为兼容字段更新。
-- 所有时间按 UTC 存储（应用侧 Utc::now().naive_utc()；迁移里用 UTC_TIMESTAMP()）。

CREATE TABLE IF NOT EXISTS `user_session` (
  `id` BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
  `sid` CHAR(32) NOT NULL COMMENT 'JWT 里的 sid，32 位十六进制',
  `user_id` VARCHAR(32) NOT NULL COMMENT '学号 / 工号',
  `role` VARCHAR(16) NOT NULL COMMENT 'STUDENT / TEACHER / ADMIN',
  `device_id` VARCHAR(64) NOT NULL COMMENT '服务端签发的设备标识（HttpOnly cookie）',
  `device_label` VARCHAR(120) NULL COMMENT '展示用设备名，如 Chrome on Windows',
  `ip` VARCHAR(45) NULL COMMENT '登录/最近活跃 IP',
  `ua` VARCHAR(255) NULL COMMENT 'User-Agent 截断',
  `created_at` DATETIME NOT NULL COMMENT '登录时间（UTC）',
  `last_seen_at` DATETIME NOT NULL COMMENT '最近活跃（UTC，5 分钟节流更新）',
  `expires_at` DATETIME NOT NULL COMMENT '绝对过期时间（UTC）',
  `remember_me` TINYINT NOT NULL DEFAULT 0 COMMENT '是否勾选记住此设备',
  `trusted_until` DATETIME NULL COMMENT '信任设备到期（UTC）',
  `revoked_at` DATETIME NULL COMMENT '下线时间（UTC）',
  `revoked_by` VARCHAR(64) NULL COMMENT '谁下的线：本人/管理员/系统',
  `revoke_reason` VARCHAR(32) NULL COMMENT 'logout / self_revoke / admin_revoke / password_change / password_reset / session_limit',
  PRIMARY KEY (`id`),
  UNIQUE KEY `uk_session_sid` (`sid`),
  KEY `idx_session_user_active` (`user_id`, `revoked_at`, `expires_at`),
  KEY `idx_session_last_seen` (`last_seen_at`),
  KEY `idx_session_device` (`device_id`),
  KEY `idx_session_expires` (`expires_at`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='登录会话/设备';

-- 回填当前在线会话：保证升级后已登录的 token 不会立刻失效。
-- 旧 token 的 exp 无法从库里还原，按 12 小时（历史默认 TTL）估算；
-- active_session_at 为空时以当前 UTC 时间兜底。
INSERT INTO `user_session`
  (`sid`, `user_id`, `role`, `device_id`, `device_label`, `ip`, `ua`,
   `created_at`, `last_seen_at`, `expires_at`, `remember_me`)
SELECT
  u.`active_session_id`,
  u.`user_id`,
  CAST(u.`role` AS CHAR),
  'legacy',
  '升级前的会话',
  NULL,
  NULL,
  COALESCE(u.`active_session_at`, UTC_TIMESTAMP()),
  COALESCE(u.`active_session_at`, UTC_TIMESTAMP()),
  DATE_ADD(COALESCE(u.`active_session_at`, UTC_TIMESTAMP()), INTERVAL 12 HOUR),
  0
FROM `user` u
WHERE u.`active_session_id` IS NOT NULL
  AND u.`active_session_id` <> ''
  AND u.`active_session_id` <> 'revoked'
ON DUPLICATE KEY UPDATE `sid` = VALUES(`sid`);
