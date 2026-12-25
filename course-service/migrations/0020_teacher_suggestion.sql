-- 教师建议：教师在工作台提交，管理员查看并标记处理。
CREATE TABLE IF NOT EXISTS teacher_suggestion (
    id           VARCHAR(32)  NOT NULL PRIMARY KEY,
    teacher_id   VARCHAR(32)  NOT NULL,
    teacher_name VARCHAR(80)  NOT NULL,
    category     VARCHAR(20)  NOT NULL,
    content      VARCHAR(2000) NOT NULL,
    status       VARCHAR(16)  NOT NULL DEFAULT 'PENDING',
    created_at   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
    handled_at   DATETIME     NULL,
    KEY idx_suggestion_teacher (teacher_id, created_at),
    KEY idx_suggestion_status (status, created_at)
) ENGINE = InnoDB DEFAULT CHARSET = utf8mb4;
