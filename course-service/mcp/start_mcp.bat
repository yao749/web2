@echo off
chcp 65001 >nul
cd /d "%~dp0"

rem ===== course-service MCP（stdio）手动调试入口 =====
rem 豆包客户端自己会 spawn 这个进程，正常接入不需要跑本文件。
rem 这里只用于命令行排错：直接手敲 JSON-RPC 消息看返回。
set "COURSE_BASE_URL=http://127.0.0.1:9000"
set "COURSE_TOKEN_FILE=%~dp0course-token.txt"

rem 用绝对路径，别让 PATH 里的其它 python 抢走
set "PY=D:\python\python.exe"
if not exist "%PY%" set "PY=python"

"%PY%" "%~dp0course_mcp.py"
