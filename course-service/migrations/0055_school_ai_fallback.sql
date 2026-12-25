-- 0055：学校级 AI 双线路（主线路如局域网 CC-Router，备用线路为公网 API）。
-- 主线路失败且备用线路配置齐全时由应用层自动回退；历史行默认空串表示未配置备用线路。
-- 需先审查、全库备份并经管理员批准后执行（迁移账本与 lockfile 同步登记）。
ALTER TABLE school_ai_config
    ADD COLUMN fallback_base_url VARCHAR(300) NOT NULL DEFAULT ''
        COMMENT '备用线路接口地址（公网 API，https）；空串=未配置' AFTER system_prompt,
    ADD COLUMN fallback_api_key VARCHAR(300) NOT NULL DEFAULT ''
        COMMENT '备用线路 API Key，仅存服务端' AFTER fallback_base_url,
    ADD COLUMN fallback_model VARCHAR(120) NOT NULL DEFAULT ''
        COMMENT '备用线路模型名称' AFTER fallback_api_key;