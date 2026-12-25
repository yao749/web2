#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""教师本地 Agent Bridge（无第三方依赖）。

运行在教师电脑上，给 course-service 的课件 AI 助手提供：
- GET  /health
- POST /mcp                 本地 HTTP MCP（豆包自定义连接器直接连这个地址）
- GET  /v1/manifest         技能清单
- POST /v1/skills/<id>/run  执行技能

安全边界：
- 只监听回环地址（默认 127.0.0.1）；
- 所有 /v1 接口需要 Bearer Token；
- 文件读取技能只能读 --workspace 目录下的文本文件。
"""
from __future__ import annotations

import argparse
import datetime
import hmac
import importlib.util
import json
import os
import re
import secrets
import sys
import threading
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import unquote, urlparse

MAX_BODY = 2 * 1024 * 1024
MAX_MCP_BODY = 48 * 1024 * 1024
MAX_TEXT_FILE = 200 * 1024
MCP_PROTOCOL_VERSIONS = {"2024-11-05", "2025-03-26", "2025-06-18"}
DEFAULT_ALLOWED_ORIGINS = "http://127.0.0.1:9000,http://localhost:9000"
# 打包成单文件 exe 后，默认同时允许平台部署地址浏览器直连（仍可由 BRIDGE_ALLOWED_ORIGINS 覆盖）。
DEPLOYED_ALLOWED_ORIGINS = "http://203.0.113.10:9005"
TEXT_SUFFIXES = {".txt", ".md", ".markdown", ".json", ".csv", ".html", ".htm"}
# 本地 AI 通道弹窗页：Chrome/Edge 142+ 会拦截「公网 HTTP 页面 → 127.0.0.1」的直接 fetch（本地网络访问权限只给 HTTPS 页面），
# 由教师端打开本页（顶层导航不受限），页面用 postMessage 把请求转给同源的本窗口执行，结果再回传。
HELPER_HTML = r"""<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>本地 AI 通道</title>
<style>
*{box-sizing:border-box}
body{margin:0;padding:22px 24px;font-family:system-ui,-apple-system,"Segoe UI","Microsoft YaHei",sans-serif;background:#f6faf7;color:#1c3528}
.dot{width:12px;height:12px;border-radius:50%;background:#2f9e6a;box-shadow:0 0 0 6px rgba(47,158,106,.16);margin-bottom:14px}
.dot.off{background:#c55a3d;box-shadow:0 0 0 6px rgba(197,90,61,.16)}
h1{margin:0 0 8px;font-size:18px}
p{margin:0 0 10px;font-size:13px;line-height:1.7;color:#4b6255}
.st{padding:8px 10px;border-radius:9px;background:#eaf4ed;color:#265f43;font-size:12.5px;word-break:break-all}
</style>
</head>
<body>
<div class="dot" id="dot"></div>
<h1>本地 AI 通道已连接</h1>
<p>请保持此窗口打开（可最小化）。关闭后，教师端的 AI 助手将无法调用本机 Bridge。</p>
<p class="st" id="st">等待教师端请求…</p>
<script>
(function () {
  var st = document.getElementById('st');
  var dot = document.getElementById('dot');
  var q = new URLSearchParams(location.search);
  var target = q.get('origin') || '';
  var ok = /^https?:\/\/(127\.0\.0\.1|localhost)(:\d+)?$/.test(target) || target === 'http://203.0.113.10:9005';
  if (!ok || !window.opener) {
    dot.className = 'dot off';
    st.textContent = '请从教师端「AI 助手 → 配置」点击「检测本机 Bridge」打开本窗口。';
    return;
  }
  var count = 0;
  function reply(msg) { try { window.opener.postMessage(msg, target); } catch (e) {} }
  window.addEventListener('message', function (ev) {
    if (ev.origin !== target) return;
    var d = ev.data || {};
    if (d.type !== 'tla-req') return;
    var id = d.id;
    var method = (d.method === 'POST') ? 'POST' : 'GET';
    var path = String(d.path || '/');
    if (path.charAt(0) !== '/') path = '/' + path;
    var headers = {};
    if (d.token) headers['Authorization'] = 'Bearer ' + d.token;
    var init = { method: method, headers: headers, cache: 'no-store' };
    if (method === 'POST') {
      headers['Content-Type'] = 'application/json';
      init.body = JSON.stringify(d.body == null ? {} : d.body);
    }
    count += 1;
    st.textContent = '已处理 ' + count + ' 个请求（最近：' + method + ' ' + path + '）';
    fetch(path, init).then(function (res) {
      return res.text().then(function (text) {
        var json = null;
        try { json = text ? JSON.parse(text) : null; } catch (e) {}
        reply({ type: 'tla-res', id: id, status: res.status, json: json });
      });
    }).catch(function (e) {
      reply({ type: 'tla-res', id: id, status: 0, error: String((e && e.message) || e) });
    });
  });
  reply({ type: 'tla-ready' });
})();
</script>
</body>
</html>
"""

IS_FROZEN = bool(getattr(sys, "frozen", False))
# PyInstaller 单文件解包目录（--add-data 里的 skills 在这里）；非打包形态与脚本同目录。
BUNDLE_DIR = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent))
# 教师自己的 workspace 放在 exe 旁边，便于放教案/资料；源码形态与脚本同目录。
APP_DIR = Path(sys.executable).resolve().parent if IS_FROZEN else Path(__file__).resolve().parent
# 教师手动选定过模型后保存在 exe 旁的配置文件，下次启动继续用，不再被自动探测覆盖。
CONFIG_PATH = APP_DIR / "TeacherBridge.config.json"
# 教师端点击“同步登录态到本地连接器”后，把当前教师短期 JWT 保存在当前 Windows 用户目录，
# 供本机 MCP 进程读取；不写进仓库、不发给豆包、不经过服务器。可被环境变量覆盖。
def connector_session_path() -> Path:
    override = os.environ.get("COURSE_CONNECTOR_SESSION_FILE", "").strip()
    if override:
        return Path(override).expanduser()
    if os.name == "nt":
        base = os.environ.get("LOCALAPPDATA") or str(Path.home() / "AppData" / "Local")
        return Path(base) / "TeacherBridge" / "connector.json"
    return Path.home() / ".config" / "TeacherBridge" / "connector.json"


CONNECTOR_SESSION_PATH = connector_session_path()


def save_connector_session(base_url: str, token: str) -> dict[str, Any]:
    """保存教师端当前登录态（短期 JWT），只落本机用户目录，带最小权限。"""
    base = str(base_url or "").strip().rstrip("/")
    raw_token = str(token or "").strip()
    if raw_token.lower().startswith("bearer "):
        raw_token = raw_token[7:].strip()
    if len(raw_token) < 20 or len(raw_token) > 4096 or not re.match(r"^[A-Za-z0-9._~+/=\-]+$", raw_token):
        raise ValueError("token 格式不正确")
    parsed = urlparse(base)
    if parsed.scheme not in ("http", "https") or not parsed.netloc or parsed.username or parsed.password:
        raise ValueError("base_url 必须是合法的 http/https 地址，且不能携带账号密码")
    if parsed.query or parsed.fragment or (parsed.path not in ("", "/")):
        raise ValueError("base_url 只填写平台根地址，例如 http://203.0.113.10:9005")
    payload = {
        "base_url": base,
        "token": raw_token,
        "updated_at": datetime.datetime.now(datetime.timezone.utc).isoformat(),
    }
    path = connector_session_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    try:
        os.chmod(path.parent, 0o700)
    except Exception:
        pass
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(payload, ensure_ascii=False), encoding="utf-8")
    try:
        os.chmod(tmp, 0o600)
    except Exception:
        pass
    tmp.replace(path)
    return {"ok": True, "saved": True, "base_url": base, "updated_at": payload["updated_at"]}


def load_bridge_config() -> dict[str, Any]:
    try:
        data = json.loads(CONFIG_PATH.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except Exception:
        return {}


def save_bridge_config(ai_base: str, ai_model: str) -> None:
    try:
        payload = {"ai_base": ai_base, "ai_model": ai_model}
        CONFIG_PATH.write_text(json.dumps(payload, ensure_ascii=False, indent=2), encoding="utf-8")
    except Exception as exc:
        print(f"保存模型配置失败：{exc}", file=sys.stderr)


def make_random_token() -> str:
    alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"
    return "".join(secrets.choice(alphabet) for _ in range(6))


def _ai_chat_ok(base: str, model: str) -> bool:
    """发一条极短的对话请求，确认该模型现在真的能调通（不看 /models 列表，本地别名可能不在列表里）。"""
    url = base.rstrip("/") + "/chat/completions"
    body = json.dumps({
        "model": model,
        "messages": [{"role": "user", "content": "ping"}],
        "max_tokens": 4,
        "temperature": 0,
    }).encode("utf-8")
    req = urllib.request.Request(url, data=body, headers={"Content-Type": "application/json"}, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=12) as resp:
            if resp.status != 200:
                return False
            data = json.loads(resp.read().decode("utf-8", "replace"))
            return bool(isinstance(data, dict) and data.get("choices"))
    except Exception:
        return False


def detect_local_ai() -> tuple[str, str]:
    """打包版双击启动时自动找真正可用的本机 AI：优先 CC-Router(23456) 的可用模型，其次 Ollama(11434)。"""
    base = "http://127.0.0.1:23456/v1"
    candidates = ["model-llm", "model-auto"]
    try:
        req = urllib.request.Request(base + "/models", method="GET")
        with urllib.request.urlopen(req, timeout=1.5) as resp:
            if resp.status == 200:
                payload = json.loads(resp.read().decode("utf-8", "replace"))
                for item in (payload.get("data") or []):
                    mid = str((item or {}).get("id") or "").strip()
                    if mid and mid not in candidates:
                        candidates.append(mid)
    except Exception:
        return "http://127.0.0.1:11434/v1", "qwen2.5:7b"
    for model in candidates[:4]:
        if _ai_chat_ok(base, model):
            return base, model
    ollama = "http://127.0.0.1:11434/v1"
    if _ai_chat_ok(ollama, "qwen2.5:7b"):
        return ollama, "qwen2.5:7b"
    return base, "model-llm"


def is_loopback_origin(origin: str) -> bool:
    """本机页面（127.0.0.1 / localhost 任意端口）视为可信来源；/v1 仍由 Token 保护。"""
    try:
        u = urlparse(origin)
    except Exception:
        return False
    return u.scheme in ("http", "https") and u.hostname in ("127.0.0.1", "localhost")


def is_desktop_app_origin(origin: str) -> bool:
    """豆包等本机桌面客户端（Electron/Tauri/自定义 scheme）发起的来源；普通网页无法伪造这些 Origin。"""
    try:
        u = urlparse(origin)
    except Exception:
        return False
    return u.scheme in ("app", "file", "tauri", "electron", "doubao")


def allowed_origin(handler: BaseHTTPRequestHandler) -> str:
    """只回显明确配置过的 Origin、本机回环来源或本机桌面客户端来源，绝不使用通配符。"""
    origin = (handler.headers.get("Origin") or "").strip()
    allowed = getattr(handler, "allowed_origins", ())
    if not origin:
        return ""
    if origin in allowed or is_loopback_origin(origin) or is_desktop_app_origin(origin):
        return origin
    return ""


def add_cors_headers(handler: BaseHTTPRequestHandler) -> None:
    origin = allowed_origin(handler)
    if not origin:
        return
    handler.send_header("Access-Control-Allow-Origin", origin)
    handler.send_header("Access-Control-Allow-Headers", "Authorization, Content-Type, Mcp-Session-Id, MCP-Protocol-Version")
    handler.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
    handler.send_header("Access-Control-Max-Age", "600")
    # Chrome 私有网络访问（公网页面 → 127.0.0.1）预检要求该响应头，否则浏览器直接拦截 fetch
    handler.send_header("Access-Control-Allow-Private-Network", "true")
    handler.send_header("Vary", "Origin")


def json_response(handler: BaseHTTPRequestHandler, status: int, payload: dict[str, Any]) -> None:
    body = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    handler.send_response(status)
    handler.send_header("Content-Type", "application/json; charset=utf-8")
    handler.send_header("Content-Length", str(len(body)))
    add_cors_headers(handler)
    handler.end_headers()
    handler.wfile.write(body)


def error_response(handler: BaseHTTPRequestHandler, status: int, message: str) -> None:
    json_response(handler, status, {"ok": False, "error": message})


def extract_json(text: str) -> Any:
    """从模型输出里提取第一个完整 JSON 对象/数组；失败返回 None。"""
    if not text:
        return None
    s = text.strip()
    if s.startswith("```"):
        s = re.sub(r"^```(?:json)?\s*", "", s, flags=re.I)
        s = re.sub(r"\s*```$", "", s)
    candidates = [s]
    for start, end in (("{", "}"), ("[", "]")):
        a, b = s.find(start), s.rfind(end)
        if a >= 0 and b > a:
            candidates.append(s[a:b + 1])
    for c in candidates:
        try:
            return json.loads(c)
        except Exception:
            continue
    return None


# ------------------------------ 本地 HTTP MCP（统一连接器入口） ------------------------------
_course_mcp_module: Any = None
_course_mcp_lock = threading.Lock()
_mcp_call_lock = threading.Lock()


def load_course_mcp() -> Any:
    """加载同一仓库/打包目录里的 course_mcp.py，复用现有 13 个课程工具；不复制业务实现。"""
    global _course_mcp_module
    if _course_mcp_module is not None:
        return _course_mcp_module
    candidates: list[Path] = []
    env_path = os.environ.get("COURSE_MCP_MODULE", "").strip()
    if env_path:
        candidates.append(Path(env_path).expanduser())
    candidates.append(BUNDLE_DIR / "mcp" / "course_mcp.py")
    if not IS_FROZEN:
        candidates.append(Path(__file__).resolve().parents[2] / "mcp" / "course_mcp.py")
    for path in candidates:
        if not path.is_file():
            continue
        try:
            spec = importlib.util.spec_from_file_location("course_mcp_local", str(path))
            if spec is None or spec.loader is None:
                continue
            mod = importlib.util.module_from_spec(spec)
            sys.modules["course_mcp_local"] = mod
            spec.loader.exec_module(mod)
            _course_mcp_module = mod
            print(f"已加载课程 MCP 工具：{path}（{len(mod.TOOLS)} 个工具）", flush=True)
            return mod
        except Exception as exc:
            print(f"加载 course_mcp.py 失败（{path}）：{exc}", file=sys.stderr, flush=True)
    raise RuntimeError("找不到 course_mcp.py；请确认 TeacherBridge.exe 为最新版，或设置 COURSE_MCP_MODULE 指向 course_mcp.py")


def reset_course_mcp_session() -> None:
    """教师重新同步登录态后清掉旧 API 客户端，下一次 tools/call 会读取新的 connector.json。"""
    if _course_mcp_module is not None:
        try:
            setattr(_course_mcp_module, "_API", None)
        except Exception:
            pass


def course_mcp_status() -> dict[str, Any]:
    try:
        mod = load_course_mcp()
        return {"available": True, "tools": len(mod.TOOLS), "version": str(getattr(mod, "SERVER_VERSION", ""))}
    except Exception as exc:
        return {"available": False, "error": str(exc), "tools": 0}


def mcp_process_message(mod: Any, message: Any) -> dict[str, Any] | None:
    """处理单条 JSON-RPC MCP 消息；通知类消息返回 None。"""
    if not isinstance(message, dict):
        return {"jsonrpc": "2.0", "id": None, "error": {"code": -32600, "message": "Invalid Request"}}
    is_notification = "id" not in message
    request_id = message.get("id")
    method = str(message.get("method") or "")
    params = message.get("params") if isinstance(message.get("params"), dict) else {}

    def ok(result: Any) -> dict[str, Any] | None:
        if is_notification:
            return None
        return {"jsonrpc": "2.0", "id": request_id, "result": result}

    def err(code: int, text: str) -> dict[str, Any] | None:
        if is_notification:
            return None
        return {"jsonrpc": "2.0", "id": request_id, "error": {"code": code, "message": text}}

    if method == "initialize":
        requested = str(params.get("protocolVersion") or "")
        version = requested if requested in MCP_PROTOCOL_VERSIONS else str(getattr(mod, "PROTOCOL_VERSION", "2024-11-05"))
        return ok({
            "protocolVersion": version,
            "capabilities": {"tools": {"listChanged": False}},
            "serverInfo": {"name": "course-service-local", "version": str(getattr(mod, "SERVER_VERSION", "0.3.0"))},
        })
    if method.startswith("notifications/"):
        return None
    if method == "ping":
        return ok({})
    if method == "tools/list":
        return ok({"tools": mod.TOOLS})
    if method == "tools/call":
        name = str(params.get("name") or "")
        args = params.get("arguments")
        if not isinstance(args, dict):
            args = {}
        handler = mod.HANDLERS.get(name)
        if not handler:
            return err(-32602, f"未知工具：{name}")
        try:
            with _mcp_call_lock:
                payload = handler(args)
            text = json.dumps(payload, ensure_ascii=False, indent=2)
            if len(text) > int(getattr(mod, "MAX_TOOL_TEXT", 30000)):
                text = text[: int(getattr(mod, "MAX_TOOL_TEXT", 30000))] + "\n……（结果已截断）"
            return ok({"content": [{"type": "text", "text": text}], "isError": False})
        except Exception as exc:
            print(f"[mcp] 工具 {name} 失败：{exc}", file=sys.stderr, flush=True)
            return ok({"content": [{"type": "text", "text": f"{type(exc).__name__}: {exc}"}], "isError": True})
    if method in ("resources/list", "prompts/list"):
        return ok({"resources": []} if method == "resources/list" else {"prompts": []})
    return err(-32601, f"Method not found: {method}")


def mcp_dispatch(mod: Any, payload: Any) -> tuple[int, Any, dict[str, str]]:
    """返回 (HTTP 状态码, JSON 响应体或 None, 额外响应头)。"""
    if isinstance(payload, list):
        responses = [r for r in (mcp_process_message(mod, item) for item in payload) if r is not None]
        if not responses:
            return 202, None, {}
        return 200, responses, {}
    response = mcp_process_message(mod, payload)
    if response is None:
        return 202, None, {}
    headers: dict[str, str] = {}
    if isinstance(payload, dict) and payload.get("method") == "initialize":
        headers["Mcp-Session-Id"] = secrets.token_hex(16)
    return 200, response, headers


class Bridge:
    def __init__(self, args: argparse.Namespace):
        self.args = args
        self.token = args.token or ""
        self.workspace = Path(args.workspace).resolve()
        self.workspace.mkdir(parents=True, exist_ok=True)
        self.skills: dict[str, dict[str, Any]] = {}
        self._load_skills()

    def _load_skills(self) -> None:
        skills_dir = Path(self.args.skills_dir).resolve()
        if not skills_dir.is_dir():
            raise SystemExit(f"skills 目录不存在：{skills_dir}")
        for p in sorted(skills_dir.glob("*.json")):
            try:
                data = json.loads(p.read_text(encoding="utf-8"))
            except Exception as exc:
                print(f"跳过技能 {p.name}：{exc}", file=sys.stderr)
                continue
            sid = str(data.get("id") or "").strip()
            if not sid:
                print(f"跳过技能 {p.name}：缺少 id", file=sys.stderr)
                continue
            data["_file"] = str(p)
            self.skills[sid] = data
        print(f"已加载 {len(self.skills)} 个技能：{', '.join(sorted(self.skills))}")

    def manifest(self) -> dict[str, Any]:
        return {
            "name": self.args.name,
            "version": "1.0.0",
            "ai": {"base": self.args.ai_base, "model": self.args.ai_model},
            "skills": [
                {
                    "id": s["id"],
                    "name": s.get("name", s["id"]),
                    "description": s.get("description", ""),
                    "requires_agent": bool(s.get("requires_agent", False)),
                }
                for s in self.skills.values()
            ],
        }

    def list_ai_models(self) -> list[str]:
        """列当前 AI 接口的模型供教师选择：接口 /models 列表 + 当前模型 + 常见本地别名。"""
        base = str(self.args.ai_base).rstrip("/")
        out: list[str] = []
        for m in (str(self.args.ai_model), "model-llm"):
            if m and m not in out:
                out.append(m)
        try:
            req = urllib.request.Request(base + "/models", method="GET")
            with urllib.request.urlopen(req, timeout=2.5) as resp:
                if resp.status == 200:
                    payload = json.loads(resp.read().decode("utf-8", "replace"))
                    for item in (payload.get("data") or []):
                        mid = str((item or {}).get("id") or "").strip()
                        if mid and mid not in out:
                            out.append(mid)
        except Exception:
            pass
        return out

    def set_model(self, model: str) -> str:
        model = str(model or "").strip()
        if not model:
            raise ValueError("模型名不能为空")
        if len(model) > 160 or not re.match(r"^[\w./:@+\-]+$", model):
            raise ValueError("模型名格式不正确")
        self.args.ai_model = model
        save_bridge_config(self.args.ai_base, model)
        print(f"模型已切换为：{model}（已保存到 {CONFIG_PATH.name}）", flush=True)
        return model

    def run(self, skill_id: str, input_data: dict[str, Any]) -> dict[str, Any]:
        skill = self.skills.get(skill_id)
        if not skill:
            raise ValueError(f"未知技能：{skill_id}")
        if skill.get("kind") == "local_file":
            text = self._read_local_file(input_data)
            return {"ok": True, "skill": skill_id, "text": text, "patch": None}

        prompt = self._render(skill, input_data)
        system = str(skill.get("system") or "你是教师的课件制作助手。")
        text = self._call_ai(system, prompt)
        patch = extract_json(text)
        # 如果模型把 JSON 包在文字里，text 仍保留原文方便前端展示。
        return {"ok": True, "skill": skill_id, "text": text, "patch": patch}

    def _render(self, skill: dict[str, Any], input_data: dict[str, Any]) -> str:
        deck = input_data.get("deck")
        try:
            deck_json = json.dumps(deck, ensure_ascii=False, indent=2) if deck else "（无）"
        except Exception:
            deck_json = str(deck)[:8000]
        values = {
            "brief": str(input_data.get("brief") or "请根据课程信息设计。"),
            "course_title": str(input_data.get("course_title") or ""),
            "lesson_title": str(input_data.get("lesson_title") or ""),
            "page_title": str(input_data.get("page_title") or ""),
            "deck_json": deck_json[:12000],
        }
        template = str(skill.get("template") or "{{brief}}")
        for k, v in values.items():
            template = template.replace("{{" + k + "}}", v)
        return template

    def _call_ai(self, system: str, prompt: str) -> str:
        if self.args.mock_ai:
            return mock_answer(prompt)
        url = self.args.ai_base.rstrip("/") + "/chat/completions"
        body = {
            "model": self.args.ai_model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": prompt},
            ],
            "temperature": 0.35,
            "max_tokens": int(self.args.max_tokens),
        }
        req = urllib.request.Request(
            url,
            data=json.dumps(body, ensure_ascii=False).encode("utf-8"),
            headers={"Content-Type": "application/json"},
            method="POST",
        )
        if self.args.ai_key:
            req.add_header("Authorization", "Bearer " + self.args.ai_key)
        try:
            with urllib.request.urlopen(req, timeout=self.args.timeout) as resp:
                raw = resp.read().decode("utf-8", "replace")
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", "replace")[:300]
            raise RuntimeError(f"AI 接口 HTTP {exc.code}：{detail}")
        except urllib.error.URLError as exc:
            raise RuntimeError(f"无法连接 AI 接口：{exc.reason}")
        data = json.loads(raw)
        content = (
            data.get("choices", [{}])[0]
            .get("message", {})
            .get("content", "")
        )
        if isinstance(content, list):
            content = "".join(x.get("text", "") for x in content if isinstance(x, dict))
        if not str(content).strip():
            raise RuntimeError("AI 接口没有返回有效内容")
        return str(content).strip()

    def _read_local_file(self, input_data: dict[str, Any]) -> str:
        raw = str(input_data.get("path") or "").strip()
        if not raw:
            raise ValueError("缺少 path")
        candidate = (self.workspace / raw).resolve()
        try:
            candidate.relative_to(self.workspace)
        except ValueError:
            raise ValueError("只允许读取 workspace 目录内的文件")
        if not candidate.is_file():
            raise ValueError(f"文件不存在：{raw}")
        if candidate.suffix.lower() not in TEXT_SUFFIXES:
            raise ValueError("只支持 txt/md/json/csv/html 文本文件")
        if candidate.stat().st_size > MAX_TEXT_FILE:
            raise ValueError("文件超过 200KB")
        text = candidate.read_text(encoding="utf-8", errors="replace")
        return f"# 本地资料：{candidate.name}\n\n{text}"


def mock_answer(prompt: str) -> str:
    """仅用于本地联调，不调用模型；让 UI 在没有 Ollama 时也能跑通。"""
    if "issues" in prompt or "审查" in prompt:
        return json.dumps({
            "summary": "整体结构完整，建议把导入和练习再收紧一点。",
            "issues": [
                "P1 封面缺少本课学习目标，学生不知道要学什么。",
                "练习页题干较长，投屏时字号可能偏小。",
                "建议在总结页补一条可检查的作业要求。",
            ],
        }, ensure_ascii=False)
    if '"pages":' in prompt or '4-6 页' in prompt:
        return json.dumps({
            "summary": "演示用 mock 大纲，可替换真实模型输出。",
            "pages": [
                {"title": "导入：从生活问题开始", "blocks": [
                    {"type": "title", "text": "先猜一猜"},
                    {"type": "text", "text": "用一个学生熟悉的场景引出本课问题。"},
                    {"type": "note", "text": "教师提示：先不公布概念，收集学生的直觉答案。"},
                ]},
                {"title": "概念：把问题拆成规则", "blocks": [
                    {"type": "title", "text": "规则 + 事实"},
                    {"type": "text", "text": "把刚才的直觉改写成一条可以执行的规则。"},
                ]},
                {"title": "总结与作业", "blocks": [
                    {"type": "title", "text": "今天学到了什么"},
                    {"type": "text", "text": "用自己的话复述一次推理过程，并完成课后练习。"},
                ]},
            ],
        }, ensure_ascii=False)
    return json.dumps({
        "blocks": [
            {"type": "title", "text": "当前页草稿"},
            {"type": "text", "text": "这是本地 Agent 返回的演示块，可在编辑器里继续修改。"},
            {"type": "note", "text": "教师提示：确认本页与前后页的衔接。"},
        ],
    }, ensure_ascii=False)


def make_handler(bridge: Bridge):
        class Handler(BaseHTTPRequestHandler):
            server_version = "TeacherLocalAgent/1.0"
            allowed_origins = tuple(getattr(bridge.args, "allowed_origins", ()))

            def log_message(self, fmt: str, *args: Any) -> None:
                print("%s - %s" % (self.address_string(), fmt % args), file=sys.stderr)

            def do_OPTIONS(self) -> None:
                if not allowed_origin(self):
                    self.send_response(403)
                    self.end_headers()
                    return
                self.send_response(204)
                add_cors_headers(self)
                self.end_headers()

            def _authorized(self) -> bool:
                if not bridge.token:
                    return False
                header = self.headers.get("Authorization", "")
                token = header[7:].strip() if header.startswith("Bearer ") else ""
                return hmac.compare_digest(token, bridge.token)

            def _need_auth(self) -> bool:
                if self._authorized():
                    return True
                error_response(self, 401, "令牌无效")
                return False

            def _mcp_origin_ok(self) -> bool:
                origin = (self.headers.get("Origin") or "").strip()
                # 原生连接器通常不带 Origin；带 Origin 时必须是通过校验的平台/回环来源，避免网页 CSRF。
                return not origin or bool(allowed_origin(self))

            def do_GET(self) -> None:
                path = urlparse(self.path).path
                if path in ("/mcp", "/mcp/"):
                    if not self._mcp_origin_ok():
                        error_response(self, 403, "origin not allowed")
                        return
                    body = json.dumps({"ok": True, "mcp": "/mcp", "message": "请用 POST 发送 MCP JSON-RPC 消息"}, ensure_ascii=False).encode("utf-8")
                    self.send_response(405)
                    self.send_header("Allow", "POST")
                    self.send_header("Content-Type", "application/json; charset=utf-8")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                    return
                if path in ("/helper", "/helper/"):
                    body = HELPER_HTML.encode("utf-8")
                    self.send_response(200)
                    self.send_header("Content-Type", "text/html; charset=utf-8")
                    self.send_header("Content-Length", str(len(body)))
                    self.send_header("Cache-Control", "no-store")
                    self.end_headers()
                    self.wfile.write(body)
                    return
                if path == "/health":
                    json_response(self, 200, {
                        "ok": True,
                        "name": bridge.args.name,
                        "skills": len(bridge.skills),
                        "model": bridge.args.ai_model,
                        "connector_session": connector_session_path().is_file(),
                        "mcp_url": f"http://{bridge.args.host}:{bridge.args.port}/mcp",
                        "mcp": course_mcp_status(),
                    })
                    return
                if path == "/v1/manifest":
                    if self._need_auth():
                        json_response(self, 200, bridge.manifest())
                    return
                if path == "/v1/ai/models":
                    if self._need_auth():
                        json_response(self, 200, {
                            "ok": True,
                            "base": bridge.args.ai_base,
                            "model": bridge.args.ai_model,
                            "models": bridge.list_ai_models(),
                        })
                    return
                error_response(self, 404, "not found")

            def do_POST(self) -> None:
                path = urlparse(self.path).path
                if path in ("/mcp", "/mcp/"):
                    if not self._mcp_origin_ok():
                        error_response(self, 403, "origin not allowed")
                        return
                    ctype = (self.headers.get("Content-Type") or "").lower()
                    if ctype and not ctype.startswith("application/json"):
                        error_response(self, 415, "Content-Type 必须是 application/json")
                        return
                    try:
                        length = int(self.headers.get("Content-Length", "0"))
                    except ValueError:
                        length = 0
                    if length <= 0 or length > MAX_MCP_BODY:
                        error_response(self, 413, "MCP 请求体为空或超过 48MB")
                        return
                    try:
                        payload = json.loads(self.rfile.read(length).decode("utf-8"))
                    except Exception:
                        json_response(self, 400, {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "Parse error"}})
                        return
                    try:
                        mod = load_course_mcp()
                    except RuntimeError as exc:
                        error_response(self, 500, str(exc))
                        return
                    status, response, extra_headers = mcp_dispatch(mod, payload)
                    body = b"" if response is None else json.dumps(response, ensure_ascii=False).encode("utf-8")
                    self.send_response(status)
                    self.send_header("Content-Type", "application/json; charset=utf-8")
                    self.send_header("Content-Length", str(len(body)))
                    self.send_header("Cache-Control", "no-store")
                    for key, value in extra_headers.items():
                        self.send_header(key, value)
                    add_cors_headers(self)
                    self.end_headers()
                    if body:
                        self.wfile.write(body)
                    return
                if path == "/v1/connector/session":
                    if not self._need_auth():
                        return
                    try:
                        length = int(self.headers.get("Content-Length", "0"))
                    except ValueError:
                        length = 0
                    if length <= 0 or length > MAX_BODY:
                        error_response(self, 413, "请求体为空或过大")
                        return
                    try:
                        body = json.loads(self.rfile.read(length).decode("utf-8"))
                        if not isinstance(body, dict):
                            raise ValueError("请求体必须是 JSON 对象")
                        result = save_connector_session(body.get("base_url"), body.get("token"))
                        reset_course_mcp_session()
                        print(f"已同步教师端连接器登录态（{result.get('base_url')}）", flush=True)
                        json_response(self, 200, result)
                    except ValueError as exc:
                        error_response(self, 400, str(exc))
                    except Exception as exc:
                        error_response(self, 500, f"保存连接器登录态失败：{exc}")
                    return
                if path == "/v1/ai/model":
                    if not self._need_auth():
                        return
                    try:
                        length = int(self.headers.get("Content-Length", "0"))
                    except ValueError:
                        length = 0
                    if length <= 0 or length > MAX_BODY:
                        error_response(self, 413, "请求体为空或过大")
                        return
                    try:
                        body = json.loads(self.rfile.read(length).decode("utf-8"))
                        if not isinstance(body, dict):
                            raise ValueError("请求体必须是 JSON 对象")
                        model = bridge.set_model(body.get("model"))
                        json_response(self, 200, {"ok": True, "model": model, "base": bridge.args.ai_base})
                    except ValueError as exc:
                        error_response(self, 400, str(exc))
                    except Exception as exc:
                        error_response(self, 500, f"内部错误：{exc}")
                    return
                if not path.startswith("/v1/skills/") or not path.endswith("/run"):
                    error_response(self, 404, "not found")
                    return
                if not self._need_auth():
                    return
                skill = unquote(path[len("/v1/skills/"):-len("/run")]).strip()
                try:
                    length = int(self.headers.get("Content-Length", "0"))
                except ValueError:
                    length = 0
                if length <= 0 or length > MAX_BODY:
                    error_response(self, 413, "请求体为空或过大")
                    return
                try:
                    body = json.loads(self.rfile.read(length).decode("utf-8"))
                    data = body.get("input") if isinstance(body.get("input"), dict) else body
                    if not isinstance(data, dict):
                        raise ValueError("input 必须是 JSON 对象")
                    result = bridge.run(skill, data)
                    json_response(self, 200, result)
                except ValueError as exc:
                    error_response(self, 400, str(exc))
                except RuntimeError as exc:
                    error_response(self, 502, str(exc))
                except Exception as exc:
                    error_response(self, 500, f"内部错误：{exc}")

        return Handler


def parse_args() -> argparse.Namespace:
    p = argparse.ArgumentParser(description="教师本地 Agent Bridge")
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--port", type=int, default=8765)
    p.add_argument("--token", default=os.environ.get("BRIDGE_TOKEN", ""))
    p.add_argument("--name", default="teacher-local-agent")
    p.add_argument("--skills-dir", default=str(BUNDLE_DIR / "skills"))
    p.add_argument("--workspace", default=str(APP_DIR / "workspace"))
    p.add_argument("--ai-base", default=os.environ.get("AI_BASE", ""))
    p.add_argument("--ai-key", default=os.environ.get("AI_KEY", ""))
    p.add_argument("--ai-model", default=os.environ.get("AI_MODEL", ""))
    p.add_argument("--max-tokens", type=int, default=3200)
    p.add_argument("--timeout", type=int, default=120)
    p.add_argument("--mock-ai", action="store_true", help="仅联调：不调用模型，返回演示 JSON")
    p.add_argument("--allow-origin", action="append", dest="allow_origins", default=[],
                   help="允许浏览器直连的 Origin，可重复；默认只允许本机 9000")
    args = p.parse_args()
    default_origins = DEFAULT_ALLOWED_ORIGINS
    if IS_FROZEN:
        default_origins = DEFAULT_ALLOWED_ORIGINS + "," + DEPLOYED_ALLOWED_ORIGINS
    raw_origins = os.environ.get("BRIDGE_ALLOWED_ORIGINS", default_origins)
    origins = [x.strip() for x in raw_origins.split(",") if x.strip()]
    origins.extend(args.allow_origins)
    args.allowed_origins = tuple(dict.fromkeys(origins))
    # 教师手动保存过的模型配置（exe 旁 TeacherBridge.config.json）优先于自动探测
    cfg = load_bridge_config()
    if not args.ai_base and str(cfg.get("ai_base") or "").strip():
        args.ai_base = str(cfg.get("ai_base")).strip()
    if not args.ai_model and str(cfg.get("ai_model") or "").strip():
        args.ai_model = str(cfg.get("ai_model")).strip()
    if not args.ai_base or not args.ai_model:
        base, model = detect_local_ai() if IS_FROZEN else ("http://127.0.0.1:11434/v1", "qwen2.5:7b")
        if not args.ai_base:
            args.ai_base = base
        if not args.ai_model:
            args.ai_model = model
    if not args.token and IS_FROZEN:
        args.token = make_random_token()
    if not args.token:
        p.error("必须设置 BRIDGE_TOKEN（或传 --token），不能空令牌启动")
    return args


def main() -> None:
    args = parse_args()
    bridge = Bridge(args)
    server = ThreadingHTTPServer((args.host, args.port), make_handler(bridge))
    print(f"Teacher Local Agent 已启动：http://{args.host}:{args.port}", flush=True)
    print(f"豆包 HTTP MCP 连接器：http://{args.host}:{args.port}/mcp", flush=True)
    print(f"本次 Token：{args.token}", flush=True)
    print(f"AI 接口：{args.ai_base}  模型={args.ai_model}（可在教师端「AI 助手 → 配置」修改）", flush=True)
    print(f"允许来源：{', '.join(args.allowed_origins)}", flush=True)
    print(f"Workspace：{bridge.workspace}", flush=True)
    print("在豆包「连接器 → 新建自定义连接器」选择 HTTP，服务器名称填 course-service，URL 填上面的 /mcp 地址，Headers 留空即可。", flush=True)
    print("把上面的 Token 填到教师端「AI 助手 → 配置 → 直连 Token」。按 Ctrl+C 停止。", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        print("\n已停止。")
    finally:
        server.server_close()


if __name__ == "__main__":
    try:
        main()
    except SystemExit as exc:
        if IS_FROZEN and exc.code:
            try:
                input("启动失败，按回车关闭…")
            except Exception:
                pass
        raise
