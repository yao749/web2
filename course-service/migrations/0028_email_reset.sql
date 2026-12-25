-- 0028: 邮箱绑定 + 邮箱验证码重置密码
-- user 增加邮箱与验证标记；邮箱唯一（允许多个 NULL）。
ALTER TABLE user
  ADD COLUMN email VARCHAR(254) NULL DEFAULT NULL AFTER school,
  ADD COLUMN email_verified TINYINT NOT NULL DEFAULT 0 AFTER email,
  ADD UNIQUE KEY uk_user_email (email);

-- 邮箱验证码：哈希存储、10 分钟有效、一次性消费。
-- purpose: BIND=绑定邮箱 RESET=重置密码。
CREATE TABLE email_code (
  id BIGINT AUTO_INCREMENT PRIMARY KEY,
  email VARCHAR(254) NOT NULL,
  purpose VARCHAR(8) NOT NULL,
  code_hash CHAR(64) NOT NULL,
  expires_at DATETIME NOT NULL,
  used TINYINT NOT NULL DEFAULT 0,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  KEY idx_email_code (email, purpose, used)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;