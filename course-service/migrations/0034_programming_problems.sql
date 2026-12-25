-- 0034: platform-native programming catalog and explicit course/student authorization.
-- This migration is a reviewed draft only. Do not apply to production automatically.
-- creator_id references the platform account; no legacy OJ user/class/exam tables are used.
CREATE TABLE IF NOT EXISTS programming_problem (
  problem_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  title VARCHAR(200) NOT NULL,
  description MEDIUMTEXT NULL,
  difficulty TINYINT NOT NULL,
  time_limit_ms INT NOT NULL,
  memory_limit_mb INT NOT NULL,
  language_key VARCHAR(32) NOT NULL,
  is_public TINYINT(1) NOT NULL DEFAULT 0,
  creator_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  archived_at DATETIME NULL,
  KEY idx_programming_problem_creator_created (creator_id, created_at, problem_id),
  KEY idx_programming_problem_public_created (is_public, created_at, problem_id),
  CONSTRAINT fk_programming_problem_creator FOREIGN KEY (creator_id)
    REFERENCES `user` (user_id) ON DELETE RESTRICT,
  CONSTRAINT ck_programming_problem_difficulty CHECK (difficulty BETWEEN 1 AND 3),
  CONSTRAINT ck_programming_problem_time CHECK (time_limit_ms BETWEEN 1 AND 60000),
  CONSTRAINT ck_programming_problem_memory CHECK (memory_limit_mb BETWEEN 1 AND 4096)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- Input and expected output are stored as binary data to preserve exact judge bytes.
-- Public reads are separately constrained to published problems and is_sample=1.
CREATE TABLE IF NOT EXISTS programming_test_case (
  case_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  problem_id BIGINT NOT NULL,
  input_data MEDIUMBLOB NOT NULL,
  expected_output MEDIUMBLOB NOT NULL,
  score INT NOT NULL DEFAULT 0,
  is_sample TINYINT(1) NOT NULL DEFAULT 0,
  is_private TINYINT(1) NOT NULL DEFAULT 1,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  KEY idx_programming_case_problem (problem_id, case_id),
  CONSTRAINT fk_programming_case_problem FOREIGN KEY (problem_id)
    REFERENCES programming_problem (problem_id) ON DELETE RESTRICT,
  CONSTRAINT ck_programming_case_score CHECK (score BETWEEN 0 AND 100),
  CONSTRAINT ck_programming_case_visibility CHECK (is_private = 1 OR is_sample = 1)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- A roster record is linked to exactly one authenticated platform student by an
-- explicit administrator action; no student number/name matching is performed.
CREATE TABLE IF NOT EXISTS platform_student_roster_identity (
  roster_student_id BIGINT NOT NULL PRIMARY KEY,
  platform_user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL UNIQUE,
  mapped_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  CONSTRAINT fk_program_roster_identity_student FOREIGN KEY (roster_student_id)
    REFERENCES student (id) ON DELETE RESTRICT,
  CONSTRAINT fk_program_roster_identity_user FOREIGN KEY (platform_user_id)
    REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_program_roster_identity_actor FOREIGN KEY (mapped_by)
    REFERENCES `user` (user_id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- Only the owning teacher can assign their own problem to their own course.
CREATE TABLE IF NOT EXISTS programming_course_assignment (
  problem_id BIGINT NOT NULL,
  course_id VARCHAR(32) NOT NULL,
  assigned_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (problem_id, course_id),
  KEY idx_programming_assignment_course (course_id, problem_id),
  CONSTRAINT fk_programming_assignment_problem FOREIGN KEY (problem_id)
    REFERENCES programming_problem (problem_id) ON DELETE RESTRICT,
  CONSTRAINT fk_programming_assignment_course FOREIGN KEY (course_id)
    REFERENCES course (course_id) ON DELETE CASCADE,
  CONSTRAINT fk_programming_assignment_teacher FOREIGN KEY (assigned_by)
    REFERENCES `user` (user_id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- Platform-native programming submissions, idempotent retry keys and immutable judge snapshots.
-- Redis is only a dispatch signal; submission and snapshot rows remain the source of truth.
CREATE TABLE IF NOT EXISTS programming_submission (
  submission_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  student_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  problem_id BIGINT NOT NULL,
  course_id VARCHAR(32) NOT NULL,
  exam_id VARCHAR(32) NULL,
  request_key VARCHAR(64) NOT NULL,
  source_hash BINARY(32) NOT NULL,
  language_key VARCHAR(32) NOT NULL,
  source_code MEDIUMBLOB NOT NULL,
  time_limit_ms INT NOT NULL,
  memory_limit_mb INT NOT NULL,
  status VARCHAR(16) NOT NULL DEFAULT 'QUEUED',
  score INT NOT NULL DEFAULT 0,
  total_score INT NOT NULL DEFAULT 0,
  compile_log MEDIUMTEXT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  started_at DATETIME NULL,
  finished_at DATETIME NULL,
  attempts INT NOT NULL DEFAULT 0,
  lease_token CHAR(32) NULL,
  lease_until DATETIME NULL,
  UNIQUE KEY uq_programming_submission_retry (student_id, request_key),
  KEY idx_programming_submission_pending (status, submission_id),
  KEY idx_programming_submission_student_pending (student_id, status),
  KEY idx_programming_submission_student (student_id, created_at, submission_id),
  KEY idx_programming_submission_exam (exam_id, status),
  CONSTRAINT fk_programming_submission_student FOREIGN KEY (student_id) REFERENCES `user` (user_id) ON DELETE RESTRICT,
  CONSTRAINT fk_programming_submission_problem FOREIGN KEY (problem_id) REFERENCES programming_problem (problem_id) ON DELETE RESTRICT,
  CONSTRAINT fk_programming_submission_course FOREIGN KEY (course_id) REFERENCES course (course_id) ON DELETE RESTRICT,
  CONSTRAINT ck_programming_submission_status CHECK (status IN ('QUEUED','RUNNING','AC','WA','TLE','MLE','RE','CE')),
  CONSTRAINT ck_programming_submission_score CHECK (score >= 0 AND total_score >= 0 AND score <= total_score)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

CREATE TABLE IF NOT EXISTS programming_submission_case (
  submission_id BIGINT NOT NULL,
  case_no INT NOT NULL,
  status VARCHAR(16) NOT NULL,
  exec_time_ms INT NOT NULL DEFAULT 0,
  exec_memory_kb INT NOT NULL DEFAULT 0,
  score INT NOT NULL DEFAULT 0,
  PRIMARY KEY (submission_id, case_no),
  CONSTRAINT fk_programming_submission_case_submission FOREIGN KEY (submission_id) REFERENCES programming_submission (submission_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- Snapshot private cases at submit time; worker never trusts client-provided expected output.
CREATE TABLE IF NOT EXISTS programming_submission_judge_case (
  submission_id BIGINT NOT NULL,
  case_no INT NOT NULL,
  input_data MEDIUMBLOB NOT NULL,
  expected_output MEDIUMBLOB NOT NULL,
  score INT NOT NULL,
  PRIMARY KEY (submission_id, case_no),
  CONSTRAINT fk_programming_judge_case_submission FOREIGN KEY (submission_id) REFERENCES programming_submission (submission_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- Explicit audit trail for identity map/unmap operations.
CREATE TABLE IF NOT EXISTS platform_student_roster_identity_audit (
  audit_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
  roster_student_id BIGINT NOT NULL,
  platform_user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  action_key VARCHAR(16) NOT NULL,
  actor_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  KEY idx_student_identity_audit_roster (roster_student_id, audit_id),
  CONSTRAINT fk_student_identity_audit_actor FOREIGN KEY (actor_id)
    REFERENCES `user` (user_id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;
