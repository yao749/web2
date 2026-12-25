-- 第五章五子棋：按平台账号保存配对邀请、固定搭档与共享棋局。
-- Do not execute without administrator approval and a verified backup.
CREATE TABLE IF NOT EXISTS ai_course_pair_state (
  course_id VARCHAR(32) NOT NULL,
  material_id VARCHAR(32) NOT NULL,
  pair_key VARCHAR(65) NOT NULL COMMENT '两个平台账号按字典序组成的无歧义键',
  state_json JSON NOT NULL COMMENT '邀请、配对和棋局快照；由服务端事务更新',
  updated_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
  PRIMARY KEY (course_id, material_id, pair_key),
  KEY idx_ai_course_pair_updated (updated_at),
  CONSTRAINT fk_ai_course_pair_course FOREIGN KEY (course_id) REFERENCES course(course_id) ON DELETE CASCADE,
  CONSTRAINT fk_ai_course_pair_material FOREIGN KEY (material_id) REFERENCES course_material(material_id) ON DELETE CASCADE
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci;
