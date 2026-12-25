-- AI 解题分析：管理员统一配置的 OpenAI 兼容接口（单行配置，id 恒为 1）
CREATE TABLE IF NOT EXISTS ai_config (
  id            TINYINT      NOT NULL PRIMARY KEY,
  enabled       TINYINT(1)   NOT NULL DEFAULT 0,
  base_url      VARCHAR(300) NOT NULL DEFAULT '',
  api_key       VARCHAR(300) NOT NULL DEFAULT '',
  model         VARCHAR(120) NOT NULL DEFAULT '',
  system_prompt TEXT         NOT NULL,
  updated_at    DATETIME     NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

INSERT IGNORE INTO ai_config (id, enabled, system_prompt) VALUES (1, 0, '');