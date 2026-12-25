-- HTML 课堂（PPT 式页面课件）：教师版 / 学生版双内容 + 编辑器结构
-- content          教师版渲染结果（含答案、讲解）
-- student_content  学生版渲染结果（剔除教师专属块），学生接口只下发这一份
-- editor_json      可视化编辑器的结构 JSON，供二次编辑还原

ALTER TABLE course_material
  ADD COLUMN student_content MEDIUMTEXT NULL AFTER content,
  ADD COLUMN editor_json     MEDIUMTEXT NULL AFTER student_content;
