-- 0053：教师端界面显示个性化。默认值与领域模型保持一致，仅生成草案，执行前须审批和备份。
ALTER TABLE teacher_theme
    ADD COLUMN font_scale TINYINT UNSIGNED NOT NULL DEFAULT 100
        COMMENT '正文字号百分比 80~140' AFTER key_scale,
    ADD COLUMN card_radius TINYINT UNSIGNED NOT NULL DEFAULT 12
        COMMENT '工作台卡片圆角 px 0~28' AFTER font_scale,
    ADD COLUMN sidebar_width SMALLINT UNSIGNED NOT NULL DEFAULT 296
        COMMENT '教师端侧边栏宽度 px 240~360' AFTER card_radius;
