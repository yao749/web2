# 教师本地 Agent Bridge（课件 AI 插件）

> 本文的旧式本地部署步骤为历史操作说明；执行前核对当前 course-service 登录/授权实现和配置，不要在客户端或仓库保存生产令牌。目录结构及安全边界仍作为插件技术说明维护。

这是一个不依赖第三方库的本地 HTTP Agent，运行在**教师自己的电脑**上，让课程平台的教师端可以调用：

1. **教师本机的 AI**（Ollama / LM Studio / vLLM 等 OpenAI 兼容接口）；
2. 教师本机的**文本资料**（只读 `workspace/` 白名单目录）；
3. 以 JSON 技能为单位扩展的**课件生成、出题、审校、润色**能力。

课程服务本身不需要安装模型，也不需要访问教师电脑的文件系统。默认由课程服务通过回环地址调用这个 Bridge；教师端也可以勾选“浏览器直连”，让浏览器直接请求本机 Bridge，生成请求不经过课程服务（保存课件仍走平台）。

## 单文件可执行版（TeacherBridge.exe，2026-12-22 起）

- 已用 PyInstaller 把本目录 `agent_bridge.py + skills/` 打包为 `course-service/static/tools/TeacherBridge.exe`（Windows 单文件，2026-12-22 最新版 7,470,713 字节，SHA-256 `f32c95e99f1cab4ad0a565449f3f55596e1a7b5bb41e78c554d6760451502f3a`），教师从教师端「AI 助手 → 配置 → 本地 AI 助手（免装 Python）」下载后双击即可，无需安装 Python。
- 新增本地豆包连接器登录态同步：`POST /v1/connector/session`（需 Bridge Bearer Token，JSON `{"base_url":"http://203.0.113.10:9005","token":"<教师JWT>"}`）只把教师端当前短期 JWT 保存到本机 `%LOCALAPPDATA%\TeacherBridge\connector.json`（目录 0700、文件 0600，原子替换；不接收账号密码，不写日志）；`/health` 返回 `connector_session` 表示是否已有同步文件。教师端「AI 助手 → 配置 → 同步登录态到本地连接器」调用此接口；同机 `course_mcp.py` 启动时优先读取该文件，Token 401 时自动重读。
- 冻结态行为：未传 `--token` 时自动生成 6 位随机 Token 并打印在窗口；默认允许来源在 `127.0.0.1/localhost:9000` 基础上追加线上地址 `http://203.0.113.10:9005`；启动时优先读取 exe 旁 `TeacherBridge.config.json`（教师端保存过模型时），否则自动探测本机 AI——优先 `http://127.0.0.1:23456/v1`（CC-Router，逐个真实试调候选模型 `model-llm`、`model-auto` 等，选中能调通的，避开 503 的别名），否则 `http://127.0.0.1:11434/v1`（Ollama，`qwen2.5:7b`）；`workspace/` 自动建在 exe 同目录；窗口内会打印要填到网页里的地址、Token 和模型。
- 模型可改：`GET /helper` 为「本地 AI 通道」弹窗页（绕开 Chrome/Edge 142+ LNA 对公网 HTTP 页访问 127.0.0.1 的拦截）；`GET /v1/ai/models`（需 Token）返回当前 AI 接口的模型列表；`POST /v1/ai/model`（需 Token，`{"model":"model-llm"}`）立即切换并写入 exe 旁 `TeacherBridge.config.json`，下次启动沿用；`GET /health` 另含 `model` 与 `connector_session`。
- 仍兼容原有全部参数（`--token`、`--port`、`--ai-base`、`--ai-model`、`--allow-origin`）和环境变量；重新打包命令（在 `%TEMP%\teacherbridge-build` 等临时目录）：`pyinstaller --onefile --console --name TeacherBridge --add-data "skills;skills" agent_bridge.py`，产物复制到 `course-service/static/tools/TeacherBridge.exe`。
- 该 exe 只是静态文件托管供教师本机运行，服务器端不执行任何外部上传文件；若修改了 `agent_bridge.py` 或 `skills/`，需重新打包并同步更新静态资源与缓存/部署记录。

## 目录

