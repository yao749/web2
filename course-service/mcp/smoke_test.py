#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""MCP stdio 冒烟测试：不修改课件，只读 + 校验一个补丁。

用法：
  $env:COURSE_USER_ID="teacher1"
  $env:COURSE_PASSWORD="你的密码"
  python mcp/smoke_test.py
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SERVER = HERE / "course_mcp.py"


def send(proc: subprocess.Popen, payload: dict) -> None:
    proc.stdin.write((json.dumps(payload, ensure_ascii=False) + "\n").encode("utf-8"))
    proc.stdin.flush()


def recv(proc: subprocess.Popen, request_id: int) -> dict:
    while True:
        line = proc.stdout.readline()
        if not line:
            raise RuntimeError("MCP server 提前退出，stderr：\n" + proc.stderr.read().decode("utf-8", "replace"))
        try:
            message = json.loads(line.decode("utf-8", "replace"))
        except json.JSONDecodeError:
            continue
        if message.get("id") == request_id:
            if "error" in message:
                raise RuntimeError(json.dumps(message["error"], ensure_ascii=False))
            return message.get("result") or {}


def call(proc: subprocess.Popen, request_id: int, name: str, arguments: dict) -> dict:
    send(
        proc,
        {
            "jsonrpc": "2.0",
            "id": request_id,
            "method": "tools/call",
            "params": {"name": name, "arguments": arguments},
        },
    )
    result = recv(proc, request_id)
    text = (result.get("content") or [{}])[0].get("text", "")
    if result.get("isError"):
        raise RuntimeError(f"{name} 失败：{text}")
    return json.loads(text)


def main() -> int:
    env = os.environ.copy()
    proc = subprocess.Popen(
        [sys.executable, str(SERVER)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
    )
    try:
        send(
            proc,
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "smoke-test", "version": "0.1"},
                },
            },
        )
        init = recv(proc, 1)
        print("initialize:", init.get("serverInfo"))

        send(proc, {"jsonrpc": "2.0", "method": "notifications/initialized"})
        send(proc, {"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
        tools = recv(proc, 2).get("tools", [])
        print("tools:", [t["name"] for t in tools])

        courses = call(proc, 3, "course_list", {})
        course_items = courses.get("courses") or []
        if not course_items:
            print("没有课程，跳过 deck 测试")
            return 0
        course_id = course_items[0]["id"]
        print("course:", course_items[0].get("title"), course_id)

        decks = call(proc, 4, "deck_list", {"course_id": course_id})
        deck_items = [x for x in (decks.get("materials") or []) if x.get("id") and not x.get("error")]
        if not deck_items:
            print("没有可视化课件，跳过 deck 测试")
            return 0
        material_id = deck_items[0]["id"]
        print("material:", deck_items[0].get("title"), material_id, "rev=", deck_items[0].get("deck_rev"))

        deck = call(
            proc,
            5,
            "deck_read",
            {
                "course_id": course_id,
                "material_id": material_id,
                "version": "student",
                "page": 1,
            },
        )
        print(
            "deck_read:",
            "pages=",
            deck.get("page_count"),
            "blocks=",
            len((deck.get("page") or {}).get("blocks") or []),
            "rev=",
            deck.get("deck_rev"),
        )
        try:
            teacher_deck = call(
                proc,
                8,
                "deck_read",
                {
                    "course_id": course_id,
                    "material_id": material_id,
                    "version": "teacher",
                    "page": 1,
                },
            )
            print(
                "deck_read teacher:",
                "pages=",
                teacher_deck.get("page_count"),
                "blocks=",
                len((teacher_deck.get("page") or {}).get("blocks") or []),
            )
        except RuntimeError as exc:
            if "教师版还没有页面" not in str(exc):
                raise
            print("deck_read teacher: 这份课件尚未生成教师版，跳过")
        patch = {
            "summary": "MCP 适配层冒烟测试，不写入课件",
            "blocks": [{"type": "text", "text": "这是 MCP 适配层联调块。"}],
        }
        proposed = call(
            proc,
            6,
            "deck_propose_patch",
            {
                "course_id": course_id,
                "material_id": material_id,
                "version": "student",
                "target": "insert_blocks",
                "base_rev": deck.get("deck_rev"),
                "patch": patch,
            },
        )
        print("deck_propose_patch:", proposed.get("counts"), "rev=", proposed.get("base_rev"))
        try:
            call(
                proc,
                7,
                "deck_propose_patch",
                {
                    "course_id": course_id,
                    "material_id": material_id,
                    "version": "student",
                    "target": "insert_blocks",
                    "base_rev": "stale-rev",
                    "patch": patch,
                },
            )
            raise RuntimeError("stale base_rev 没有被拒绝")
        except RuntimeError as exc:
            if "课件已经变化" not in str(exc):
                raise
            print("stale base_rev: 已正确拒绝")
        print("OK")
        return 0
    finally:
        try:
            proc.terminate()
            proc.wait(timeout=5)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    raise SystemExit(main())
