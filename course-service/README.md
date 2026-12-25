# course-service（综合教学平台业务后端）

`course-service` 是 Web2 综合教学平台的 Rust 业务后端，使用 Axum、sqlx、MySQL，按 DDD/六边形分层组织。目标是逐步承载统一身份、课程教学、教学班、统一考试，以及信息技术教师专属的编程题库/练习/提交业务。

> **当前状态（2026-12-15）**：旧 Java OJ、Vue OJ 前端、`/oj-api` 代理、内部旧 OJ 身份接口及 Redis Stream worker 已删除。平台原生编程模块使用统一身份、教学班和 MySQL 评测队列，后端直接访问 `/oj-api` 返回 404，Nginx 入口返回 410。本次仅完成本地源码删除与隔离回归，未操作生产数据库、生产服务或数据表。

## 子目录

- `domain/`：平台领域模型、规则、错误与端口。
- `application/`：应用用例编排与服务。
- `infrastructure/`：MySQL、文件存储、邮件、安全等端口适配器。
- `api/`：Axum 路由、handler、中间件、DTO 与组合根。
- `static/`：课程前端静态资源。
- `migrations/`：显式审阅的 SQL 变更草案与执行脚本。
- `plugins/`、`mcp/`：插件和 MCP 集成资源。
- `tools/`：受控构建、导入、维护与测试脚本。
- `docs/`：服务特定设计和审计材料。

各目录职责、关键文件和边界应由内部 README 说明；目前已补核心源码层说明，其余尚缺说明的项目自有子目录需继续补齐。

## 2026-12-11 学科申请与学校授权

- 教师可按自己具有 active `teacher` 角色的学校提交任教学科申请，并查看审批状态。
- 小管理员只能查看、审批和直接设置本校教师学科资格；平台主管理员原有平台级资格授权保留。
- `teacher_subject_qualification.school_id = NULL` 表示历史/平台级资格，非空表示特定学校资格；学校成员或教师角色失效后，学校资格不再提供访问能力。
- 信息技术学科资格与 `programming` 能力仍相互独立，授予信息技术资格不会自动开通编程平台。
- 新增接口见 `api/src/readme.txt`，迁移 `migrations/0040_teacher_subject_applications.sql` 仅为草案，尚未在任何数据库执行或部署。

## 2026-12-11 设计与隔离验证

- `infrastructure/src/ai.rs`：增加 OpenAI-compatible HTTP 协议与异常矩阵本地 Mock 测试；非成功响应不回显上游正文，生产出站安全策略未放宽，真实 AI 未调用。
- `static/schools.html`：AI 配置/成员加载增加学校快照与请求序号，切校旧响应不覆盖新界面；保存/测试防重复提交，并修复隐藏面板中的读取错误提示。
- `tools/staging_concurrency.py`：新增 3311 专用 MySQL 并发与执行计划验证脚本，只操作 `web2_concurrency`，不属于 HTTP 压测。
- `docs/unified-programming-exam-design-2026-12-11.md`：编程考试与主站统一的生命周期、身份、题目快照、提交幂等和成绩发布设计；尚未实现业务纵切。
- `docs/multi-instance-capacity-plan-2026-12-11.md` 与 `docs/legacy-oj-cutover-runbook-2026-12-11.md`：分别为多实例/共享缓存方案和旧 OJ 阶段化切换手册；均未部署、未切流、未退役。
- 隔离结果见 `docs/audit/school-ai-mock-validation-2026-12-11.md`、`docs/audit/isolated-concurrency-validation-2026-12-11.md`。隔离库 `0038` 验证成功不等于生产迁移完成。

## DDD 依赖方向

```text
api → application → domain
infrastructure → domain（实现领域端口）
```

`api/src/main.rs` 是组合根，可装配基础设施实现；handler 不直接调用 SQL 仓储。Domain 不依赖 Axum/sqlx。身份和授权由服务端验证，登录不等于具备教学班或考试准入。

## 重要业务边界

- 平台账号、课程教学班和统一考试是最终业务模型；旧 OJ User/Class/Exam 只作为迁移期数据和对账来源，不作为永久的第二套平台身份。
- 信息技术编程能力要求已审批教师同时具备“信息技术”学科资格与 `programming` 能力；不能扩展全局角色来代替能力授权。
- 不按姓名、学号或班级名相似度自动关联账号、名册或 OJ 班级。
- 考试作答先写服务端草稿，交卷时转正判分；到截止时间仍有草稿且未交卷的，由服务端巡检自动判分并标记 `auto_submitted`。
- 内部密钥只保留在服务端环境，不发送到浏览器。
- 不可信代码只能由隔离判题执行设施执行；业务 API 不运行学生代码。
- 所有数据库迁移先核验实际状态、备份和回滚方案，再由管理员明确执行。

## 本地检查

```powershell
cargo test --manifest-path course-service/Cargo.toml --workspace
```

这只验证当前工作区自动化测试；不代表真实数据库、部署容器、浏览器链路或高并发已验证。

## 文档维护要求

每次修改本服务文件前先阅读所在目录 `readme.txt`；修改、新增、删除文件时同步维护本级 `readme.txt`，记录用途、版本、修改时间、改动点、关键文件和注意事项。跨目录架构/迁移状态变化还需更新仓库根说明与 `docs/architecture-and-function-map.md`。迁移草案、设计方案和历史审计明确标注状态与日期。
