-- 学校管理员额外能力特批。未执行；上线前须审批、备份并与 0037/0041/0042/0043/0044 核对。
-- 能力独立于 school_admin 角色：撤销小管理员后保留历史授权，但不再具备使用条件。
CREATE TABLE IF NOT EXISTS school_admin_capability (
    school_id VARCHAR(32) NOT NULL,
    user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
    capability_key VARCHAR(50) NOT NULL COMMENT 'add_existing_account=已有平台账号加入本校',
    status ENUM('active','disabled') NOT NULL DEFAULT 'active',
    updated_by VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    reason VARCHAR(500) NOT NULL,
    PRIMARY KEY (school_id, user_id, capability_key),
    KEY idx_sac_school_capability (school_id, capability_key, status),
    CONSTRAINT fk_sac_member FOREIGN KEY (school_id, user_id)
        REFERENCES user_school_member (school_id, user_id) ON DELETE RESTRICT
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='小管理员额外能力特批';

CREATE TABLE IF NOT EXISTS school_admin_capability_audit (
    audit_id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT,
    school_id VARCHAR(32) NOT NULL,
    user_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
    capability_key VARCHAR(50) NOT NULL,
    action_key ENUM('GRANT','REVOKE') NOT NULL,
    actor_id VARCHAR(32) COLLATE utf8mb4_0900_ai_ci NOT NULL,
    reason VARCHAR(500) NOT NULL,
    created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
    PRIMARY KEY (audit_id),
    KEY idx_saca_target (school_id, user_id, capability_key, audit_id),
    KEY idx_saca_actor (actor_id, created_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='小管理员额外能力审批审计，只追加';
