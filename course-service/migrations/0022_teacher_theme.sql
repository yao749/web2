-- 0022：教师端界面主题背景
-- 一位教师只保留一份自定义背景；文件放 UPLOAD_ROOT/teachers/<工号>/theme/。
CREATE TABLE IF NOT EXISTS teacher_theme (
    teacher_id    VARCHAR(32)  NOT NULL PRIMARY KEY COMMENT '教师工号',
    stored_path   VARCHAR(255) NOT NULL COMMENT '相对 UPLOAD_ROOT 的文件路径',
    original_name VARCHAR(160) NOT NULL DEFAULT '' COMMENT '原始文件名',
    size          BIGINT       NOT NULL DEFAULT 0 COMMENT '原图字节数',
    bg_fit        VARCHAR(16)  NOT NULL DEFAULT 'cover' COMMENT 'cover/contain',
    bg_dim        TINYINT UNSIGNED NOT NULL DEFAULT 18 COMMENT '白色遮罩 0~80',
    created_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP
) ENGINE = InnoDB DEFAULT CHARSET = utf8mb4 COMMENT = '教师端界面主题背景';
