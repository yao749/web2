-- 0039: school admin application workflow. Review before execution.
-- A school_admin role is earned through teacher application and platform-admin
-- approval; it is never a standalone global account or a replacement for teacher.
CREATE TABLE IF NOT EXISTS `school_admin_application` (
  `application_id` BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
  `school_id` VARCHAR(32) NOT NULL,
  `user_id` VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  `status` ENUM('pending','approved','rejected') NOT NULL DEFAULT 'pending',
  `reason` VARCHAR(500) NOT NULL,
  `review_note` VARCHAR(500) NOT NULL DEFAULT '',
  `reviewed_by` VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NULL,
  `reviewed_at` DATETIME NULL,
  `pending_user_id` VARCHAR(32) COLLATE utf8mb4_0900_ai_ci GENERATED ALWAYS AS (CASE WHEN status='pending' THEN user_id ELSE NULL END) STORED,
  `created_at` DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at` DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`application_id`),
  UNIQUE KEY `uk_school_admin_pending_application` (`school_id`, `pending_user_id`),
  KEY `idx_school_admin_review` (`status`, `created_at`),
  CONSTRAINT `fk_saa_member` FOREIGN KEY (`school_id`, `user_id`)
    REFERENCES `user_school_member` (`school_id`, `user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='教师申请学校小管理员，平台主管理员审批';

-- Status history is append-only; the request row holds the current decision.
CREATE TABLE IF NOT EXISTS `school_admin_application_audit` (
  `audit_id` BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
  `application_id` BIGINT UNSIGNED NOT NULL,
  `action_key` ENUM('SUBMIT','APPROVE','REJECT') NOT NULL,
  `actor_id` VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  `note` VARCHAR(500) NOT NULL DEFAULT '',
  `created_at` DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`audit_id`),
  KEY `idx_saaa_application` (`application_id`, `audit_id`),
  CONSTRAINT `fk_saaa_application` FOREIGN KEY (`application_id`)
    REFERENCES `school_admin_application` (`application_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='小管理员申请审批审计，只追加';
