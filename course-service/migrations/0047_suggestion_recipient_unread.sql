-- 建议反馈接收对象与未读状态。
-- Do not execute without administrator approval and a verified backup.
-- 历史建议（含 school_id 为 NULL 的旧数据）保留在大管理员通道。
ALTER TABLE teacher_suggestion
  ADD COLUMN recipient_scope VARCHAR(24) NOT NULL DEFAULT 'PLATFORM_ADMIN'
    COMMENT '接收对象：PLATFORM_ADMIN=大管理员；SCHOOL_ADMIN=小管理员' AFTER school_id,
  ADD COLUMN platform_admin_read_at DATETIME NULL
    COMMENT '大管理员已读时间；NULL=未读' AFTER recipient_scope,
  ADD COLUMN school_admin_read_at DATETIME NULL
    COMMENT '小管理员已读时间；NULL=未读' AFTER platform_admin_read_at,
  ADD KEY idx_suggestion_platform_unread
    (recipient_scope, status, platform_admin_read_at, created_at),
  ADD KEY idx_suggestion_school_unread
    (school_id, recipient_scope, status, school_admin_read_at, created_at);