```
teacher-ai/
├── agent_bridge.py        # Bridge 主程序（Python 标准库）
├── plugin.json            # 插件元信息（类型/入口/端口/技能目录）
├── start_bridge.bat       # Windows 一键启动
├── bridge-token.txt       # 第一次启动自动生成，填入教师端
├── skills/                # 技能插件（每个 JSON 一个技能）
│   ├── deck_outline.json
│   ├── deck_page.json
│   ├── deck_questions.json
│   ├── deck_review.json
│   ├── deck_polish.json
│   └── file_read_text.json
└── workspace/             # 教师本地资料（只读）
    └── README.md
```

## 启动

前置：Python 3.9+；如果要接本地模型，先启动 Ollama 并拉一个模型：

```bat
ollama pull qwen2.5:7b
```

双击 `start_bridge.bat`。窗口会打印：

```text
URL   : http://127.0.0.1:8765
Token : xxxxx
AI    : http://127.0.0.1:11434/v1  model=qwen2.5:7b
```

把 URL 和 Token 填进教师端：

- 教师端 `http://127.0.0.1:9000/teacher`
- 登录教师账号
- 打开某节课的课件编辑器
- 点顶部「AI 助手」
- 配置「本地 Agent」：URL `http://127.0.0.1:8765`，Token 填 `bridge-token.txt` 里的值

> 不想接本地模型、只想先把流程跑通时，可在启动前设 `set MOCK_AI=1`，Bridge 会返回演示 JSON，不调用模型。

## 浏览器直连模式（不经课程服务器）

教师端「AI 助手 → 配置」新增三项：

- 勾选「浏览器直连本地 Bridge（不经服务器）」；
- 直连地址填 `http://127.0.0.1:8765`；
- 直连 Token 填 Bridge 窗口里的 Token（只存当前标签页的 `sessionStorage`，关掉页面即失效）。

勾选后，生成请求由浏览器直接发到 `127.0.0.1` 的 Bridge，课程服务不接触提示词、课件草稿和模型返回；教师确认后的课件保存仍调用平台接口，所以课件仍会落库。

Bridge 需要允许教师端的 Origin。默认只允许：

```text
http://127.0.0.1:9000,http://localhost:9000
```

如果教师端用 HTTPS `9001` 或局域网地址访问，启动 Bridge 前追加允许的源：

```bat
set BRIDGE_ALLOWED_ORIGINS=http://127.0.0.1:9000,https://192.168.1.10:9001
start_bridge.bat
```

也可以重复传 `--allow-origin <Origin>`。Bridge 只回显白名单中的 Origin，不使用 `*`；`OPTIONS` 预检只对白名单放行，其他来源返回 `403`。

> 浏览器安全限制：HTTPS 页面通常不能直接请求 `http://127.0.0.1`（混合内容）。如果平台改用 HTTPS，需要给 Bridge 配本地 HTTPS，或教师端继续用 HTTP `9000`。当前默认 `9000` 是 HTTP，可直接使用。

## 配置环境变量

`start_bridge.bat` 支持：

| 变量 | 默认 | 说明 |
|---|---|---|
| `PORT` | `8765` | 监听端口 |
| `AI_BASE` | `http://127.0.0.1:11434/v1` | 本地 OpenAI 兼容地址，不要带 `/chat/completions` |
| `AI_MODEL` | `qwen2.5:7b` | 模型名 |
| `AI_KEY` | 空 | 本地接口需要密钥时填 |
| `MOCK_AI` | 空 | 设为 `1` 返回演示 JSON |
| `BRIDGE_TOKEN` | 自动生成 | 覆盖 `bridge-token.txt` 里的令牌 |
| `BRIDGE_ALLOWED_ORIGINS` | `http://127.0.0.1:9000,http://localhost:9000` | 允许浏览器直连的 Origin，逗号分隔 |

例如接 LM Studio：

```bat
set AI_BASE=http://127.0.0.1:1234/v1
set AI_MODEL=qwen2.5-7b-instruct
start_bridge.bat
```

## 平台侧接口

教师登录后（JWT 角色必须是 `TEACHER`）可调用：

| 方法 | 路径 | 作用 |
|---|---|---|
| GET | `/api/teacher/ai/overview` | 配置、状态、可用技能 |
| GET | `/api/teacher/ai/config` | 读取当前教师配置（密钥/令牌脱敏） |
| PUT | `/api/teacher/ai/config` | 保存当前教师配置 |
| POST | `/api/teacher/ai/config/test` | 测试外部 AI 或本地 Agent |
| POST | `/api/teacher/ai/assist` | 生成课件大纲 / 页面 / 题目 / 体检 / 润色 |

配置按教师账号隔离，存在 `teacher_ai_config` 表，不影响管理员全局的 `ai_config`。

