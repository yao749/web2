-- 删除冗余索引：idx_deck_material(material_id) 与唯一键
-- uk_deck_answer(material_id, student_key, question_id) 的左前缀完全重复，
-- 按 material_id 的查询（list_by_material / 看板 IN）都能走唯一键前缀。
-- 留着只多付一份写入开销。可重复执行。
SET @idx := (
  SELECT COUNT(*) FROM information_schema.statistics
  WHERE table_schema = DATABASE()
    AND table_name = 'deck_answer'
    AND index_name = 'idx_deck_material'
);
SET @sql := IF(@idx > 0, 'ALTER TABLE deck_answer DROP INDEX idx_deck_material', 'SELECT 1');
PREPARE stmt FROM @sql;
EXECUTE stmt;
DEALLOCATE PREPARE stmt;