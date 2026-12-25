-- School-scoped AI configuration. Keys never leave the server.
-- Apply only after administrator approval; see readme.txt for rollout notes.
CREATE TABLE IF NOT EXISTS school_ai_config (
    school_id VARCHAR(64) NOT NULL,
    enabled TINYINT(1) NOT NULL DEFAULT 0,
    base_url VARCHAR(300) NOT NULL DEFAULT '',
    api_key VARCHAR(300) NOT NULL DEFAULT '',
    model VARCHAR(120) NOT NULL DEFAULT '',
    system_prompt TEXT NOT NULL,
    updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
    PRIMARY KEY (school_id),
    CONSTRAINT fk_school_ai_config_school
        FOREIGN KEY (school_id) REFERENCES school(school_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
