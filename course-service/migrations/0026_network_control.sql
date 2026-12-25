-- 0026：上网控制。教师维护 MAC/IP 规则，交换机/路由器侧 Agent 用设备密钥轮询。
-- 平台不直连设备，设备侧只需实现一个 GET /api/network/policy 的轮询器。
CREATE TABLE IF NOT EXISTS network_control_config (
    teacher_id        VARCHAR(32)  NOT NULL PRIMARY KEY COMMENT '教师工号',
    enabled           TINYINT(1)   NOT NULL DEFAULT 0 COMMENT '是否启用上网控制',
    device_name       VARCHAR(80)  NOT NULL DEFAULT '' COMMENT '交换机/路由器名称',
    device_key        VARCHAR(64)  NOT NULL DEFAULT '' COMMENT '设备侧 Agent 拉取策略的密钥',
    poll_interval_sec INT          NOT NULL DEFAULT 10 COMMENT '建议设备轮询间隔（秒）',
    default_allow     TINYINT(1)   NOT NULL DEFAULT 1 COMMENT '未命中规则时是否默认放行',
    updated_at        DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    created_at        DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE KEY uk_network_device_key (device_key)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='上网控制设备配置';

CREATE TABLE IF NOT EXISTS network_access_rules (
    id           VARCHAR(32)  NOT NULL PRIMARY KEY,
    teacher_id   VARCHAR(32)  NOT NULL COMMENT '下发规则的教师',
    target_type  VARCHAR(8)   NOT NULL COMMENT 'mac / ip',
    target       VARCHAR(64)  NOT NULL COMMENT '归一化后的 MAC 或 IP',
    target_label VARCHAR(80)  NOT NULL DEFAULT '' COMMENT '学生/设备备注',
    allow        TINYINT(1)   NOT NULL DEFAULT 0 COMMENT '1=放行，0=禁止上网',
    reason       VARCHAR(200) NOT NULL DEFAULT '' COMMENT '控制原因',
    expires_at   DATETIME     NULL COMMENT '到期自动失效；NULL 表示长期',
    created_at   DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP,
    revoked_at   DATETIME     NULL COMMENT '教师撤销时间',
    KEY idx_network_rules_teacher (teacher_id, created_at),
    KEY idx_network_rules_active (teacher_id, revoked_at, expires_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='上网控制访问规则';
