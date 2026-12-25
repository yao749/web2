-- 0037: multi-school tenant identity tables (reviewed draft).
-- Draft only. Do not execute against 127.0.0.1:3306/web2 or production automatically.
-- Rationale and remaining decisions: docs/duplicate-capability-merge-plan-2026-12-09.md §10.8/§10.9.
-- This migration creates tenant identity tables only; it does not add school_id to
-- existing business tables and does not backfill user.school free text.

CREATE TABLE IF NOT EXISTS `school` (
  `school_id`  VARCHAR(32)  NOT NULL                COMMENT '不可变租户键，不用学校名',
  `name`       VARCHAR(100) NOT NULL                COMMENT '展示名称，可改',
  `status`     ENUM('active','suspended') NOT NULL DEFAULT 'active',
  `created_at` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at` DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`school_id`),
  UNIQUE KEY `uk_school_name` (`name`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='学校租户';

-- Membership state is separate from role state: suspending a member must not
-- erase historical roles, and each role can be disabled independently.
CREATE TABLE IF NOT EXISTS `user_school_member` (
  `school_id`  VARCHAR(32) NOT NULL,
  `user_id`    VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  `status`     ENUM('pending','active','disabled') NOT NULL DEFAULT 'pending',
  `created_at` DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at` DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`school_id`, `user_id`),
  KEY `idx_usm_user` (`user_id`, `status`),
  CONSTRAINT `fk_usm_school` FOREIGN KEY (`school_id`)
    REFERENCES `school` (`school_id`) ON DELETE RESTRICT,
  CONSTRAINT `fk_usm_user` FOREIGN KEY (`user_id`)
    REFERENCES `user` (`user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='全局用户与学校的成员关系';

CREATE TABLE IF NOT EXISTS `school_member_role` (
  `school_id`  VARCHAR(32) NOT NULL,
  `user_id`    VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  `role_key`   ENUM('student','teacher','school_admin') NOT NULL,
  `status`     ENUM('active','disabled') NOT NULL DEFAULT 'active',
  `created_at` DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  `updated_at` DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (`school_id`, `user_id`, `role_key`),
  KEY `idx_smr_role_status` (`school_id`, `role_key`, `status`),
  CONSTRAINT `fk_smr_member` FOREIGN KEY (`school_id`, `user_id`)
    REFERENCES `user_school_member` (`school_id`, `user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='学校成员角色；教师与学生互斥由授权事务强制';

-- Append-only audit for every role grant/revoke. Never delete or update rows:
-- enrollment and grade history must remain explainable after staff changes.
CREATE TABLE IF NOT EXISTS `school_member_role_audit` (
  `audit_id`   BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
  `school_id`  VARCHAR(32) NOT NULL,
  `user_id`    VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  `role_key`   ENUM('student','teacher','school_admin') NOT NULL,
  `action_key` ENUM('GRANT','REVOKE') NOT NULL,
  `actor_id`   VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  `reason`     VARCHAR(500) NOT NULL,
  `created_at` DATETIME    NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (`audit_id`),
  KEY `idx_smra_target` (`school_id`, `user_id`, `audit_id`),
  KEY `idx_smra_actor` (`actor_id`, `created_at`),
  CONSTRAINT `fk_smra_member` FOREIGN KEY (`school_id`, `user_id`)
    REFERENCES `user_school_member` (`school_id`, `user_id`) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci COMMENT='学校角色变更审计，只追加';