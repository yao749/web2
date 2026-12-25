-- 实习生转正与继续实习申请。未执行；上线前须审批并备份。
CREATE TABLE IF NOT EXISTS intern_account_request (
    id BIGINT NOT NULL AUTO_INCREMENT,
    user_id VARCHAR(64) NOT NULL,
    kind VARCHAR(16) NOT NULL COMMENT 'CONVERT=转正，RENEW=继续实习',
    reason VARCHAR(500) NOT NULL,
    requested_expires_at DATETIME(6) NULL,
    current_expires_at DATETIME(6) NULL,
    approved_expires_at DATETIME(6) NULL,
    status VARCHAR(16) NOT NULL DEFAULT 'PENDING',
    reviewed_by VARCHAR(64) NULL,
    reviewed_at DATETIME(6) NULL,
    review_note VARCHAR(500) NULL,
    created_at DATETIME(6) NOT NULL,
    PRIMARY KEY (id),
    KEY idx_intern_request_pending (status, id),
    KEY idx_intern_request_user (user_id, id),
    CONSTRAINT fk_intern_request_user FOREIGN KEY (user_id) REFERENCES `user` (user_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COMMENT='实习生转正与续期申请';
