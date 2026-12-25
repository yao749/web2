#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""course-service 的独立 MCP 适配层 / 本地课件连接器（stdio，纯标准库）。

- 通过教师 Bearer Token 调现有 course-service 接口；
- 登录态优先读取教师端经本机 TeacherBridge 同步的 session 文件；
- 提供读课程/读课件/补丁工具，以及 courseware_* 草稿工具；
- 草稿先作为隐藏材料保存，只能由教师在教师端预览后手动发布，连接器不能覆盖已发布课件。

环境变量：
  COURSE_BASE_URL    课程服务地址，默认 http://127.0.0.1:9000（无 Bridge 会话时）
  COURSE_TOKEN       教师 JWT（无 Bridge 会话时优先）
  COURSE_TOKEN_FILE  教师 JWT 文件（默认 mcp/course-token.txt）
  COURSE_CONNECTOR_SESSION_FILE  覆盖本机 Bridge 同步的 connector.json 路径
  COURSE_IGNORE_BRIDGE_SESSION   设为 1 时忽略 Bridge 会话文件
  COURSE_USER_ID     可选：本地联调时自动登录
  COURSE_PASSWORD    可选：本地联调时自动登录

协议：MCP stdio，JSON-RPC 2.0，一行一个消息。
"""
from __future__ import annotations

import base64
import copy
import datetime
import hashlib
import html as html_lib
import json
import mimetypes
import os
import re
import sys
import urllib.error
import urllib.request
import uuid
from pathlib import Path
from typing import Any
from urllib.parse import quote, urlparse

SERVER_NAME = "course-service-mcp"
SERVER_VERSION = "0.3.0"
PROTOCOL_VERSION = "2024-11-05"
MCP_DIR = Path(__file__).resolve().parent
MAX_RESPONSE = 2 * 1024 * 1024
MAX_TOOL_TEXT = 30000
MAX_ASSET_BYTES = 30 * 1024 * 1024
MAX_DRAFT_HISTORY = 5
DRAFT_SOURCE = "doubao-local-connector"


def log(message: str) -> None:
    """MCP 的 stdout 只能放协议消息，日志统一走 stderr。"""
    print(f"[course-mcp] {message}", file=sys.stderr, flush=True)


def clip(value: Any, limit: int) -> str:
    return str(value or "")[:limit]


def as_int(value: Any, default: int = 0) -> int:
    try:
        return int(value)
    except (TypeError, ValueError):
        return default


class CourseApiError(RuntimeError):
    pass


def connector_session_path() -> Path:
    override = os.environ.get("COURSE_CONNECTOR_SESSION_FILE", "").strip()
    if override:
        return Path(override).expanduser()
    if os.name == "nt":
        base = os.environ.get("LOCALAPPDATA") or str(Path.home() / "AppData" / "Local")
        return Path(base) / "TeacherBridge" / "connector.json"
    return Path.home() / ".config" / "TeacherBridge" / "connector.json"


def read_connector_session() -> dict[str, str]:
    """读取教师端通过本机 TeacherBridge 同步的当前登录态（不打印、不写日志）。"""
    if os.environ.get("COURSE_IGNORE_BRIDGE_SESSION", "").strip() in {"1", "true", "yes"}:
        return {}
    path = connector_session_path()
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return {}
    if not isinstance(data, dict):
        return {}
    base = str(data.get("base_url") or "").strip().rstrip("/")
    token = str(data.get("token") or "").strip()
    if token.lower().startswith("bearer "):
        token = token[7:].strip()
    return {"base_url": base, "token": token}


class CourseApi:
    def __init__(self) -> None:
        session = read_connector_session()
        env_base = os.environ.get("COURSE_BASE_URL", "").strip()
        session_base = str(session.get("base_url") or "").strip()
        session_token = self._clean_token(session.get("token", ""))
        self._using_bridge_session = bool(session_token and session_base)
        if self._using_bridge_session:
            # 教师端“同步登录态到本地连接器”写入的本机会话优先，避免沿用旧 token 文件。
            self.base_url = session_base.rstrip("/")
            self.token = session_token
            log(f"已读取本机 Bridge 同步的教师登录态（平台：{self.base_url}）")
        else:
            self.base_url = (env_base or "http://127.0.0.1:9000").rstrip("/")
            self.token = self._clean_token(os.environ.get("COURSE_TOKEN", ""))
            token_file = os.environ.get("COURSE_TOKEN_FILE", "").strip()
            if not self.token and token_file:
                self.token = self._read_token_file(Path(token_file))
            if not self.token:
                self.token = self._read_token_file(MCP_DIR / "course-token.txt")
        self.user_id = os.environ.get("COURSE_USER_ID", "").strip()
        self.password = os.environ.get("COURSE_PASSWORD", "")

    @staticmethod
    def _clean_token(raw: str) -> str:
        token = (raw or "").strip()
        if token.lower().startswith("bearer "):
            token = token[7:].strip()
        return token

    @classmethod
    def _read_token_file(cls, path: Path) -> str:
        if not path.is_file():
            return ""
        for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
            line = line.strip()
            if line and not line.startswith("#"):
                return cls._clean_token(line)
        return ""

    def _login(self) -> None:
        if not self.user_id or not self.password:
            raise CourseApiError(
                "缺少教师令牌：请设置 COURSE_TOKEN、COURSE_TOKEN_FILE，"
                "或本地联调用的 COURSE_USER_ID / COURSE_PASSWORD"
            )
        body = json.dumps(
            {"user_id": self.user_id, "password": self.password, "role": "teacher"},
            ensure_ascii=False,
        ).encode("utf-8")
        req = urllib.request.Request(
            self.base_url + "/api/auth/login",
            data=body,
            headers={"Content-Type": "application/json", "Accept": "application/json"},
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=20) as resp:
                data = json.loads(resp.read().decode("utf-8", "replace"))
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", "replace")[:300]
            raise CourseApiError(f"教师登录失败 HTTP {exc.code}：{detail}") from exc
        except urllib.error.URLError as exc:
            raise CourseApiError(f"无法连接课程服务：{exc.reason}") from exc
        token = str(data.get("token") or "").strip()
        if not token:
            raise CourseApiError("教师登录没有返回 token")
        self.token = token
        log("已使用 COURSE_USER_ID / COURSE_PASSWORD 登录教师账号")

    def _reload_bridge_session(self) -> bool:
        if not self._using_bridge_session:
            return False
        session = read_connector_session()
        token = session.get("token") or ""
        if not token or token == self.token:
            return False
        self.token = token
        if session.get("base_url"):
            self.base_url = session["base_url"].rstrip("/")
        return True

    def request(self, method: str, path: str, body: dict[str, Any] | None = None, retry_auth: bool = True) -> Any:
        if not self.token:
            self._login()
        headers = {"Accept": "application/json"}
        data = None
        if body is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(body, ensure_ascii=False).encode("utf-8")
        if self.token:
            headers["Authorization"] = "Bearer " + self.token
        req = urllib.request.Request(
            self.base_url + path,
            data=data,
            headers=headers,
            method=method,
        )
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                raw = resp.read(MAX_RESPONSE)
                if not raw:
                    return {}
                return json.loads(raw.decode("utf-8", "replace"))
        except urllib.error.HTTPError as exc:
            if exc.code == 401 and retry_auth:
                if self._reload_bridge_session():
                    return self.request(method, path, body=body, retry_auth=False)
                if self.user_id and self.password:
                    self.token = ""
                    self._login()
                    return self.request(method, path, body=body, retry_auth=False)
                raise CourseApiError(
                    "教师登录态已失效：请在教师端「AI 助手 → 配置」点「同步登录态到本地连接器」后重试"
                ) from exc
            detail = exc.read().decode("utf-8", "replace")[:500]
            raise CourseApiError(f"课程服务返回 HTTP {exc.code}：{detail}") from exc
        except urllib.error.URLError as exc:
            raise CourseApiError(f"无法连接课程服务 {self.base_url}：{exc.reason}") from exc
        except json.JSONDecodeError as exc:
            raise CourseApiError("课程服务返回了非 JSON 内容") from exc

    def upload_file(self, course_id: str, filename: str, content: bytes, mime: str = "") -> dict[str, Any]:
        if not self.token:
            self._login()
        safe_ext = Path(filename).suffix.lower()
        ascii_name = "asset" + safe_ext
        boundary = "----CourseMcp" + uuid.uuid4().hex
        content_type = mime or mimetypes.guess_type(filename)[0] or "application/octet-stream"
        head = (
            f"--{boundary}\r\n"
            f"Content-Disposition: form-data; name=\"file\"; filename=\"{ascii_name}\"; filename*=UTF-8''{quote(filename, safe='')}\r\n"
            f"Content-Type: {content_type}\r\n\r\n"
        ).encode("utf-8")
        tail = f"\r\n--{boundary}--\r\n".encode("utf-8")
        body = head + content + tail
        headers = {
            "Accept": "application/json",
            "Authorization": "Bearer " + self.token,
            "Content-Type": f"multipart/form-data; boundary={boundary}",
            "Content-Length": str(len(body)),
        }
        url = self.base_url + f"/api/teacher/courses/{quote(course_id, safe='')}/files?category=material"
        req = urllib.request.Request(url, data=body, headers=headers, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=60) as resp:
                raw = resp.read(MAX_RESPONSE)
                return json.loads(raw.decode("utf-8", "replace")) if raw else {}
        except urllib.error.HTTPError as exc:
            if exc.code == 401 and self._reload_bridge_session():
                return self.upload_file(course_id, filename, content, mime)
            if exc.code == 401 and self.user_id and self.password:
                self.token = ""
                self._login()
                return self.upload_file(course_id, filename, content, mime)
            detail = exc.read().decode("utf-8", "replace")[:500]
            raise CourseApiError(f"上传素材失败 HTTP {exc.code}：{detail}") from exc
        except urllib.error.URLError as exc:
            raise CourseApiError(f"无法连接课程服务 {self.base_url}：{exc.reason}") from exc

    def courses(self) -> list[dict[str, Any]]:
        data = self.request("GET", "/api/teacher/courses")
        return data.get("courses") if isinstance(data, dict) else []

    def lessons(self, course_id: str) -> list[dict[str, Any]]:
        data = self.request("GET", f"/api/teacher/courses/{quote(course_id, safe='')}/lessons")
        return data.get("lessons") if isinstance(data, dict) else []

    def materials(self, course_id: str) -> list[dict[str, Any]]:
        data = self.request(
            "GET", f"/api/teacher/courses/{quote(course_id, safe='')}/materials"
        )
        return data.get("materials") if isinstance(data, dict) else []

    def find_material(self, course_id: str, material_id: str) -> dict[str, Any]:
        for item in self.materials(course_id):
            if str(item.get("id")) == material_id:
                return item
        raise CourseApiError(f"找不到课件材料：{material_id}")

    def create_page(self, course_id: str, payload: dict[str, Any]) -> dict[str, Any]:
        data = self.request("POST", f"/api/teacher/courses/{quote(course_id, safe='')}/pages", payload)
        return data if isinstance(data, dict) else {}

    def update_material(self, material_id: str, payload: dict[str, Any]) -> dict[str, Any]:
        data = self.request("PATCH", f"/api/teacher/materials/{quote(material_id, safe='')}", payload)
        return data if isinstance(data, dict) else {}

    def set_material_visible(self, material_id: str, visible: bool) -> dict[str, Any]:
        data = self.request(
            "PATCH",
            f"/api/teacher/materials/{quote(material_id, safe='')}/visible",
            {"visible": bool(visible)},
        )
        return data if isinstance(data, dict) else {}

    def delete_material(self, material_id: str) -> Any:
        return self.request("DELETE", f"/api/teacher/materials/{quote(material_id, safe='')}")


def load_editor_json(material: dict[str, Any]) -> dict[str, Any]:
    raw = material.get("editor_json")
    if not isinstance(raw, str) or not raw.strip():
        raise CourseApiError("这份材料不是可视化课件，或者没有 editor_json")
    try:
        doc = json.loads(raw)
    except json.JSONDecodeError as exc:
        raise CourseApiError("课件的 editor_json 不是合法 JSON") from exc
    if not isinstance(doc, dict):
        raise CourseApiError("课件 editor_json 顶层必须是对象")
    return doc


def deck_rev(material: dict[str, Any]) -> str:
    raw = str(material.get("editor_json") or "")
    return hashlib.sha256(raw.encode("utf-8")).hexdigest()[:16]


def version_pages(doc: dict[str, Any], version: str) -> list[dict[str, Any]]:
    if version == "teacher":
        teacher = doc.get("teacher")
        pages = teacher.get("pages") if isinstance(teacher, dict) else None
        if not isinstance(pages, list) or not pages:
            raise CourseApiError("教师版还没有页面，请先在教师端切到教师版生成")
        return pages
    pages = doc.get("pages")
    return pages if isinstance(pages, list) else []


def block_summary(block: Any) -> dict[str, Any]:
    if not isinstance(block, dict):
        return {"type": "unknown", "text": ""}
    typ = clip(block.get("type"), 20)
    text = block.get("text")
    if not isinstance(text, str):
        text = block.get("q") if isinstance(block.get("q"), str) else ""
    return {"type": typ, "text": clip(text, 120)}


def outline_of(pages: list[dict[str, Any]]) -> list[dict[str, Any]]:
    result: list[dict[str, Any]] = []
    for index, page in enumerate(pages[:50], start=1):
        if not isinstance(page, dict):
            continue
        blocks = page.get("blocks") if isinstance(page.get("blocks"), list) else []
        result.append(
            {
                "index": index,
                "id": clip(page.get("id"), 80),
                "title": clip(page.get("title") or f"第 {index} 页", 80),
                "block_count": len(blocks),
                "types": [clip(b.get("type"), 20) for b in blocks[:20] if isinstance(b, dict)],
            }
        )
    return result


def normalize_block(raw: Any) -> dict[str, Any] | None:
    if not isinstance(raw, dict):
        return None
    typ = str(raw.get("type") or "").strip()
    if typ not in {"title", "text", "note", "fill", "qa", "single", "multi"}:
        return None

    def text(key: str, limit: int) -> str | None:
        value = raw.get(key)
        if not isinstance(value, str):
            return None
        return value.strip()[:limit]

    if typ == "title":
        value = text("text", 120)
        return {"type": typ, "text": value} if value else None
    if typ == "text":
        value = text("text", 5000)
        return {"type": typ, "text": value} if value else None
    if typ == "note":
        value = text("text", 3000)
        return {"type": typ, "text": value} if value else None
    if typ == "fill":
        q = text("q", 2000)
        return {"type": typ, "q": q, "answer": text("answer", 500) or ""} if q else None
    if typ == "qa":
        q = text("q", 2000)
        if not q:
            return None
        keywords = raw.get("keywords")
        words = []
        if isinstance(keywords, list):
            words = [str(x).strip()[:40] for x in keywords[:10] if isinstance(x, str) and x.strip()]
        return {"type": typ, "q": q, "answer": text("answer", 3000) or "", "keywords": words}
    if typ in {"single", "multi"}:
        options = raw.get("options")
        if not isinstance(options, list):
            return None
        opts = [str(x).strip()[:300] for x in options[:8] if str(x).strip()]
        if len(opts) < 2:
            return None
        q = text("q", 2000)
        if not q:
            return None
        if typ == "single":
            answer = as_int(raw.get("answer"), 0)
            if answer < 0 or answer >= len(opts):
                answer = 0
            return {"type": typ, "q": q, "options": opts, "answer": answer}
        raw_answer = raw.get("answer") if isinstance(raw.get("answer"), list) else []
        answers = [as_int(x, -1) for x in raw_answer[:8]]
        answers = [x for x in answers if 0 <= x < len(opts)]
        return {"type": typ, "q": q, "options": opts, "answer": answers}
    return None


def normalize_page(raw: Any) -> dict[str, Any] | None:
    if not isinstance(raw, dict):
        return None
    title = clip(raw.get("title") or "新页", 60).strip() or "新页"
    blocks_raw = raw.get("blocks") if isinstance(raw.get("blocks"), list) else []
    blocks = [b for b in (normalize_block(x) for x in blocks_raw[:20]) if b]
    if not blocks:
        return None
    return {"title": title, "blocks": blocks}


def normalize_patch(raw: Any) -> dict[str, Any] | None:
    if not isinstance(raw, dict):
        return None
    out: dict[str, Any] = {}
    summary = raw.get("summary")
    if isinstance(summary, str):
        out["summary"] = summary[:4000]
    pages_raw = raw.get("pages")
    if isinstance(pages_raw, list):
        pages = [p for p in (normalize_page(x) for x in pages_raw[:12]) if p]
        if pages:
            out["pages"] = pages
    blocks_raw = raw.get("blocks")
    if isinstance(blocks_raw, list):
        blocks = [b for b in (normalize_block(x) for x in blocks_raw[:30]) if b]
        if blocks:
            out["blocks"] = blocks
    issues_raw = raw.get("issues")
    if isinstance(issues_raw, list):
        issues = [x.strip()[:1200] for x in issues_raw[:30] if isinstance(x, str) and x.strip()]
        if issues:
            out["issues"] = issues
    return out or None


DEFAULT_DRAFT_THEME: dict[str, Any] = {
    "font": "system-ui, -apple-system, 'Segoe UI', 'Microsoft YaHei', sans-serif",
    "size": 22,
    "color": "#1f2937",
    "bg": "#ffffff",
    "accent": "#0f5132",
    "pagerStyle": "bar",
    "pagerPrev": "上一页",
    "pagerNext": "下一页",
}
ALLOWED_ASSET_SUFFIXES = {".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".html", ".htm"}


def clean_text(value: Any, limit: int) -> str:
    return str(value or "").strip()[:limit]


def normalize_draft_theme(raw: Any) -> dict[str, Any]:
    theme = dict(DEFAULT_DRAFT_THEME)
    if not isinstance(raw, dict):
        return theme
    color_keys = ("color", "bg", "accent")
    for key in color_keys:
        value = str(raw.get(key) or "").strip()
        if re.match(r"^#[0-9a-fA-F]{3,8}$", value):
            theme[key] = value
    font = str(raw.get("font") or "").strip()
    if font and len(font) <= 180 and "<" not in font and ">" not in font:
        theme["font"] = font
    try:
        size = int(raw.get("size"))
        if 12 <= size <= 40:
            theme["size"] = size
    except (TypeError, ValueError):
        pass
    for key, limit in (("pagerStyle", 20), ("pagerPrev", 20), ("pagerNext", 20)):
        value = str(raw.get(key) or "").strip()
        if value:
            theme[key] = value[:limit]
    return theme


def _valid_image_src(src: str) -> bool:
    if re.match(r"^https?://[^\s\"'<>]+$", src):
        return True
    return bool(re.match(r"^/api/files/[A-Za-z0-9_-]{8,80}/raw(?:\?[A-Za-z0-9_=&%.-]*)?$", src))


def normalize_draft_block(raw: Any, block_id: str) -> dict[str, Any] | None:
    if not isinstance(raw, dict):
        return None
    typ = str(raw.get("type") or "").strip()
    if typ not in {"title", "text", "note", "image", "code", "fill", "qa", "single", "multi"}:
        return None
    out: dict[str, Any] = {"id": block_id, "type": typ, "style": {}}
    if typ == "title":
        text = clean_text(raw.get("text"), 120)
        if not text:
            return None
        out["text"] = text
        out["style"] = {"size": 30}
        return out
    if typ == "text":
        text = clean_text(raw.get("text"), 5000)
        if not text:
            return None
        out["text"] = text
        return out
    if typ == "note":
        text = clean_text(raw.get("text"), 3000)
        if not text:
            return None
        out["text"] = text
        out["teacherOnly"] = True
        return out
    if typ == "image":
        src = clean_text(raw.get("src"), 500)
        if not _valid_image_src(src):
            return None
        out["src"] = src
        try:
            width = int(raw.get("width") or 80)
        except (TypeError, ValueError):
            width = 80
        out["width"] = max(20, min(100, width))
        return out
    if typ == "code":
        file_id = clean_text(raw.get("fileId") or raw.get("file_id"), 80)
        if not re.match(r"^[A-Za-z0-9_-]{8,80}$", file_id):
            return None
        out["fileId"] = file_id
        out["name"] = clean_text(raw.get("name") or "互动课件", 80)
        try:
            height = int(raw.get("height") or 420)
        except (TypeError, ValueError):
            height = 420
        out["height"] = max(120, min(1400, height))
        return out
    if typ in {"single", "multi"}:
        options = raw.get("options")
        if not isinstance(options, list):
            return None
        opts = [clean_text(x, 300) for x in options[:8] if clean_text(x, 300)]
        if len(opts) < 2:
            return None
        q = clean_text(raw.get("q"), 2000)
        if not q:
            return None
        out["q"] = q
        out["options"] = opts
        if typ == "single":
            answer = as_int(raw.get("answer"), 0)
            out["answer"] = answer if 0 <= answer < len(opts) else 0
        else:
            raw_answer = raw.get("answer") if isinstance(raw.get("answer"), list) else []
            answers = []
            for x in raw_answer[:8]:
                idx = as_int(x, -1)
                if 0 <= idx < len(opts) and idx not in answers:
                    answers.append(idx)
            out["answer"] = answers
        return out
    if typ == "fill":
        q = clean_text(raw.get("q"), 2000)
        if not q:
            return None
        out["q"] = q
        out["answer"] = clean_text(raw.get("answer"), 500)
        return out
    if typ == "qa":
        q = clean_text(raw.get("q"), 2000)
        if not q:
            return None
        out["q"] = q
        out["answer"] = clean_text(raw.get("answer"), 3000)
        keywords = raw.get("keywords")
        out["keywords"] = (
            [clean_text(x, 40) for x in keywords[:10] if clean_text(x, 40)]
            if isinstance(keywords, list)
            else []
        )
        return out
    return None


def normalize_draft_pages(raw_pages: Any, prefix: str, id_prefix: str) -> list[dict[str, Any]]:
    if not isinstance(raw_pages, list) or not raw_pages:
        raise CourseApiError("pages 必须是非空数组")
    pages: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    for pi, raw_page in enumerate(raw_pages[:24], start=1):
        if not isinstance(raw_page, dict):
            raise CourseApiError(f"第 {pi} 页格式不正确")
        title = clean_text(raw_page.get("title") or f"第 {pi} 页", 80) or f"第 {pi} 页"
        blocks_raw = raw_page.get("blocks")
        if not isinstance(blocks_raw, list) or not blocks_raw:
            raise CourseApiError(f"第 {pi} 页缺少非空 blocks")
        blocks: list[dict[str, Any]] = []
        for bi, raw_block in enumerate(blocks_raw[:40], start=1):
            if not isinstance(raw_block, dict):
                raise CourseApiError(f"第 {pi} 页第 {bi} 个块格式不正确")
            raw_id = clean_text(raw_block.get("id"), 80)
            if not raw_id or not re.match(r"^[A-Za-z0-9_-]{1,80}$", raw_id) or raw_id in seen_ids:
                raw_id = f"{prefix}-p{pi}-b{bi}"
            block = normalize_draft_block(raw_block, raw_id)
            if not block:
                raise CourseApiError(f"第 {pi} 页第 {bi} 个块类型或字段不合法：{raw_block.get('type')}")
            seen_ids.add(raw_id)
            blocks.append(block)
        if not blocks:
            raise CourseApiError(f"第 {pi} 页没有合法内容块")
        pages.append({
            "id": f"{id_prefix}pg-{prefix}-{pi}",
            "title": title,
            "layout": "flow",
            "blocks": blocks,
        })
    return pages


def extract_draft_marker(material: dict[str, Any]) -> tuple[dict[str, Any] | None, dict[str, Any] | None]:
    if not isinstance(material, dict) or str(material.get("kind")) != "page":
        return None, None
    raw = material.get("editor_json")
    if not isinstance(raw, str) or not raw.strip():
        return None, None
    try:
        doc = json.loads(raw)
    except json.JSONDecodeError:
        return None, None
    if not isinstance(doc, dict):
        return None, None
    marker = doc.get("aiDraft")
    if not isinstance(marker, dict) or marker.get("source") != DRAFT_SOURCE:
        return None, None
    return doc, marker


def draft_history(marker: dict[str, Any] | None) -> list[dict[str, Any]]:
    """历史快照按版本号升序保存；最多保留 MAX_DRAFT_HISTORY 个旧版本。"""
    raw = (marker or {}).get("history") if isinstance(marker, dict) else None
    if not isinstance(raw, list):
        return []
    by_version: dict[int, dict[str, Any]] = {}
    for item in raw:
        if not isinstance(item, dict) or not isinstance(item.get("pages"), list):
            continue
        ver = max(1, as_int(item.get("version"), 0))
        by_version[ver] = {
            "version": ver,
            "title": clip(item.get("title"), 80),
            "pages": item.get("pages") or [],
            "theme": item.get("theme") if isinstance(item.get("theme"), dict) else {},
            "teacher_pages": item.get("teacher_pages") if isinstance(item.get("teacher_pages"), list) else [],
            "created_at": str(item.get("created_at") or ""),
            "updated_at": str(item.get("updated_at") or ""),
        }
    return [by_version[k] for k in sorted(by_version)][-MAX_DRAFT_HISTORY:]


def draft_current_version(marker: dict[str, Any] | None) -> int:
    version = as_int((marker or {}).get("version"), 0)
    if version > 0:
        return version
    hist = draft_history(marker)
    return (hist[-1]["version"] if hist else 0) + 1


def make_draft_snapshot(doc: dict[str, Any], marker: dict[str, Any] | None, title: str, version: int) -> dict[str, Any]:
    teacher = doc.get("teacher") if isinstance(doc.get("teacher"), dict) else {}
    return {
        "version": max(1, as_int(version, 1)),
        "title": clip(title or "", 80),
        "pages": copy.deepcopy(doc.get("pages") if isinstance(doc.get("pages"), list) else []),
        "theme": copy.deepcopy(doc.get("theme") if isinstance(doc.get("theme"), dict) else {}),
        "teacher_pages": copy.deepcopy(teacher.get("pages") if isinstance(teacher.get("pages"), list) else []),
        "created_at": str((marker or {}).get("created_at") or ""),
        "updated_at": str((marker or {}).get("updated_at") or ""),
    }


def build_draft_document(
    pages: list[dict[str, Any]],
    theme: dict[str, Any],
    draft_id: str,
    created_at: str,
    teacher_pages: list[dict[str, Any]] | None = None,
    version: int = 1,
    history: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    now = datetime.datetime.now(datetime.timezone.utc).isoformat()
    doc: dict[str, Any] = {
        "v": 2,
        "theme": theme,
        "pages": pages,
        "aiDraft": {
            "source": DRAFT_SOURCE,
            "draft_id": draft_id,
            "status": "pending_confirm",
            "version": max(1, as_int(version, 1)),
            "history": list(history or [])[-MAX_DRAFT_HISTORY:],
            "created_at": created_at or now,
            "updated_at": now,
            "connector_version": SERVER_VERSION,
        },
    }
    if teacher_pages:
        doc["teacher"] = {"pages": teacher_pages}
    return doc


def _html_text(text: Any) -> str:
    return html_lib.escape(str(text or ""), quote=True).replace("\n", "<br>")


def render_draft_html(doc: dict[str, Any], title: str, mode: str) -> str:
    theme = doc.get("theme") if isinstance(doc.get("theme"), dict) else DEFAULT_DRAFT_THEME
    pages = doc.get("pages") if isinstance(doc.get("pages"), list) else []
    sections: list[str] = []
    for pi, page in enumerate(pages, start=1):
        if not isinstance(page, dict):
            continue
        blocks = page.get("blocks") if isinstance(page.get("blocks"), list) else []
        body: list[str] = []
        for block in blocks:
            if not isinstance(block, dict):
                continue
            typ = block.get("type")
            if typ == "title":
                body.append(f'<h2>{_html_text(block.get("text"))}</h2>')
            elif typ == "text":
                body.append(f'<p>{_html_text(block.get("text"))}</p>')
            elif typ == "note":
                if mode == "teacher":
                    body.append(f'<div class="note"><b>教师讲解：</b>{_html_text(block.get("text"))}</div>')
            elif typ == "image":
                src = html_lib.escape(str(block.get("src") or ""), quote=True)
                width = max(20, min(100, as_int(block.get("width"), 80)))
                body.append(f'<p><img src="{src}" alt="" style="width:{width}%;max-width:100%;border-radius:8px"></p>')
            elif typ == "code":
                fid = quote(str(block.get("fileId") or ""), safe="")
                src = html_lib.escape(f"/api/files/{fid}/raw?student_view=1", quote=True)
                h = max(120, min(1400, as_int(block.get("height"), 420)))
                name = html_lib.escape(str(block.get("name") or "互动课件"), quote=True)
                body.append(
                    f'<div class="interactive"><div class="tag">互动：{name}</div>'
                    f'<iframe src="{src}" style="width:100%;height:{h}px;border:0" sandbox="allow-scripts allow-forms allow-popups allow-modals allow-downloads" title="{name}"></iframe>'
                    f'<a href="{src}" target="_blank" rel="noopener">新窗口打开</a></div>'
                )
            elif typ in {"single", "multi", "fill", "qa"}:
                q = _html_text(block.get("q"))
                extra = ""
                if typ in {"single", "multi"}:
                    opts = block.get("options") if isinstance(block.get("options"), list) else []
                    answer = block.get("answer")
                    items = []
                    for oi, opt in enumerate(opts):
                        mark = ""
                        if mode == "teacher":
                            if typ == "single" and oi == answer:
                                mark = " ✔"
                            elif typ == "multi" and isinstance(answer, list) and oi in answer:
                                mark = " ✔"
                        items.append(f"<li>{_html_text(opt)}{mark}</li>")
                    extra = "<ul>" + "".join(items) + "</ul>"
                elif typ == "fill":
                    extra = '<div class="blank">________</div>' + (
                        f'<div class="ans">答案：{_html_text(block.get("answer"))}</div>' if mode == "teacher" else ""
                    )
                elif typ == "qa":
                    extra = "<textarea rows=\"3\" placeholder=\"写下你的回答…\"></textarea>" + (
                        f'<div class="ans">参考答案：{_html_text(block.get("answer"))}</div>' if mode == "teacher" else ""
                    )
                body.append(f'<div class="q"><b>{q}</b>{extra}</div>')
        sections.append(f'<section class="page"><div class="pno">{pi} / {len(pages)}</div><h1>{_html_text(page.get("title"))}</h1>{"".join(body)}</section>')
    return (
        '<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">'
        '<meta name="viewport" content="width=device-width, initial-scale=1">'
        f'<title>{html_lib.escape(title or "课件草稿", quote=True)}</title><style>'
        'body{margin:0;background:#f4f7f4;color:#1f2937;font-family:system-ui,"Microsoft YaHei",sans-serif;line-height:1.7}'
        '.wrap{max-width:960px;margin:0 auto;padding:24px}'
        f'.page{{background:{html_lib.escape(str(theme.get("bg") or "#ffffff"), quote=True)};border-radius:16px;padding:28px 32px;margin:0 0 20px;box-shadow:0 2px 10px rgba(15,81,50,.08)}}'
        '.pno{font-size:12px;color:#6b7c71;margin-bottom:6px}h1{font-size:24px;margin:0 0 16px;color:#0f5132}h2{font-size:22px;margin:18px 0 10px}'
        'p{margin:10px 0}.note{border-left:4px solid #e9c46a;background:#fff9e8;padding:10px 14px;border-radius:8px;margin:12px 0}'
        '.q{border:1px solid #dfe8e2;border-radius:10px;padding:12px 14px;margin:12px 0;background:#fff}'
        '.q ul{margin:8px 0 0;padding-left:22px}.blank{border-bottom:1px solid #8aa094;width:160px;margin:8px 0}'
        '.q textarea{width:100%;margin-top:8px;border:1px solid #cfdad3;border-radius:8px;padding:8px;font:inherit}.ans{margin-top:8px;color:#0f5132}'
        '.interactive{border:1px solid #dfe8e2;border-radius:10px;overflow:hidden;margin:12px 0}.tag{background:#eef6f0;padding:6px 10px;font-size:12px;color:#265f43}'
        '.interactive a{display:inline-block;padding:6px 10px;font-size:12px}'
        '</style></head><body><main class="wrap">' + "".join(sections) + '</main></body></html>'
    )


def resolve_lesson(api: CourseApi, course_id: str, args: dict[str, Any]) -> dict[str, Any]:
    lessons = [x for x in api.lessons(course_id) if isinstance(x, dict)]
    if not lessons:
        raise CourseApiError("该课程还没有课时，请先在教师端创建课时")
    lessons_sorted = sorted(lessons, key=lambda x: (as_int(x.get("sort_no"), 0), str(x.get("created_at") or "")))
    lesson_id = clean_text(args.get("lesson_id"), 80)
    if lesson_id:
        for lesson in lessons:
            if str(lesson.get("id")) == lesson_id:
                return lesson
        raise CourseApiError(f"找不到课时 lesson_id={lesson_id}")
    title = clean_text(args.get("lesson_title") or args.get("lesson"), 120)
    if title:
        exact = [x for x in lessons if str(x.get("title") or "").strip() == title]
        if len(exact) == 1:
            return exact[0]
        contains = [x for x in lessons if title in str(x.get("title") or "")]
        if len(contains) == 1:
            return contains[0]
        if len(contains) > 1:
            names = "；".join(f"{x.get('title')}（{x.get('id')}）" for x in contains[:6])
            raise CourseApiError(f"课时标题不唯一，请改用 lesson_id：{names}")
        names = "；".join(f"{i}. {x.get('title')}（{x.get('id')}）" for i, x in enumerate(lessons_sorted, 1))
        raise CourseApiError(f"找不到课时「{title}」。当前课时：{names}")
    if args.get("lesson_no") is not None:
        no = as_int(args.get("lesson_no"), 0)
        if 1 <= no <= len(lessons_sorted):
            return lessons_sorted[no - 1]
        raise CourseApiError(f"lesson_no 超出范围：当前共 {len(lessons_sorted)} 个课时")
    raise CourseApiError("必须指定 lesson_id、lesson_title 或 lesson_no")


def draft_preview_url(api: CourseApi, course_id: str, material_id: str) -> str:
    return (
        f"{api.base_url}/teacher?course_id={quote(course_id, safe='')}"
        f"&tab=lessons&open_material={quote(material_id, safe='')}"
    )


def draft_result(api: CourseApi, course_id: str, material: dict[str, Any], lesson_title: str, extra: dict[str, Any] | None = None) -> dict[str, Any]:
    doc, marker = extract_draft_marker(material)
    pages = doc.get("pages") if isinstance(doc, dict) and isinstance(doc.get("pages"), list) else []
    hist = draft_history(marker)
    result: dict[str, Any] = {
        "ok": True,
        "draft_id": (marker or {}).get("draft_id") or "",
        "material_id": str(material.get("id") or ""),
        "course_id": course_id,
        "lesson_id": str(material.get("lesson_id") or ""),
        "lesson_title": lesson_title,
        "title": str(material.get("title") or ""),
        "status": "pending_confirm",
        "visible": bool(material.get("visible", False)),
        "page_count": len(pages),
        "draft_version": draft_current_version(marker),
        "version_count": len(hist) + 1,
        "preview_url": draft_preview_url(api, course_id, str(material.get("id") or "")),
        "note": (
            "草稿已保存为隐藏材料，学生看不到，也没有覆盖任何已发布课件。"
            "请教师打开 preview_url 预览效果，确认后在课件编辑器点「保存并发布」才会公开。"
        ),
    }
    if extra:
        result.update(extra)
    return result


def list_drafts_in_course(api: CourseApi, course_id: str) -> list[dict[str, Any]]:
    lessons = {str(x.get("id")): str(x.get("title") or "") for x in api.lessons(course_id) if isinstance(x, dict)}
    drafts: list[dict[str, Any]] = []
    for material in api.materials(course_id):
        if not isinstance(material, dict) or material.get("visible", True):
            continue
        doc, marker = extract_draft_marker(material)
        if not marker:
            continue
        pages = doc.get("pages") if isinstance(doc, dict) and isinstance(doc.get("pages"), list) else []
        lid = str(material.get("lesson_id") or "")
        hist = draft_history(marker)
        drafts.append({
            "draft_id": str(marker.get("draft_id") or ""),
            "material_id": str(material.get("id") or ""),
            "course_id": course_id,
            "lesson_id": lid,
            "lesson_title": lessons.get(lid, ""),
            "title": str(material.get("title") or ""),
            "status": str(marker.get("status") or "pending_confirm"),
            "page_count": len(pages),
            "draft_version": draft_current_version(marker),
            "version_count": len(hist) + 1,
            "created_at": str(marker.get("created_at") or material.get("created_at") or ""),
            "updated_at": str(marker.get("updated_at") or ""),
            "preview_url": draft_preview_url(api, course_id, str(material.get("id") or "")),
        })
    return drafts


def find_pending_draft(api: CourseApi, course_id: str, material_id: str = "", draft_id: str = "") -> dict[str, Any] | None:
    for material in api.materials(course_id):
        if not isinstance(material, dict) or material.get("visible", True):
            continue
        doc, marker = extract_draft_marker(material)
        if not marker:
            continue
        if material_id and str(material.get("id")) == material_id:
            return material
        if draft_id and str(marker.get("draft_id")) == draft_id:
            return material
    return None


def tool_course_list(_args: dict[str, Any]) -> dict[str, Any]:
    api = get_course_api()
    courses = api.courses()
    items = []
    for course in courses[:80]:
        if not isinstance(course, dict):
            continue
        items.append(
            {
                "id": clip(course.get("id"), 80),
                "title": clip(course.get("title") or "未命名课程", 120),
                "summary": clip(course.get("summary") or "", 300),
                "visible": bool(course.get("visible", True)),
            }
        )
    return {"ok": True, "courses": items}


def tool_lesson_list(args: dict[str, Any]) -> dict[str, Any]:
    course_id = clip(args.get("course_id"), 80).strip()
    if not course_id:
        raise CourseApiError("缺少 course_id")
    api = get_course_api()
    lessons = api.lessons(course_id)
    items = []
    for lesson in lessons[:80]:
        if not isinstance(lesson, dict):
            continue
        items.append(
            {
                "id": clip(lesson.get("id"), 80),
                "title": clip(lesson.get("title") or "未命名课时", 120),
                "summary": clip(lesson.get("summary") or "", 300),
                "sort_no": as_int(lesson.get("sort_no"), 0),
            }
        )
    return {"ok": True, "course_id": course_id, "lessons": items}


def tool_deck_list(args: dict[str, Any]) -> dict[str, Any]:
    course_id = clip(args.get("course_id"), 80).strip()
    if not course_id:
        raise CourseApiError("缺少 course_id")
    api = get_course_api()
    materials = api.materials(course_id)
    items = []
    for material in materials[:100]:
        if not isinstance(material, dict) or str(material.get("kind")) != "page":
            continue
        try:
            doc = load_editor_json(material)
            student_pages = doc.get("pages") if isinstance(doc.get("pages"), list) else []
            teacher = doc.get("teacher")
            teacher_pages = teacher.get("pages") if isinstance(teacher, dict) else []
            items.append(
                {
                    "id": clip(material.get("id"), 80),
                    "title": clip(material.get("title") or "未命名课件", 120),
                    "lesson_id": clip(material.get("lesson_id") or "", 80),
                    "sort_no": as_int(material.get("sort_no"), 0),
                    "student_pages": len(student_pages),
                    "teacher_pages": len(teacher_pages) if isinstance(teacher_pages, list) else 0,
                    "deck_rev": deck_rev(material),
                }
            )
        except CourseApiError as exc:
            items.append(
                {
                    "id": clip(material.get("id"), 80),
                    "title": clip(material.get("title") or "未命名课件", 120),
                    "error": str(exc),
                }
            )
    return {"ok": True, "course_id": course_id, "materials": items}


def tool_deck_read(args: dict[str, Any]) -> dict[str, Any]:
    course_id = clip(args.get("course_id"), 80).strip()
    material_id = clip(args.get("material_id"), 80).strip()
    if not course_id or not material_id:
        raise CourseApiError("缺少 course_id 或 material_id")
    version = "teacher" if str(args.get("version") or "").lower() == "teacher" else "student"
    page_no = max(1, as_int(args.get("page"), 1))
    api = get_course_api()
    material = api.find_material(course_id, material_id)
    doc = load_editor_json(material)
    pages = version_pages(doc, version)
    if not pages:
        return {
            "ok": True,
            "course_id": course_id,
            "material_id": material_id,
            "title": clip(material.get("title"), 120),
            "version": version,
            "deck_rev": deck_rev(material),
            "page_count": 0,
            "outline": [],
            "page": None,
            "note": "这份课件的学生版/教师版还没有页面。",
        }
    if page_no > len(pages):
        raise CourseApiError(f"页码超出范围：当前 {version} 版共 {len(pages)} 页")
    page = pages[page_no - 1] if isinstance(pages[page_no - 1], dict) else {}
    student_pages = doc.get("pages") if isinstance(doc.get("pages"), list) else []
    teacher = doc.get("teacher")
    teacher_pages = teacher.get("pages") if isinstance(teacher, dict) else []
    blocks = page.get("blocks") if isinstance(page.get("blocks"), list) else []
    return {
        "ok": True,
        "course_id": course_id,
        "material_id": material_id,
        "title": clip(material.get("title"), 120),
        "version": version,
        "deck_rev": deck_rev(material),
        "versions": {
            "student": {"page_count": len(student_pages)},
            "teacher": {"page_count": len(teacher_pages) if isinstance(teacher_pages, list) else 0},
        },
        "page_count": len(pages),
        "outline": outline_of(pages),
        "page": {
            "index": page_no,
            "id": clip(page.get("id"), 80),
            "title": clip(page.get("title") or f"第 {page_no} 页", 80),
            "blocks": blocks[:30],
        },
        "theme": doc.get("theme") if isinstance(doc.get("theme"), dict) else {},
        "note": "补丁只能通过教师端导入应用；草稿请用 courseware_create_draft / courseware_update_draft，MCP 不直接发布课件。",
    }


def tool_deck_schema(_args: dict[str, Any]) -> dict[str, Any]:
    return {
        "ok": True,
        "document": {
            "format": "v2",
            "student_pages": "pages",
            "teacher_pages": "teacher.pages"
        },
        "patch": {
            "summary": "字符串，可选，最多 4000 字",
            "pages": "整页数组，最多 12 页；每页 {title, blocks}",
            "blocks": "当前页块数组，最多 30 块",
            "issues": "课件体检问题数组，最多 30 条",
        },
        "blocks": [
            {"type": "title", "fields": {"text": "标题，<=120 字"}},
            {"type": "text", "fields": {"text": "正文，<=5000 字"}},
            {"type": "note", "fields": {"text": "教师讲解，<=3000 字"}},
            {"type": "fill", "fields": {"q": "题干", "answer": "标准答案；多种写法用 | 或换行分隔"}},
            {"type": "qa", "fields": {"q": "题干", "answer": "参考答案", "keywords": ["评分关键词"]}},
            {"type": "single", "fields": {"q": "题干", "options": ["选项"], "answer": "正确选项下标，从 0 开始"}},
            {"type": "multi", "fields": {"q": "题干", "options": ["选项"], "answer": "正确选项下标数组"}},
        ],
        "targets": ["append_pages", "insert_blocks", "replace_page"],
    }


def tool_deck_propose_patch(args: dict[str, Any]) -> dict[str, Any]:
    course_id = clip(args.get("course_id"), 80).strip()
    material_id = clip(args.get("material_id"), 80).strip()
    if not course_id or not material_id:
        raise CourseApiError("缺少 course_id 或 material_id")
    version = "teacher" if str(args.get("version") or "").lower() == "teacher" else "student"
    target = str(args.get("target") or "").strip()
    if target not in {"append_pages", "insert_blocks", "replace_page"}:
        raise CourseApiError("target 必须是 append_pages / insert_blocks / replace_page")
    raw_patch = args.get("patch")
    normalized = normalize_patch(raw_patch)
    if not normalized:
        raise CourseApiError("补丁为空，或者没有合法的 pages/blocks/issues")
    if target == "append_pages" and not normalized.get("pages"):
        raise CourseApiError("append_pages 需要补丁里有 pages")
    if target in {"insert_blocks", "replace_page"} and not normalized.get("blocks"):
        raise CourseApiError(f"{target} 需要补丁里有 blocks")

    base_rev = clip(args.get("base_rev"), 80).strip()
    api = get_course_api()
    material = api.find_material(course_id, material_id)
    current_rev = deck_rev(material)
    if base_rev and base_rev != current_rev:
        raise CourseApiError(
            f"课件已经变化（当前 deck_rev={current_rev}），请重新 deck_read 后再生成补丁"
        )
    pages = version_pages(load_editor_json(material), version)
    return {
        "ok": True,
        "course_id": course_id,
        "material_id": material_id,
        "version": version,
        "target": target,
        "base_rev": current_rev,
        "page_count": len(pages),
        "summary": normalized.get("summary") or "MCP 生成的结构化补丁",
        "counts": {
            "pages": len(normalized.get("pages") or []),
            "blocks": len(normalized.get("blocks") or []),
            "issues": len(normalized.get("issues") or []),
        },
        "patch": normalized,
        "note": (
            "把整个返回 JSON 粘贴到教师端「AI 助手 → MCP 补丁」；"
            "解析后点追加为页/插入当前页/替换当前页，确认底部当前页效果后再保存。"
        ),
    }


def _apply_draft_content(
    api: CourseApi,
    material_id: str,
    title: str,
    lesson_id: str,
    pages_raw: Any,
    theme_raw: Any,
    draft_id: str,
    created_at: str,
    teacher_pages_raw: Any = None,
    include_lesson: bool = False,
    previous_material: dict[str, Any] | None = None,
) -> dict[str, Any]:
    prefix = re.sub(r"[^A-Za-z0-9]", "", draft_id)[:12] or "draft"
    pages = normalize_draft_pages(pages_raw, prefix, "")
    teacher_pages = None
    if teacher_pages_raw is not None:
        teacher_pages = normalize_draft_pages(teacher_pages_raw, prefix + "t", "t")
    version = 1
    history: list[dict[str, Any]] = []
    if isinstance(previous_material, dict):
        old_doc, old_marker = extract_draft_marker(previous_material)
        if old_doc and old_marker:
            history = draft_history(old_marker)
            current_version = draft_current_version(old_marker)
            history.append(make_draft_snapshot(
                old_doc, old_marker, str(previous_material.get("title") or ""), current_version))
            by_version = {h["version"]: h for h in history}
            history = [by_version[k] for k in sorted(by_version)][-MAX_DRAFT_HISTORY:]
            version = current_version + 1
            created_at = created_at or str(old_marker.get("created_at") or "")
    doc = build_draft_document(
        pages,
        normalize_draft_theme(theme_raw),
        draft_id,
        created_at,
        teacher_pages,
        version=version,
        history=history,
    )
    payload: dict[str, Any] = {
        "title": title,
        "content": render_draft_html(doc, title, "teacher"),
        "student_content": render_draft_html(doc, title, "student"),
        "editor_json": json.dumps(doc, ensure_ascii=False),
    }
    if include_lesson:
        payload["lesson_id"] = lesson_id
    api.update_material(material_id, payload)
    return doc


def tool_courseware_create_draft(args: dict[str, Any]) -> dict[str, Any]:
    api = get_course_api()
    course_id = clean_text(args.get("course_id"), 80)
    if not course_id:
        raise CourseApiError("缺少 course_id")
    title = clean_text(args.get("title"), 80)
    if not title:
        raise CourseApiError("缺少 title（课件标题）")
    lesson = resolve_lesson(api, course_id, args)
    lesson_id = str(lesson.get("id") or "")
    lesson_title = str(lesson.get("title") or "")
    draft_id = clean_text(args.get("draft_id"), 64)
    if draft_id and not re.match(r"^[A-Za-z0-9_-]{4,64}$", draft_id):
        raise CourseApiError("draft_id 只能包含字母、数字、下划线或短横线，长度 4~64")
    requested_draft_id = bool(draft_id)
    if not draft_id:
        draft_id = "draft-" + uuid.uuid4().hex[:12]
    # 同一个 draft_id 重试时复用未发布草稿，避免重复创建。
    existing = find_pending_draft(api, course_id, draft_id=draft_id) if requested_draft_id else None
    if existing:
        material_id = str(existing.get("id") or "")
        _doc, marker = extract_draft_marker(existing)
        created_at = str((marker or {}).get("created_at") or "")
        _apply_draft_content(
            api,
            material_id,
            title,
            lesson_id,
            args.get("pages"),
            args.get("theme"),
            draft_id,
            created_at,
            args.get("teacher_pages"),
            include_lesson=True,
            previous_material=existing,
        )
        material = api.find_material(course_id, material_id)
        if material.get("visible", True) or not extract_draft_marker(material)[1]:
            raise CourseApiError("草稿更新后状态异常：应保持隐藏待确认")
        return draft_result(api, course_id, material, lesson_title, {"reused_existing": True})

    # 先创建空占位页并立即隐藏，再把完整内容写入隐藏草稿，避免生成中的内容短暂对学生可见。
    placeholder_doc = json.dumps({"v": 2, "theme": DEFAULT_DRAFT_THEME, "pages": []}, ensure_ascii=False)
    created = api.create_page(course_id, {
        "lesson_id": lesson_id,
        "title": "AI 课件草稿（生成中）",
        "content": "",
        "student_content": "",
        "editor_json": placeholder_doc,
    })
    material_id = str(created.get("id") or "")
    if not material_id:
        raise CourseApiError("课程服务没有返回新草稿 material_id")
    try:
        api.set_material_visible(material_id, False)
        _apply_draft_content(
            api,
            material_id,
            title,
            lesson_id,
            args.get("pages"),
            args.get("theme"),
            draft_id,
            "",
            args.get("teacher_pages"),
            include_lesson=False,
        )
        material = api.find_material(course_id, material_id)
        if material.get("visible", True):
            raise CourseApiError("草稿未能保持隐藏，已回滚")
        if not extract_draft_marker(material)[1]:
            raise CourseApiError("草稿标记写入失败，已回滚")
    except Exception:
        try:
            api.delete_material(material_id)
        except Exception as cleanup_exc:
            log(f"回滚草稿 material={material_id} 失败：{cleanup_exc}")
        raise
    return draft_result(api, course_id, material, lesson_title, {"reused_existing": False})


def tool_courseware_update_draft(args: dict[str, Any]) -> dict[str, Any]:
    api = get_course_api()
    course_id = clean_text(args.get("course_id"), 80)
    if not course_id:
        raise CourseApiError("缺少 course_id")
    material_id = clean_text(args.get("material_id"), 80)
    draft_id = clean_text(args.get("draft_id"), 64)
    if not material_id and not draft_id:
        raise CourseApiError("缺少 material_id 或 draft_id")
    material = find_pending_draft(api, course_id, material_id=material_id, draft_id=draft_id)
    if not material:
        if material_id:
            try:
                current = api.find_material(course_id, material_id)
                if current.get("visible", True) or not extract_draft_marker(current)[1]:
                    raise CourseApiError("只能修改本地连接器创建的未发布草稿；已发布或普通课件不能由连接器覆盖")
            except CourseApiError as exc:
                if "只能修改" in str(exc):
                    raise
        raise CourseApiError("找不到待确认的 AI 草稿（可能已发布或被删除）")
    _doc, marker = extract_draft_marker(material)
    assert marker is not None
    real_draft_id = str(marker.get("draft_id") or draft_id or "draft")
    material_id = str(material.get("id") or "")
    existing_lesson_id = str(material.get("lesson_id") or "")
    lesson_title = ""
    if any(args.get(k) not in (None, "") for k in ("lesson_id", "lesson_title", "lesson", "lesson_no")):
        lesson = resolve_lesson(api, course_id, args)
        lesson_id = str(lesson.get("id") or "")
        lesson_title = str(lesson.get("title") or "")
        include_lesson = lesson_id != existing_lesson_id
    else:
        lesson_id = existing_lesson_id
        include_lesson = False
    title = clean_text(args.get("title"), 80) or str(material.get("title") or "")
    if not title:
        raise CourseApiError("课件标题不能为空")
    if not isinstance(args.get("pages"), list) or not args.get("pages"):
        raise CourseApiError("update_draft 需要传入新的非空 pages")
    _apply_draft_content(
        api,
        material_id,
        title,
        lesson_id,
        args.get("pages"),
        args.get("theme"),
        real_draft_id,
        str(marker.get("created_at") or ""),
        args.get("teacher_pages"),
        include_lesson=include_lesson,
        previous_material=material,
    )
    updated = api.find_material(course_id, material_id)
    if updated.get("visible", True):
        raise CourseApiError("草稿意外变为可见，请立即在教师端检查")
    if not lesson_title:
        lessons = {str(x.get("id")): str(x.get("title") or "") for x in api.lessons(course_id) if isinstance(x, dict)}
        lesson_title = lessons.get(str(updated.get("lesson_id") or ""), "")
    return draft_result(api, course_id, updated, lesson_title)


def _draft_block_label(block: Any) -> str:
    if not isinstance(block, dict):
        return ""
    typ = str(block.get("type") or "")
    if typ in {"title", "text", "note"}:
        return f"{typ}: {clip(block.get('text'), 160)}"
    if typ == "image":
        return f"image: {clip(block.get('src'), 120)}"
    if typ == "code":
        return f"code: {clip(block.get('name') or '互动课件', 60)} ({clip(block.get('fileId'), 40)})"
    if typ in {"single", "multi", "fill", "qa"}:
        return f"{typ}: {clip(block.get('q'), 160)}"
    return clip(json.dumps(block, ensure_ascii=False, sort_keys=True), 160)


def _draft_diff_pages(from_pages: list[Any], to_pages: list[Any], limit: int = 80) -> dict[str, Any]:
    changes: list[str] = []
    counts = {"pages_added": 0, "pages_removed": 0, "titles_changed": 0,
              "blocks_added": 0, "blocks_removed": 0, "blocks_changed": 0}
    total = 0
    for idx in range(max(len(from_pages), len(to_pages))):
        page_no = idx + 1
        a = from_pages[idx] if idx < len(from_pages) and isinstance(from_pages[idx], dict) else None
        b = to_pages[idx] if idx < len(to_pages) and isinstance(to_pages[idx], dict) else None
        if a is None and b is not None:
            counts["pages_added"] += 1
            total += 1
            if len(changes) < limit:
                changes.append(f"新增第 {page_no} 页「{clip(b.get('title') or '未命名', 80)}」")
            continue
        if b is None and a is not None:
            counts["pages_removed"] += 1
            total += 1
            if len(changes) < limit:
                changes.append(f"删除第 {page_no} 页「{clip(a.get('title') or '未命名', 80)}」")
            continue
        if a is None or b is None:
            continue
        ta, tb = str(a.get("title") or ""), str(b.get("title") or "")
        if ta != tb:
            counts["titles_changed"] += 1
            total += 1
            if len(changes) < limit:
                changes.append(f"第 {page_no} 页标题：「{clip(ta, 60)}」→「{clip(tb, 60)}」")
        ba = a.get("blocks") if isinstance(a.get("blocks"), list) else []
        bb = b.get("blocks") if isinstance(b.get("blocks"), list) else []
        for bidx in range(max(len(ba), len(bb))):
            x = ba[bidx] if bidx < len(ba) else None
            y = bb[bidx] if bidx < len(bb) else None
            if x is None and y is not None:
                counts["blocks_added"] += 1
                total += 1
                if len(changes) < limit:
                    changes.append(f"第 {page_no} 页新增块：{_draft_block_label(y)}")
            elif y is None and x is not None:
                counts["blocks_removed"] += 1
                total += 1
                if len(changes) < limit:
                    changes.append(f"第 {page_no} 页删除块：{_draft_block_label(x)}")
            else:
                sa = json.dumps(x, ensure_ascii=False, sort_keys=True)
                sb = json.dumps(y, ensure_ascii=False, sort_keys=True)
                if sa != sb:
                    counts["blocks_changed"] += 1
                    total += 1
                    if len(changes) < limit:
                        changes.append(
                            f"第 {page_no} 页修改块：{_draft_block_label(x)} → {_draft_block_label(y)}")
    return {"counts": counts, "changes": changes, "change_count": total, "truncated": total > len(changes)}


def tool_courseware_draft_versions(args: dict[str, Any]) -> dict[str, Any]:
    """查看 AI 草稿版本、比较两版差异，或回滚到历史版本（仍保持隐藏待确认）。"""
    api = get_course_api()
    course_id = clean_text(args.get("course_id"), 80)
    if not course_id:
        raise CourseApiError("缺少 course_id")
    material_id = clean_text(args.get("material_id"), 80)
    draft_id = clean_text(args.get("draft_id"), 64)
    if not material_id and not draft_id:
        raise CourseApiError("缺少 material_id 或 draft_id")
    material = find_pending_draft(api, course_id, material_id=material_id, draft_id=draft_id)
    if not material:
        raise CourseApiError("找不到待确认的 AI 草稿（可能已发布或被删除）；已发布课件不能由连接器回滚")
    doc, marker = extract_draft_marker(material)
    if not doc or not marker:
        raise CourseApiError("草稿缺少 aiDraft 标记，无法读取版本历史")
    mid = str(material.get("id") or "")
    title = str(material.get("title") or "")
    cur_ver = draft_current_version(marker)
    hist = draft_history(marker)
    cur_snap = make_draft_snapshot(doc, marker, title, cur_ver)
    lookup: dict[int, dict[str, Any]] = {int(h["version"]): h for h in hist}
    lookup[cur_ver] = cur_snap
    action = str(args.get("action") or "list").strip().lower()

    if action == "list":
        versions = [{
            "version": cur_ver,
            "current": True,
            "title": title,
            "page_count": len(cur_snap["pages"]),
            "updated_at": str(marker.get("updated_at") or ""),
            "created_at": str(marker.get("created_at") or ""),
        }]
        for h in sorted(hist, key=lambda x: int(x["version"]), reverse=True):
            versions.append({
                "version": int(h["version"]),
                "current": False,
                "title": str(h.get("title") or ""),
                "page_count": len(h.get("pages") or []),
                "updated_at": str(h.get("updated_at") or ""),
                "created_at": str(h.get("created_at") or ""),
            })
        return {
            "ok": True,
            "course_id": course_id,
            "material_id": mid,
            "draft_id": str(marker.get("draft_id") or ""),
            "draft_version": cur_ver,
            "current_version": cur_ver,
            "total_versions": len(versions),
            "versions": versions,
            "note": "当前版本是待确认草稿；历史版本最多保留 5 个，发布后历史随 aiDraft 标记一起清理。",
        }

    if action == "diff":
        raw_from, raw_to = args.get("from_version"), args.get("to_version")
        from_v = as_int(raw_from, 0) if raw_from is not None else max(1, cur_ver - 1)
        to_v = as_int(raw_to, 0) if raw_to is not None else cur_ver
        if from_v not in lookup or to_v not in lookup:
            known = "、".join(f"v{k}" for k in sorted(lookup))
            raise CourseApiError(f"版本不存在；可用版本：{known}（当前 v{cur_ver}）")
        diff = _draft_diff_pages(lookup[from_v]["pages"], lookup[to_v]["pages"])
        c = dict(diff["counts"])
        from_title, to_title = str(lookup[from_v]["title"] or ""), str(lookup[to_v]["title"] or "")
        title_changed = bool(from_title and to_title and from_title != to_title)
        changes = list(diff["changes"])
        if title_changed:
            changes.insert(0, f"课件标题：「{clip(from_title, 80)}」→「{clip(to_title, 80)}」")
        c["courseware_title_changed"] = 1 if title_changed else 0
        change_count = diff["change_count"] + (1 if title_changed else 0)
        summary = (
            f"v{from_v} → v{to_v}：新增 {c['pages_added']} 页、删除 {c['pages_removed']} 页、"
            f"页标题改动 {c['titles_changed']} 处、课件标题{'改动' if title_changed else '未变'}；"
            f"块新增 {c['blocks_added']}、删除 {c['blocks_removed']}、修改 {c['blocks_changed']}"
        )
        return {
            "ok": True,
            "course_id": course_id,
            "material_id": mid,
            "draft_id": str(marker.get("draft_id") or ""),
            "from": {"version": from_v, "title": from_title,
                     "page_count": len(lookup[from_v]["pages"])},
            "to": {"version": to_v, "title": to_title,
                   "page_count": len(lookup[to_v]["pages"])},
            "summary": summary,
            "counts": c,
            "change_count": change_count,
            "changes": changes[:80],
            "truncated": change_count > len(changes[:80]),
        }

    if action == "rollback":
        raw_target = args.get("version") if args.get("version") is not None else args.get("to_version")
        target = as_int(raw_target, 0)
        if target <= 0:
            raise CourseApiError("rollback 需要提供 version（要回滚到的版本号）")
        if target not in lookup:
            known = "、".join(f"v{k}" for k in sorted(lookup))
            raise CourseApiError(f"目标版本 v{target} 不存在；可用版本：{known}")
        if target == cur_ver:
            return {"ok": True, "course_id": course_id, "material_id": mid,
                    "draft_version": cur_ver, "rolled_back": False, "note": f"当前已经是 v{cur_ver}，无需回滚"}
        target_snap = lookup[target]
        new_history = list(hist)
        new_history.append(cur_snap)
        by_version = {int(h["version"]): h for h in new_history}
        new_history = [by_version[k] for k in sorted(by_version)][-MAX_DRAFT_HISTORY:]
        new_version = cur_ver + 1
        now = datetime.datetime.now(datetime.timezone.utc).isoformat()
        new_doc = copy.deepcopy(doc)
        new_doc["pages"] = copy.deepcopy(target_snap.get("pages") or [])
        if target_snap.get("theme"):
            new_doc["theme"] = normalize_draft_theme(target_snap.get("theme"))
        if target_snap.get("teacher_pages"):
            new_doc["teacher"] = {"pages": copy.deepcopy(target_snap.get("teacher_pages"))}
        else:
            new_doc.pop("teacher", None)
        new_marker = {
            "source": DRAFT_SOURCE,
            "draft_id": str(marker.get("draft_id") or ""),
            "status": "pending_confirm",
            "version": new_version,
            "history": new_history,
            "created_at": str(marker.get("created_at") or now),
            "updated_at": now,
            "connector_version": SERVER_VERSION,
            "rolled_back_to": target,
        }
        new_doc["aiDraft"] = new_marker
        new_title = str(target_snap.get("title") or title or "").strip() or title
        payload = {
            "title": new_title,
            "content": render_draft_html(new_doc, new_title, "teacher"),
            "student_content": render_draft_html(new_doc, new_title, "student"),
            "editor_json": json.dumps(new_doc, ensure_ascii=False),
        }
        api.update_material(mid, payload)
        updated = api.find_material(course_id, mid)
        if updated.get("visible", True) or not extract_draft_marker(updated)[1]:
            raise CourseApiError("回滚后草稿状态异常，请立即在教师端检查")
        lessons = {str(x.get("id")): str(x.get("title") or "") for x in api.lessons(course_id) if isinstance(x, dict)}
        lesson_title = lessons.get(str(updated.get("lesson_id") or ""), "")
        return draft_result(api, course_id, updated, lesson_title, {
            "rolled_back": True,
            "rolled_back_to": target,
            "previous_version": cur_ver,
            "note": (
                f"草稿已回滚到 v{target} 的内容，保存为新的 v{new_version}（旧的 v{cur_ver} 也保留在历史里，可再次回滚）。"
                "草稿仍然是隐藏待确认状态，教师预览确认后手动点「保存并发布」才会公开。"
            ),
        })

    raise CourseApiError("action 只支持 list / diff / rollback")


def tool_courseware_list_drafts(args: dict[str, Any]) -> dict[str, Any]:
    api = get_course_api()
    course_id = clean_text(args.get("course_id"), 80)
    course_ids: list[str] = []
    if course_id:
        course_ids = [course_id]
    else:
        course_ids = [str(c.get("id") or "") for c in api.courses()[:20] if isinstance(c, dict) and c.get("id")]
    drafts: list[dict[str, Any]] = []
    for cid in course_ids:
        try:
            drafts.extend(list_drafts_in_course(api, cid))
        except CourseApiError as exc:
            if course_id:
                raise
            log(f"读取课程 {cid} 草稿失败：{exc}")
    return {"ok": True, "course_id": course_id, "total": len(drafts), "drafts": drafts}


def tool_courseware_delete_draft(args: dict[str, Any]) -> dict[str, Any]:
    api = get_course_api()
    course_id = clean_text(args.get("course_id"), 80)
    if not course_id:
        raise CourseApiError("缺少 course_id")
    material_id = clean_text(args.get("material_id"), 80)
    draft_id = clean_text(args.get("draft_id"), 64)
    if not material_id and not draft_id:
        raise CourseApiError("缺少 material_id 或 draft_id")
    material = find_pending_draft(api, course_id, material_id=material_id, draft_id=draft_id)
    if not material:
        raise CourseApiError("找不到待确认的 AI 草稿（已发布或不存在，不能通过连接器删除）")
    mid = str(material.get("id") or "")
    api.delete_material(mid)
    return {"ok": True, "material_id": mid, "deleted": True, "note": "已删除未发布的 AI 草稿；不会影响已发布课件或课件文件实体。"}


def tool_courseware_upload_asset(args: dict[str, Any]) -> dict[str, Any]:
    api = get_course_api()
    course_id = clean_text(args.get("course_id"), 80)
    if not course_id:
        raise CourseApiError("缺少 course_id")
    filename = clean_text(args.get("filename"), 160)
    if not filename:
        raise CourseApiError("缺少 filename")
    suffix = Path(filename).suffix.lower()
    if suffix not in ALLOWED_ASSET_SUFFIXES:
        raise CourseApiError("只允许上传 " + " / ".join(sorted(ALLOWED_ASSET_SUFFIXES)) + " 素材")
    b64 = args.get("data_base64")
    text = args.get("content")
    if isinstance(b64, str) and b64.strip():
        try:
            content = base64.b64decode(b64.strip())
        except Exception as exc:
            raise CourseApiError(f"data_base64 不是合法 base64：{exc}") from exc
    elif isinstance(text, str) and text.strip():
        content = text.encode("utf-8")
    else:
        raise CourseApiError("缺少素材内容：请传 content（文本/HTML/SVG）或 data_base64（图片等二进制）")
    if not content:
        raise CourseApiError("素材内容为空")
    if len(content) > MAX_ASSET_BYTES:
        raise CourseApiError("素材超过 30MB 上限")
    mime = clean_text(args.get("mime"), 100) or (mimetypes.guess_type(filename)[0] or "application/octet-stream")
    uploaded = api.upload_file(course_id, filename, content, mime)
    file_id = str(uploaded.get("id") or "")
    if not file_id:
        raise CourseApiError("上传接口没有返回 file_id")
    src = f"/api/files/{file_id}/raw"
    result: dict[str, Any] = {
        "ok": True,
        "course_id": course_id,
        "file_id": file_id,
        "name": str(uploaded.get("name") or filename),
        "kind": str(uploaded.get("kind") or ""),
        "size": int(uploaded.get("size") or len(content)),
        "src": src,
        "note": "文件只作为素材保存和分发，服务器不会执行上传的 HTML/脚本；互动 HTML 由学生端 iframe 沙箱加载。",
    }
    if suffix in {".html", ".htm"}:
        result["html_block"] = {"type": "code", "fileId": file_id, "name": filename, "height": 420}
    if suffix in {".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg"}:
        result["image_block"] = {"type": "image", "src": src, "width": 80}
    return result


def tool_courseware_schema(_args: dict[str, Any]) -> dict[str, Any]:
    return {
        "ok": True,
        "version": SERVER_VERSION,
        "workflow": [
            "1. 先用 course_list → lesson_list 确认目标课程 course_id 和课时 lesson_id/lesson_title/lesson_no。",
            "2. 需要图片或互动 HTML 时，先调用 courseware_upload_asset 上传，拿到 src / file_id。",
            "3. 调用 courseware_create_draft：标题 + 目标课时 + pages（含文本/图片/互动/题目）生成隐藏草稿，返回 preview_url。",
            "4. 修改草稿用 courseware_update_draft（只允许改未发布且由本连接器创建的草稿），每次修改会自动保留上一版；不要自动发布。",
            "5. 需要看历史、比较修改前后差异或回滚时用 courseware_draft_versions（action=list/diff/rollback）。",
            "6. 把 preview_url 交给教师；教师预览后点击「保存并发布」，平台才把草稿公开给学生。",
        ],
        "draft_policy": {
            "hidden_until_teacher_confirms": True,
            "never_overwrites_published_courseware": True,
            "no_publish_tool": True,
            "preview_url_format": "<平台地址>/teacher?course_id=<课程>&tab=lessons&open_material=<草稿材料>",
        },
        "page": {
            "title": "页面标题，<=80 字",
            "blocks": "内容块数组，1~40 个；页面按流式从上到下排列",
        },
        "blocks": [
            {"type": "title", "fields": {"text": "标题，<=120 字"}},
            {"type": "text", "fields": {"text": "正文，<=5000 字，支持换行"}},
            {"type": "note", "fields": {"text": "教师讲解，仅教师版/全屏显示"}},
            {"type": "image", "fields": {"src": "courseware_upload_asset 返回的 src，或 https 图片地址", "width": "20~100，可选"}},
            {"type": "code", "fields": {"fileId": "courseware_upload_asset 返回的 file_id", "name": "互动名称", "height": "120~1400，可选"}},
            {"type": "single", "fields": {"q": "题干", "options": ["选项"], "answer": "正确选项下标（从 0 开始）"}},
            {"type": "multi", "fields": {"q": "题干", "options": ["选项"], "answer": [0, 2]}},
            {"type": "fill", "fields": {"q": "题干", "answer": "标准答案；多种写法可用 | 分隔"}},
            {"type": "qa", "fields": {"q": "题干", "answer": "参考答案", "keywords": ["关键词"]}},
        ],
        "draft_tools": {
            "courseware_create_draft": ["course_id", "title", "lesson_id|lesson_title|lesson_no", "pages", "theme?", "teacher_pages?", "draft_id?"],
            "courseware_update_draft": ["course_id", "material_id|draft_id", "pages", "title?", "lesson_id|lesson_title|lesson_no?", "theme?", "teacher_pages?"],
            "courseware_draft_versions": ["course_id", "material_id|draft_id", "action=list|diff|rollback", "from_version?", "to_version?", "version?"],
            "courseware_list_drafts": ["course_id?"],
            "courseware_delete_draft": ["course_id", "material_id|draft_id"],
            "courseware_upload_asset": ["course_id", "filename", "content|data_base64", "mime?"],
        },
        "safety": (
            "服务器只保管和分发上传素材，不执行上传的 HTML/脚本；互动 HTML 通过学生端 iframe 沙箱运行。"
            "连接器不提供发布工具，也不能覆盖已发布课件。"
        ),
    }


TOOLS: list[dict[str, Any]] = [
    {
        "name": "course_list",
        "description": "列出当前教师账号下的课程。MCP 只读，不修改课程。",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
    },
    {
        "name": "lesson_list",
        "description": "列出某门课程的课时。",
        "inputSchema": {
            "type": "object",
            "properties": {"course_id": {"type": "string", "description": "课程 id"}},
            "required": ["course_id"],
            "additionalProperties": False,
        },
    },
    {
        "name": "deck_list",
        "description": "列出某门课程下的可视化课件，并返回页数和 deck_rev。",
        "inputSchema": {
            "type": "object",
            "properties": {"course_id": {"type": "string", "description": "课程 id"}},
            "required": ["course_id"],
            "additionalProperties": False,
        },
    },
    {
        "name": "deck_read",
        "description": "读取一份课件的学生版或教师版：页大纲、当前页完整块、主题和 deck_rev。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "course_id": {"type": "string"},
                "material_id": {"type": "string"},
                "version": {"type": "string", "enum": ["student", "teacher"], "default": "student"},
                "page": {"type": "integer", "minimum": 1, "default": 1},
            },
            "required": ["course_id", "material_id"],
            "additionalProperties": False,
        },
    },
    {
        "name": "deck_schema",
        "description": "返回课件补丁的 JSON 结构、支持的块类型和 target 取值。",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
    },
    {
        "name": "deck_propose_patch",
        "description": "校验并返回一份结构化课件补丁；不会写库。教师端导入后再预览和保存。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "course_id": {"type": "string"},
                "material_id": {"type": "string"},
                "version": {"type": "string", "enum": ["student", "teacher"], "default": "student"},
                "target": {
                    "type": "string",
                    "enum": ["append_pages", "insert_blocks", "replace_page"],
                },
                "base_rev": {"type": "string", "description": "deck_read 返回的 deck_rev，可选但建议传"},
                "patch": {"type": "object", "description": "结构化补丁：pages / blocks / issues"},
            },
            "required": ["course_id", "material_id", "target", "patch"],
            "additionalProperties": False,
        },
    },
    {
        "name": "courseware_schema",
        "description": "返回制作整课 AI 草稿的完整结构：支持块类型（含图片、互动 HTML、题目）和草稿工作流。",
        "inputSchema": {"type": "object", "properties": {}, "additionalProperties": False},
    },
    {
        "name": "courseware_create_draft",
        "description": "在指定课时创建一份隐藏的 AI 课件草稿并返回平台预览链接；不覆盖已发布课件、不自动发布。教师预览确认后在平台手动「保存并发布」。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "course_id": {"type": "string", "description": "课程 id"},
                "lesson_id": {"type": "string", "description": "目标课时 id（与 lesson_title/lesson_no 三选一）"},
                "lesson_title": {"type": "string", "description": "目标课时标题，如「第7课 ...」"},
                "lesson_no": {"type": "integer", "minimum": 1, "description": "第几个课时，从 1 开始"},
                "title": {"type": "string", "description": "课件标题（1~80 字）"},
                "pages": {
                    "type": "array",
                    "description": "页面数组；每页 {title, blocks}，最多 24 页",
                    "items": {"type": "object"},
                },
                "theme": {"type": "object", "description": "可选主题：font/size/color/bg/accent"},
                "teacher_pages": {"type": "array", "description": "可选教师版页面；不传则由平台在首次保存时按学生版生成", "items": {"type": "object"}},
                "draft_id": {"type": "string", "description": "可选幂等 id；同一个 draft_id 重试会更新同一份未发布草稿"},
            },
            "required": ["course_id", "title", "pages"],
            "additionalProperties": False,
        },
    },
    {
        "name": "courseware_update_draft",
        "description": "修改本地连接器创建的未发布 AI 草稿（仍保持隐藏）；不能修改已发布课件。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "course_id": {"type": "string"},
                "material_id": {"type": "string"},
                "draft_id": {"type": "string"},
                "lesson_id": {"type": "string"},
                "lesson_title": {"type": "string"},
                "lesson_no": {"type": "integer", "minimum": 1},
                "title": {"type": "string"},
                "pages": {"type": "array", "items": {"type": "object"}},
                "theme": {"type": "object"},
                "teacher_pages": {"type": "array", "items": {"type": "object"}},
            },
            "required": ["course_id", "pages"],
            "additionalProperties": False,
        },
    },
    {
        "name": "courseware_draft_versions",
        "description": "查看 AI 草稿的版本历史、比较两版差异或回滚到历史版本（仍为隐藏待确认草稿，教师预览后手动发布）。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "course_id": {"type": "string"},
                "material_id": {"type": "string"},
                "draft_id": {"type": "string"},
                "action": {"type": "string", "enum": ["list", "diff", "rollback"], "default": "list"},
                "from_version": {"type": "integer", "minimum": 1, "description": "diff 的起始版本，默认当前版的前一版"},
                "to_version": {"type": "integer", "minimum": 1, "description": "diff 的目标版本，默认当前版"},
                "version": {"type": "integer", "minimum": 1, "description": "rollback 要回滚到的版本号"},
            },
            "required": ["course_id"],
            "additionalProperties": False,
        },
    },
    {
        "name": "courseware_list_drafts",
        "description": "列出尚未发布的 AI 课件草稿（隐藏材料）、当前版本和平台预览链接。",
        "inputSchema": {
            "type": "object",
            "properties": {"course_id": {"type": "string", "description": "可选；不传则列出最近课程"}},
            "additionalProperties": False,
        },
    },
    {
        "name": "courseware_delete_draft",
        "description": "删除未发布的 AI 草稿；已发布课件不能删除。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "course_id": {"type": "string"},
                "material_id": {"type": "string"},
                "draft_id": {"type": "string"},
            },
            "required": ["course_id"],
            "additionalProperties": False,
        },
    },
    {
        "name": "courseware_upload_asset",
        "description": "上传课件素材（图片或互动 HTML）到平台文件库，返回 file_id/src，供草稿块的 image/code 使用。服务器只保管和分发，不执行上传文件。",
        "inputSchema": {
            "type": "object",
            "properties": {
                "course_id": {"type": "string"},
                "filename": {"type": "string", "description": "文件名，支持 png/jpg/jpeg/webp/gif/svg/html/htm"},
                "content": {"type": "string", "description": "文本内容（HTML/SVG 源码），与 data_base64 二选一"},
                "data_base64": {"type": "string", "description": "二进制 base64（图片等），与 content 二选一"},
                "mime": {"type": "string", "description": "可选 MIME 类型"},
            },
            "required": ["course_id", "filename"],
            "additionalProperties": False,
        },
    },
]

HANDLERS = {
    "course_list": tool_course_list,
    "lesson_list": tool_lesson_list,
    "deck_list": tool_deck_list,
    "deck_read": tool_deck_read,
    "deck_schema": tool_deck_schema,
    "deck_propose_patch": tool_deck_propose_patch,
    "courseware_schema": tool_courseware_schema,
    "courseware_create_draft": tool_courseware_create_draft,
    "courseware_update_draft": tool_courseware_update_draft,
    "courseware_draft_versions": tool_courseware_draft_versions,
    "courseware_list_drafts": tool_courseware_list_drafts,
    "courseware_delete_draft": tool_courseware_delete_draft,
    "courseware_upload_asset": tool_courseware_upload_asset,
}

_API: CourseApi | None = None


def get_course_api() -> CourseApi:
    """整个 MCP 进程只保留一个客户端，避免每次工具调用都重新登录。"""
    global _API
    if _API is None:
        _API = CourseApi()
    return _API


def send(payload: dict[str, Any]) -> None:
    data = json.dumps(payload, ensure_ascii=False).encode("utf-8")
    sys.stdout.buffer.write(data + b"\n")
    sys.stdout.buffer.flush()


def send_result(request_id: Any, result: Any) -> None:
    send({"jsonrpc": "2.0", "id": request_id, "result": result})


def send_error(request_id: Any, code: int, message: str) -> None:
    send({"jsonrpc": "2.0", "id": request_id, "error": {"code": code, "message": message}})


def handle_tools_call(request_id: Any, params: dict[str, Any]) -> None:
    name = str(params.get("name") or "")
    args = params.get("arguments")
    if not isinstance(args, dict):
        args = {}
    handler = HANDLERS.get(name)
    if not handler:
        send_error(request_id, -32602, f"未知工具：{name}")
        return
    try:
        payload = handler(args)
        text = json.dumps(payload, ensure_ascii=False, indent=2)
        if len(text) > MAX_TOOL_TEXT:
            text = text[:MAX_TOOL_TEXT] + "\n……（结果已截断）"
        send_result(
            request_id,
            {"content": [{"type": "text", "text": text}], "isError": False},
        )
    except Exception as exc:  # 工具错误要作为 isError 回给 Agent，而不是让进程退出
        log(f"工具 {name} 失败：{exc}")
        send_result(
            request_id,
            {
                "content": [{"type": "text", "text": f"{type(exc).__name__}: {exc}"}],
                "isError": True,
            },
        )


def handle(message: Any) -> None:
    if not isinstance(message, dict):
        send_error(None, -32600, "Invalid Request")
        return
    request_id = message.get("id")
    method = str(message.get("method") or "")
    params = message.get("params") if isinstance(message.get("params"), dict) else {}

    if method == "initialize":
        requested = str(params.get("protocolVersion") or "")
        version = requested if requested in {"2024-11-05", "2025-03-26", "2025-06-18"} else PROTOCOL_VERSION
        send_result(
            request_id,
            {
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": False}},
                "serverInfo": {"name": SERVER_NAME, "version": SERVER_VERSION},
            },
        )
        return
    if method == "notifications/initialized":
        return
    if method == "ping":
        send_result(request_id, {})
        return
    if method == "tools/list":
        send_result(request_id, {"tools": TOOLS})
        return
    if method == "tools/call":
        handle_tools_call(request_id, params)
        return
    if method.startswith("notifications/"):
        return
    send_error(request_id, -32601, f"Method not found: {method}")


def main() -> None:
    log(f"{SERVER_NAME} 已启动（stdio）")
    for raw in sys.stdin.buffer:
        line = raw.decode("utf-8", "replace").strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            send_error(None, -32700, "Parse error")
            continue
        if isinstance(message, list):
            for item in message:
                handle(item)
        else:
            handle(message)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
