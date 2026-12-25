-- 0043: 实习生固定期限、账号注销与注销申请。
-- 评审草案：未获管理员批准前不得在生产库执行；执行前必须备份。
ALTER TABLE `user`
  ADD COLUMN access_expires_at DATETIME NULL COMMENT '账号最后可用时刻，NULL 表示长期账号' AFTER email_verified,
  ADD COLUMN account_closed TINYINT(1) NOT NULL DEFAULT 0 COMMENT '0 正常，1 已注销' AFTER access_expires_at,
  MODIFY COLUMN role ENUM('STUDENT','TEACHER','INTERN','ADMIN') NOT NULL DEFAULT 'STUDENT',
  ADD KEY idx_user_access_expiry (access_expires_at, account_closed);

CREATE TABLE IF NOT EXISTS teacher_account_closure_request (
  id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY,
  user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  reason VARCHAR(500) NOT NULL,
  status ENUM('PENDING','APPROVED','REJECTED') NOT NULL DEFAULT 'PENDING',
  reviewed_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NULL,
  reviewed_at DATETIME NULL,
  review_note VARCHAR(500) NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  KEY idx_closure_pending (status, created_at, id),
  KEY idx_closure_user (user_id, id),
  CONSTRAINT fk_closure_user FOREIGN KEY (user_id) REFERENCES `user` (user_id) ON DELETE CASCADE,
  CONSTRAINT fk_closure_reviewer FOREIGN KEY (reviewed_by) REFERENCES `user` (user_id) ON DELETE SET NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- 数据库提交后待删除的物理文件。注销申请审批和此队列写入同事务；
-- 文件删除成功才移除队列，失败保留 last_error 供后台或管理员重试。
CREATE TABLE IF NOT EXISTS account_file_cleanup (
  id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY,
  user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
  stored_path VARCHAR(1024) NOT NULL,
  attempts INT UNSIGNED NOT NULL DEFAULT 0,
  last_error VARCHAR(500) NULL,
  created_at DATETIME NOT NULL,
  deleted_at DATETIME NULL,
  KEY idx_file_cleanup_pending (deleted_at, id),
  CONSTRAINT fk_file_cleanup_user FOREIGN KEY (user_id) REFERENCES `user` (user_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;

-- 应用层使用行锁串行化同一账号的重复申请，不用唯一索引限制历史申请数量。
-- 注销后保留匿名 user 壳行（account_closed=1、姓名/学校/邮箱清空、口令失效），
-- 以维持历史审计引用；业务私有资料删除，学校共享名册与班级保留。
