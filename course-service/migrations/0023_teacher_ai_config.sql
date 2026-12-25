-- 0023：教师个人 AI / 本地 Agent 配置
-- 用于“课件 AI 助手”：每位教师独立配置 OpenAI 兼容接口或本地 Agent Bridge。
-- 密钥只存服务端，接口只对当前登录教师开放。
CREATE TABLE IF NOT EXISTS teacher_ai_config (
    teacher_id    VARCHAR(32)  NOT NULL PRIMARY KEY COMMENT '教师工号',
    enabled       TINYINT(1)   NOT NULL DEFAULT 0 COMMENT '是否启用课件 AI 助手',
    provider      VARCHAR(16)  NOT NULL DEFAULT 'external' COMMENT 'external / agent / hybrid',
    base_url      VARCHAR(300) NOT NULL DEFAULT '' COMMENT '外部 OpenAI 兼容接口，如 http://127.0.0.1:11434/v1',
    api_key       VARCHAR(300) NOT NULL DEFAULT '' COMMENT '外部接口密钥，可空',
    model         VARCHAR(120) NOT NULL DEFAULT '' COMMENT '模型名称',
    system_prompt TEXT         NOT NULL COMMENT '教师自定义系统提示词',
    agent_url     VARCHAR(300) NOT NULL DEFAULT '' COMMENT '本地 Agent Bridge 地址，仅允许回环地址',
    agent_token   VARCHAR(300) NOT NULL DEFAULT '' COMMENT '本地 Agent 访问令牌',
    agent_name    VARCHAR(120) NOT NULL DEFAULT '' COMMENT '最近一次发现的 Agent 名称',
    updated_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    created_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='教师个人 AI 与本地 Agent 配置';
