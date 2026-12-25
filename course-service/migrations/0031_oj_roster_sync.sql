-- 0031: apply AFTER 0030, reviewed and backed up explicitly. Never auto-run on startup.
-- Ownership is attached to the exact class_student row. Removing/re-adding a row manually
-- cannot preserve platform ownership, so a later sync will treat it as manual.
-- Charset/collation must match the existing OJ schema (sql/schema.sql).
CREATE TABLE IF NOT EXISTS platform_synced_member (
  oj_class_id BIGINT NOT NULL,
  oj_user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  course_class_id VARCHAR(32) NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (oj_class_id, oj_user_id),
  KEY idx_platform_synced_course (course_class_id),
  UNIQUE KEY uk_platform_synced_course_user (course_class_id, oj_user_id),
  CONSTRAINT fk_platform_synced_member FOREIGN KEY (oj_class_id, oj_user_id)
    REFERENCES class_student (class_id, student_id) ON DELETE CASCADE,
  CONSTRAINT fk_platform_synced_mapping FOREIGN KEY (course_class_id)
    REFERENCES school_class (id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- Serialize administrative mappings/sync without relying on a process-local lock.
CREATE TABLE IF NOT EXISTS platform_mapping_lock (
  id TINYINT NOT NULL PRIMARY KEY
) ENGINE=InnoDB;
INSERT IGNORE INTO platform_mapping_lock (id) VALUES (1);

-- Audit every explicit association change and each confirmed synchronization.
CREATE TABLE IF NOT EXISTS platform_mapping_audit (
  id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  actor_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  action VARCHAR(40) NOT NULL,
  details JSON NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  KEY idx_platform_mapping_audit_created (created_at),
  KEY idx_platform_mapping_audit_actor (actor_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;
