# 数据库迁移（course-service）

本目录保存课程平台 schema 变更 SQL、显式迁移清单和可审计迁移入口。**文件存在不代表已执行；迁移文件不得修改后重新计算校验和冒充旧迁移。** 已有历史存在重复 `0013`，迁移身份统一使用“完整文件名 + SHA-256”，执行顺序以 `manifest.json` 和数据库 `schema_migration` 账本为准。

## 主要组成

- `0001` 起：课程平台增量迁移链，当前 `schema_version=47`，共 47 个顶层 SQL 文件；`0036` 保持未占用。
- `manifest.json`：人工审阅的显式执行顺序，同时保留 `0013_student_roster.sql` 和 `0013_session_heartbeat.sql`，不按目录排序重放。
- `migration-lock.json`：由 `tools/migrate.py generate-lockfile` 生成并随 Rust 代码打包；服务启动时只读校验账本，不自动执行 DDL。
- `tools/migrate.py`：统一迁移入口，支持 `status`、`apply`、`adopt-existing`、`generate-lockfile`。
- `apply.ps1`：历史单文件执行入口，仅用于审计兼容；新操作优先使用统一迁移器。
- `baseline_v2/000_unified_baseline.sql`：独立新建空库候选基线，不属于 `0001～0047` 增量链，禁止在存量库或生产库直接重放。
- `0030`～`0035`：旧 OJ 显式映射、平台能力、会话、原生编程题库和考试草稿。
- `0037`～`0047`：学校租户、学校 AI、管理员/学科申请、学校范围导入与反馈、实习生、注销、实习申请、入校特批、多班成员和反馈未读状态。

## 统一迁移入口

依赖 Python 3.11+、MySQL 8.0 的 `mysql` CLI。口令只通过环境变量 `MYSQL_PASSWORD` 传入，不写入命令行或报告。

```bash
export MYSQL_PASSWORD='...'
python course-service/tools/migrate.py status --port 3311 --database web2
python course-service/tools/migrate.py apply --port 3311 --database web2 --backup /path/to/verified_dump.sql
python course-service/tools/migrate.py generate-lockfile
```

### 安全约束

1. 默认端口为隔离端口 `3311`；`apply` 明确拒绝写入 `3306`。
2. 默认只读预检；只有显式 `apply` 才执行。
3. `apply` 必须提供带 `-- Dump completed` 完成标记的非空 `mysqldump` 备份；该检查不等于已经验证恢复，执行前仍须做恢复演练。
4. 3306 默认拒绝写入；只有显式 `--allow-production` 才允许生产执行。存量无账本库通过 `adopt-existing --snapshot` 采用经审计基线，`--baseline-files` 可限定已存在的迁移，未列出的迁移必须由 `apply` 补齐；禁止将缺失迁移一次性标为 applied。
4. 整批迁移在同一个 mysql 会话中使用 `GET_LOCK` 持锁，并用会话变量与存储过程在未获锁时立即失败；先写 `failed` 占位，再执行 SQL。
5. 任一失败立即停止，保存完整 SQL 错误；存在 `failed` 记录时禁止盲目重试。
6. MySQL DDL 隐式提交，不能伪称事务回滚。恢复依据是执行前备份、差异核查和经审批的修复方案。
7. `adopt-existing` 只用于经人工核验快照证明的存量无账本库，且禁止用于 `3306`；不能仅凭“表存在”批量标记已执行。
8. 新增迁移须同时提交 SQL、`manifest.json` 和重新生成的 `migration-lock.json`，再在隔离库完整验证。

## 重复编号 0013

两个 `0013` 文件均保留历史名称，不重命名、不删号、不擅自改号。清单按完整文件名区分；`0036` 继续留空。数据库账本和启动守卫均使用完整文件名与 SHA-256，不使用单独数字版本作为身份。

## 隔离验证结果（2026-12-14）

- 独立实例：`127.0.0.1:3311/web2`，数据目录 `course-service/data/migration-staging-3311/mysql-data`，仅监听回环地址。
- 新空库先执行根目录 `sql/schema.sql`，再通过统一迁移器执行 `0001～0047` 共 47 条，最终 `status` 通过；重复执行为无操作。Compose 空卷由 `init.sh` 按同一顺序自动完成基线导入与增量迁移，不依赖镜像内 Python。
- 2026-12-15 真实 MySQL 8.0.46 隔离复测：迁移锁并发拒绝、首批执行、重复执行幂等、DDL 失败立即停止 **4/4**；空卷基线+manifest 初始化生成 **84 张表、47 条 applied**，合计 **5/5**。证据：`data/migration-staging-3311/migration-lock/report.json`。
- 独立备份恢复演练：从迁移前已验证备份重建 22 张基线表，再完整重放 47 条迁移并通过账本校验。
- 失败注入：真实 SQL 错误已写入 `schema_migration.error_message`，失败后重试被拒绝；校验和篡改、未知迁移、缺少备份完成标记和 3306 写入均被拒绝。
- 第一批真实 HTTP 核心业务回归 **33/33 通过**，覆盖启动 schema 守卫、角色登录与越权、多班名册、反馈红点与隔离、实习申请、注销预览、课件作答与学情、考试开考交卷、编程题分配及学生提交。第二批新增课堂看板和成长曲线 SQL 聚合断言后为 35/35；第三批加入流式上传、分块二进制、截断清理、去重和压缩下载断言后，2026-12-14 重跑当前回归 **45/45 通过**。性能与上传代码未增加数据库迁移。
- 2026-12-15 在完整隔离库上运行最新后端，新增真实 HTTP 回归 **13/13 通过**：启动与 schema 守卫、数据库健康、匿名拒绝、三类角色登录、学校转让列表及状态筛选、学生越权拒绝、未配置 SMTP 的已验证邮箱重置失败和日志不泄露验证码。证据：`data/migration-staging-3311/http-regression/report.json`。该回归抓出并修复 `COLS` 跨行列限定遗漏，不代表生产 HTTP 验收。
- 旧 OJ 数据迁移使用独立工具 `tools/oj_migration.py`，不纳入平台 schema 增量链。其 `oj_migration_run/item/conflict` 账本仅由显式 `apply` 在 3311 隔离库创建，不在生产自动执行；合成数据迁移与回滚回归 **28/28 通过**，详见 `docs/audit/oj-isolated-migration-validation-2026-12-14.md`。
- 回归证据：`course-service/data/migration-staging-3311/regression_report.json`、`service.log`、迁移与负例日志。该目录是运行证据，不提交 Git。

## 生产边界

`3306/web2` 已于 2026-12-15 经用户明确审批完成迁移：先备份并审计结构，采用已存在的 37 条基线，再补执行 `0038～0047`。最终 **47/47 applied、85 张表**，多班成员与历史学生均为 64 条；最新服务启动校验 version 47 通过，健康检查和四个主要页面均返回 HTTP 200。迁移前备份及报告位于 `course-service/data/production-migration-20261215-1938c/`。因当前应用账号无创建临时库权限且 root 无口令不可用，**自动恢复演练未完成**，不能声称已验证恢复；如后续需回滚，必须先取得管理员权限并在隔离实例完成恢复验证。数据库口令轮换、Git 历史清理及完整业务验收仍须单独安排。

## 历史证据

2026-12-04 的 `3307/web2` 原生编程验收和 2026-12-09 的 `3306/web2` `0037` 执行记录仍保留在历史文档与 `readme.txt` 中。它们不能证明后续 `0041～0047` 已执行，也不能替代当前账本校验。生产切流、旧 OJ 退役和测试数据清理仍需单独审批。
