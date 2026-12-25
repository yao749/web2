-- 0056：登录 IP 白名单（小管理员申请 / 大管理员审批或直接管理）。
-- approved 行由应用启动时加载到共享白名单，审批/直加/移除后立即刷新；
-- 白名单只绕过按 IP 的登录限流与失败封禁，不绕过账号自身密码错误锁定。
CREATE TABLE IF NOT EXISTS `login_ip_whitelist` (
  `entry_id` BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
  `school_id` VARCHAR(32) NOT NULL,
  `ip_cidr` VARCHAR(64) NOT NULL,
  `reason` VARCHAR(500) NOT NULL DEFAULT '',
  `status` ENUM('pending','approved','rejected') NOT NULL DEFAULT 'pending',
  `requested_by` VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  `reviewed_by` VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NULL,
  `reviewed_at` DATETIME NULL,
  `review_note` VARCHAR(500) NOT NULL DEFAULT '',
  `created_at` DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at` DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`entry_id`),
  UNIQUE KEY `uk_login_ip_whitelist_school_ip` (`school_id`, `ip_cidr`),
  KEY `idx_login_ip_whitelist_status` (`status`, `created_at`),
  KEY `idx_login_ip_whitelist_ip` (`ip_cidr`),
  CONSTRAINT `fk_liwl_school` FOREIGN KEY (`school_id`)
    REFERENCES `school` (`school_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='学校登录出口 IP 白名单申请与生效记录';

CREATE TABLE IF NOT EXISTS `login_ip_whitelist_audit` (
  `audit_id` BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
  `entry_id` BIGINT UNSIGNED NOT NULL,
  `school_id` VARCHAR(32) NOT NULL,
  `ip_cidr` VARCHAR(64) NOT NULL,
  `action_key` ENUM('SUBMIT','APPROVE','REJECT','DIRECT_ADD','REMOVE') NOT NULL,
  `actor_id` VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  `note` VARCHAR(500) NOT NULL DEFAULT '',
  `created_at` DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`audit_id`),
  KEY `idx_login_ip_whitelist_audit_entry` (`entry_id`, `audit_id`),
  KEY `idx_login_ip_whitelist_audit_school` (`school_id`, `audit_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='登录 IP 白名单审计，只追加';