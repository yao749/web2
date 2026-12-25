-- 教师证书库：每位教师可以存放多张证书，按分类归档。
CREATE TABLE IF NOT EXISTS teacher_certificate (
    id            VARCHAR(32)  NOT NULL PRIMARY KEY,
    teacher_id    VARCHAR(32)  NOT NULL,
    title         VARCHAR(80)  NOT NULL,
    category      VARCHAR(30)  NOT NULL DEFAULT '未分类',
    original_name VARCHAR(160) NOT NULL,
    stored_path   VARCHAR(255) NOT NULL,
    size          BIGINT       NOT NULL,
    created_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
    KEY idx_cert_teacher (teacher_id, category, created_at)
) ENGINE = InnoDB DEFAULT CHARSET = utf8mb4;
