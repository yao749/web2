-- 0052：教师端个性化设计。保留 0022 的背景字段以兼容存量记录。
ALTER TABLE teacher_theme
    ADD COLUMN accent_color VARCHAR(7) NOT NULL DEFAULT '#2f6b4f' COMMENT '主题强调色 #RRGGBB' AFTER bg_dim,
    ADD COLUMN button_color VARCHAR(7) NOT NULL DEFAULT '#2f6b4f' COMMENT '按钮颜色 #RRGGBB' AFTER accent_color,
    ADD COLUMN button_text_color VARCHAR(7) NOT NULL DEFAULT '#ffffff' COMMENT '按钮文字颜色 #RRGGBB' AFTER button_color,
    ADD COLUMN key_image_path VARCHAR(255) NULL COMMENT '自定义按键图片相对路径' AFTER button_text_color,
    ADD COLUMN key_image_name VARCHAR(160) NULL COMMENT '自定义按键图片原始文件名' AFTER key_image_path,
    ADD COLUMN key_image_size BIGINT NOT NULL DEFAULT 0 COMMENT '按键图片字节数' AFTER key_image_name,
    ADD COLUMN key_scale TINYINT UNSIGNED NOT NULL DEFAULT 24 COMMENT '按键图片高度占按钮高度百分比 8~80' AFTER key_image_size;