## 协议

### `GET /health`

不需要 Token，用来判断服务是否活着。

```json
{"ok": true, "name": "teacher-local-agent", "skills": 6}
```

### `GET /v1/manifest`

请求头：`Authorization: Bearer <token>`

返回技能清单，教师端拿它来刷新「可用技能」：

```json
{
  "name": "teacher-local-agent",
  "version": "1.0.0",
  "skills": [
    {"id": "deck.outline", "name": "生成整课大纲", "requires_agent": false}
  ]
}
```

### `POST /v1/skills/<id>/run`

请求头：`Authorization: Bearer <token>`，`Content-Type: application/json`

```json
{
  "input": {
    "brief": "给初一学生讲二分查找，要有一个猜数字游戏",
    "course_title": "信息技术",
    "lesson_title": "二分查找",
    "page_title": "导入",
    "deck": {"pages": []}
  }
}
```

返回：

```json
{
  "ok": true,
  "skill": "deck.outline",
  "text": "模型原始输出",
  "patch": {
    "summary": "...",
    "pages": [
      {"title": "...", "blocks": [{"type": "text", "text": "..."}]}
    ]
  }
}
```

课程服务会再次调用 `TeacherAiService::normalize_patch` 限制页数、块数和文本长度，然后由教师端决定“追加为页”或“插入当前页”。

### `file.read_text`

这个技能不经过模型，直接读取 `workspace/<path>`：

```json
{"input": {"path": "课程说明.md"}}
```

只允许 `.txt/.md/.markdown/.json/.csv/.html/.htm`，单文件 ≤ 200KB；路径越界会被拒绝。

## 技能插件格式

`skills/*.json`：

```json
{
  "id": "deck.example",
  "name": "示例技能",
  "description": "说明",
  "kind": "prompt",
  "system": "系统提示词",
  "template": "【课程】{{course_title}}\n【教师需求】{{brief}}"
}
```

可用模板变量：`{{brief}}`、`{{course_title}}`、`{{lesson_title}}`、`{{page_title}}`、`{{deck_json}}`。

新增技能只需要放一个 JSON 到 `skills/`，重启 Bridge 即可；课程服务的「技能清单」会通过 manifest 自动发现。技能只生成文本/JSON，不会执行 shell、不会访问 workspace 之外的文件。

## 安全边界

- 默认只绑定 `127.0.0.1`，不监听局域网；不要把 `--host` 改成 `0.0.0.0`。
- `/v1/*` 全部要求 Bearer Token；Token 为空时 Bridge 拒绝启动。
- 文件技能只读 `workspace/`，拒绝 `..`、绝对路径和超限文件。
- 技能是提示词模板，不是任意代码执行器。
- 教师端的本地 Agent URL 也只允许 `127.0.0.1` / `localhost` / `[::1]`，避免被配置成外部地址。
- 浏览器直连的 CORS 只回显 `BRIDGE_ALLOWED_ORIGINS` 白名单中的 Origin，不使用 `*`；Token 仍必须通过 `Authorization` 头携带。

## 常见问题

**Bridge 起来了，但教师端点「测试」失败**

1. 先浏览器打开 `http://127.0.0.1:8765/health`，应返回 `ok:true`；
2. 检查教师端 Token 是否和 `bridge-token.txt` 完全一致；
3. 如果显示 `401`，重新复制 Token；
4. 如果显示 `cannot connect`，确认 Bridge 窗口没关、端口没被占用。

**勾选浏览器直连后仍报“连不上本地 Bridge”**

1. 浏览器直接打开 `http://127.0.0.1:8765/health`，确认 `ok:true`；
2. 看地址栏 Origin 是否在 `BRIDGE_ALLOWED_ORIGINS` 里（HTTP 9000 默认已允许）；
3. 若平台是 HTTPS 9001，浏览器会按混合内容拦截 `http://127.0.0.1`，需要 Bridge 本地 HTTPS 或改用 HTTP 9000；
4. Token 只存当前标签页，刷新页面后需要重新填。

**生成很慢/超时**

本地 7B 模型在 CPU 上生成 3000 token 可能要几分钟。先把 `--max-tokens` 调小，或换更小的模型；课程服务对 `assist` 的 HTTP 超时已单独放宽。

**想让 AI 读教案**

把 `.md/.txt` 放到 `workspace/`，在教师端点「读取本地资料」，填写相对路径（例如 `课程说明.md`）。
