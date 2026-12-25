# course-service MCP 本地课件连接器（v0.2.0）

> 本机 stdio MCP，供豆包等支持 MCP 的客户端连接教师平台，直接生成“待教师确认”的整课 AI 草稿。**连接器不提供发布工具**：草稿先作为隐藏材料保存到指定课时，教师在平台预览后手动点「保存并发布」。

## 它做什么

- 读课程、课时、课件结构（原有工具）；
- 上传课件素材（图片 / 互动 HTML），服务器只保管和分发，**不执行上传文件**；
- 创建 / 更新 / 列出 / 删除本地连接器自己的未发布 AI 草稿（`editor_json.aiDraft.source = doubao-local-connector`）；
- 草稿创建时先占位→立即隐藏→再写入完整内容（失败自动回滚），不会覆盖任何已发布课件；
- 返回平台预览深链：`<平台地址>/teacher?course_id=<课程>&tab=lessons&open_material=<草稿材料>`，教师打开后预览确认，在编辑器底部点「保存并发布」才公开给学生。

## 登录态怎么来（不把密码写进豆包）

1. 教师打开平台教师端 `http://203.0.113.10:9005` 并登录；
2. 启动本机 `TeacherBridge.exe`（窗口里的 Token 填到教师端「AI 助手 → 配置 → 直连 Token」并点「检测本机 Bridge」）；
3. 在配置区点「**同步登录态到本地连接器**」：
   - 浏览器把当前教师 JWT（不是密码）经 `127.0.0.1` 的 Bridge `POST /v1/connector/session` 写入本机 `%LOCALAPPDATA%\TeacherBridge\connector.json`（权限 0600）；
   - MCP 启动时优先读取这个文件里的 `base_url` + `token`，Token 失效时下次请求会自动重读；
   - 教师重新登录后，再点一次同步即可；令牌不写日志、不写进 MCP 配置、不发给豆包或第三方。

## 协议

- stdio，一行一个 JSON-RPC 2.0 消息；支持 `initialize`、`tools/list`、`tools/call`、`ping`；
- 纯 Python 标准库，无第三方依赖。

## 配置

| 变量 | 默认 | 说明 |
|---|---|---|
| `COURSE_IGNORE_BRIDGE_SESSION` | 空 | 设为 `1` 可忽略本机 Bridge 同步的登录态，改用下面环境变量/令牌文件 |
| `COURSE_BASE_URL` | `http://127.0.0.1:9000` | 课程服务地址（无 Bridge 会话时生效） |
| `COURSE_TOKEN` | 空 | 教师 JWT（无 Bridge 会话时优先使用） |
| `COURSE_TOKEN_FILE` | `mcp/course-token.txt` | 教师 JWT 文件（兜底） |
| `COURSE_USER_ID` | 空 | 仅本地联调：自动登录教师账号（不要在客户端配置写密码） |
| `COURSE_PASSWORD` | 空 | 仅本地联调 |

## MCP 客户端配置

最小示例（登录态由教师端一键同步，不需要在豆包里配 Token）：

```json
{
  "mcpServers": {
    "course-service": {
      "command": "D:\\python\\python.exe",
      "args": ["D:\\my-project\\web2\\course-service\\mcp\\course_mcp.py"]
    }
  }
}
```

离线兜底时再配 `COURSE_BASE_URL` / `COURSE_TOKEN_FILE`，见 `mcp.example.json`。

## 工具（12 个）

| 工具 | 作用 |
|---|---|
| `course_list` | 当前教师课程列表 |
| `lesson_list` | 某门课的课时 |
| `deck_list` | 某门课的可视化课件列表、页数、`deck_rev` |
| `deck_read` | 读学生版/教师版大纲、指定页完整块、主题 |
| `deck_schema` | 兼容旧补丁工作流：补丁结构、块类型、target |
| `deck_propose_patch` | 兼容旧补丁工作流：校验并返回补丁，不写库 |
| `courseware_schema` | **整课 AI 草稿结构**：支持块类型、工作流、安全边界 |
| `courseware_create_draft` | 在指定课时创建隐藏草稿，返回 `material_id` / `preview_url` |
| `courseware_update_draft` | 修改本地连接器创建的未发布草稿（仍保持隐藏） |
| `courseware_list_drafts` | 列出未发布 AI 草稿及预览链接 |
| `courseware_upload_asset` | 上传图片/互动 HTML 素材，返回 `file_id` / `src` |
| `courseware_delete_draft` | 删除未发布的 AI 草稿（不影响已发布课件） |

## 推荐流程（整课课件）

```text
course_list
  → lesson_list(course_id)                    # 确认目标课时
  → courseware_schema()                       # 看块格式
  → courseware_upload_asset(图片/互动 HTML)    # 需要素材时
  → courseware_create_draft(course_id, lesson_id/lesson_title/lesson_no, title, pages)
  → 把返回的 preview_url 给教师
  → 教师在平台预览；需要改再 courseware_update_draft
  → 教师确认无误，点编辑器底部「保存并发布」 → 学生可见
```

### 草稿块格式

```json
{
  "title": "第 7 课 AI 草稿",
  "lesson_title": "第7课 ...",
  "pages": [
    {
      "title": "导入",
      "blocks": [
        {"type": "title", "text": "先猜一猜"},
        {"type": "text", "text": "正文……"},
        {"type": "image", "src": "/api/files/<file_id>/raw", "width": 80},
        {"type": "code", "fileId": "<上传的互动 HTML file_id>", "name": "互动实验", "height": 480},
        {"type": "single", "q": "下面哪个正确？", "options": ["A", "B"], "answer": 0},
        {"type": "multi", "q": "哪些正确？", "options": ["A", "B", "C"], "answer": [0, 2]},
        {"type": "fill", "q": "填空……", "answer": "答案"},
        {"type": "qa", "q": "简答……", "answer": "参考答案", "keywords": ["关键词"]}
      ]
    }
  ]
}
```

限制：最多 24 页、每页最多 40 块；素材支持 `.png/.jpg/.jpeg/.webp/.gif/.svg/.html/.htm`，单个 ≤ 30MB。

## 安全边界

- 服务器只保管和分发上传素材，**不执行** HTML/脚本；互动 HTML 只在学生端 `iframe sandbox` 中运行；
- MCP 只连课程服务 API，不直接碰数据库；
- 连接器只能更新/删除自己标记为 `aiDraft` 且 `visible=false` 的草稿；已发布或普通课件一律拒绝修改/删除；
- 没有发布工具，发布动作必须由教师在平台手动完成；
- 令牌只在本机用户目录 / 环境变量中，不写日志；MCP 只适合本机运行，不暴露公网。

## 本地自测

```powershell
# 1) 语法检查
& 'D:\python\python.exe' -m py_compile 'D:\my-project\web2\course-service\mcp\course_mcp.py'

# 2) 直接跑 stdio 冒烟（需先有 Bridge 同步的登录态或 COURSE_* 环境变量）
$env:COURSE_IGNORE_BRIDGE_SESSION="1"
$env:COURSE_BASE_URL="http://203.0.113.10:9005"
$env:COURSE_TOKEN_FILE="D:\my-project\web2\course-service\mcp\course-token.txt"
& 'D:\python\python.exe' 'D:\my-project\web2\course-service\mcp\smoke_test.py'
```