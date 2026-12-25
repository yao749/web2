-- 教师注册改为「管理员审批」
-- 历史账号（含 admin / teacher1 等）默认 APPROVED，行为不变；
-- 新自助注册写入 PENDING，管理员批准后才可登录。

ALTER TABLE user
  ADD COLUMN approval_status ENUM('PENDING','APPROVED','REJECTED')
    NOT NULL DEFAULT 'APPROVED' AFTER role;

CREATE INDEX idx_user_role_approval ON user (role, approval_status);
