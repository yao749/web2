# 既有数据库基线与阶段脚本

`schema.sql` 为既有 OJ 建表基线；`seed_testdata.sql` 为测试种子，`stage11_*.sql` 为历史阶段变更。平台课程增量迁移另见 `../course-service/migrations/README.md`。

文件存在不等于已执行，不得把这些脚本用于未知存量生产库初始化或整库重放。执行前核对 schema/历史、测试数据影响、备份与回滚，并获得管理员明确批准。表结构或脚本用途变化时更新本说明及受影响服务说明。
