-- 0027：上网控制安全与一致性加固
-- 1. 设备密钥只存 SHA-256 哈希，不再明文落库；
-- 2. 同一教师同一 MAC/IP 同一时刻只允许一条“生效中”规则。
--    不用带 UTC_TIMESTAMP() 的生成列：MySQL 8.0 不允许生成列使用非确定性函数。
--    改为普通 active_slot + 仓储事务维护，配合唯一索引兜底并发下发。

ALTER TABLE network_control_config
    ADD COLUMN device_key_hash CHAR(64) NOT NULL DEFAULT '' COMMENT '设备密钥 SHA-256 小写十六进制',
    ADD UNIQUE KEY uk_network_device_key_hash (device_key_hash);

UPDATE network_control_config
SET device_key_hash = LOWER(SHA2(device_key, 256))
WHERE device_key <> '' AND device_key_hash = '';

ALTER TABLE network_control_config
    DROP INDEX uk_network_device_key,
    DROP COLUMN device_key;

ALTER TABLE network_access_rules
    ADD COLUMN active_slot TINYINT(1) NULL COMMENT '生效中=1；撤销/到期=NULL，由仓储维护',
    ADD UNIQUE KEY uk_network_active_target (teacher_id, target_type, target, active_slot);

UPDATE network_access_rules
SET active_slot = CASE
    WHEN revoked_at IS NULL AND (expires_at IS NULL OR expires_at > UTC_TIMESTAMP()) THEN 1
    ELSE NULL
END;
