-- 0032: teacher subject qualifications and module capabilities.
-- Review, back up, and apply explicitly; never auto-run at startup.
-- Existing teachers receive no implicit grants.
CREATE TABLE IF NOT EXISTS platform_capability_catalog (
  capability_key VARCHAR(64) NOT NULL PRIMARY KEY,
  title VARCHAR(100) NOT NULL,
  enabled TINYINT(1) NOT NULL DEFAULT 1,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

INSERT IGNORE INTO platform_capability_catalog (capability_key, title) VALUES
  ('programming', '编程与评测'),
  ('chemistry_virtual_lab', '化学虚拟实验'),
  ('physics_virtual_lab', '物理虚拟实验');

CREATE TABLE IF NOT EXISTS teacher_platform_capability (
  teacher_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  capability_key VARCHAR(64) NOT NULL,
  granted_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  granted_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (teacher_id, capability_key),
  KEY idx_teacher_capability_key (capability_key),
  CONSTRAINT fk_teacher_capability_user FOREIGN KEY (teacher_id) REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_teacher_capability_catalog FOREIGN KEY (capability_key) REFERENCES platform_capability_catalog (capability_key),
  CONSTRAINT fk_teacher_capability_actor FOREIGN KEY (granted_by) REFERENCES `user` (user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE IF NOT EXISTS platform_account_oj_identity (
  platform_user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL PRIMARY KEY,
  oj_user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL UNIQUE,
  mapped_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  mapped_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  CONSTRAINT fk_platform_account_platform FOREIGN KEY (platform_user_id) REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_platform_account_oj FOREIGN KEY (oj_user_id) REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_platform_account_actor FOREIGN KEY (mapped_by) REFERENCES `user` (user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE IF NOT EXISTS platform_teacher_identity (
  platform_teacher_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL PRIMARY KEY,
  oj_user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL UNIQUE,
  mapped_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  mapped_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  CONSTRAINT fk_platform_teacher_identity_platform FOREIGN KEY (platform_teacher_id) REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_platform_teacher_identity_oj FOREIGN KEY (oj_user_id) REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_platform_teacher_identity_actor FOREIGN KEY (mapped_by) REFERENCES `user` (user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE IF NOT EXISTS teacher_subject_qualification (
  teacher_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  subject VARCHAR(80) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  granted_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  granted_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (teacher_id, subject),
  CONSTRAINT fk_teacher_subject_user FOREIGN KEY (teacher_id) REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_teacher_subject_actor FOREIGN KEY (granted_by) REFERENCES `user` (user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE IF NOT EXISTS platform_capability_audit (
  id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  actor_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  teacher_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  action VARCHAR(32) NOT NULL,
  target_key VARCHAR(80) NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  KEY idx_capability_audit_created (created_at),
  KEY idx_capability_audit_teacher (teacher_id),
  CONSTRAINT fk_capability_audit_actor FOREIGN KEY (actor_id) REFERENCES `user` (user_id),
  CONSTRAINT fk_capability_audit_teacher FOREIGN KEY (teacher_id) REFERENCES `user` (user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;
