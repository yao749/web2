# -*- coding: utf-8 -*-
"""Windows 本机 judge-worker 看门狗：独立常驻，异常退出自动拉起。

不代替 systemd；生产 Linux 仍优先使用 deploy/README.md 中的 systemd 单元。
日志/心跳/PID 均放在 judge-worker/logs，maintenance.flag 可暂停自动拉起。
"""
import ctypes
import json
import logging
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
LOGS = ROOT / "logs"
PID_FILE = LOGS / "watchdog.pid"
HEARTBEAT = LOGS / "watchdog-heartbeat.json"
WORKER_HEARTBEAT = LOGS / "worker-heartbeat.json"
FLAG = LOGS / "maintenance.flag"
PYTHON = sys.executable
POLL_SEC = max(2, int(os.environ.get("JUDGE_WATCHDOG_POLL_SEC", "10")))
STALE_SEC = max(POLL_SEC * 3, int(os.environ.get("JUDGE_WATCHDOG_STALE_SEC", "45")))
RESTART_SEC = max(POLL_SEC, int(os.environ.get("JUDGE_WATCHDOG_RESTART_SEC", "15")))
MAX_RESTARTS = int(os.environ.get("JUDGE_WATCHDOG_MAX_RESTARTS", "8"))
WINDOW_SEC = int(os.environ.get("JUDGE_WATCHDOG_WINDOW_SEC", "600"))

log = logging.getLogger("judge-watchdog")


def process_alive(pid):
    """Windows 上查询真实进程句柄；PID 不存在或已退出返回 False。"""
    if not pid or int(pid) <= 0:
        return False
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.OpenProcess.argtypes = [ctypes.c_ulong, ctypes.c_int, ctypes.c_ulong]
    kernel32.OpenProcess.restype = ctypes.c_void_p
    kernel32.GetExitCodeProcess.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_ulong)]
    kernel32.GetExitCodeProcess.restype = ctypes.c_int
    kernel32.CloseHandle.argtypes = [ctypes.c_void_p]
    kernel32.CloseHandle.restype = ctypes.c_int
    handle = kernel32.OpenProcess(0x1000, False, int(pid))  # PROCESS_QUERY_LIMITED_INFORMATION
    if not handle:
        return False
    try:
        exit_code = ctypes.c_ulong()
        if not kernel32.GetExitCodeProcess(ctypes.c_void_p(handle), ctypes.byref(exit_code)):
            return False
        return exit_code.value == 259  # STILL_ACTIVE
    finally:
        kernel32.CloseHandle(ctypes.c_void_p(handle))


def load_heartbeat(path=HEARTBEAT):
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        if not process_alive(data.get("pid")):
            return None
        if time.time() - float(data.get("time", 0)) > STALE_SEC:
            return None
        return data
    except (OSError, ValueError, TypeError):
        return None


def load_env():
    """读取项目配置；只支持简单 KEY=VALUE，不打印口令。"""
    env = os.environ.copy()
    env.setdefault("PYTHONUTF8", "1")
    env.setdefault("PYTHONIOENCODING", "utf-8")
    for path in (ROOT.parent / "rust-backend" / ".env", ROOT / ".env"):
        if not path.exists():
            continue
        for line in path.read_text(encoding="utf-8-sig").splitlines():
            line = line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            key, value = line.split("=", 1)
            key, value = key.strip(), value.strip().strip('"').strip("'")
            if key.startswith(("MYSQL_", "JUDGE_", "DATABASE_URL")):
                env[key] = value
    # rust-backend/.env 使用 DATABASE_URL；转为 worker 的 MYSQL_* 配置。
    from urllib.parse import unquote, urlparse
    url = urlparse(env.get("DATABASE_URL", ""))
    if url.scheme == "mysql" and url.hostname:
        env.setdefault("MYSQL_HOST", url.hostname)
        env.setdefault("MYSQL_PORT", str(url.port or 3306))
        env.setdefault("MYSQL_USER", unquote(url.username or ""))
        env.setdefault("MYSQL_PASSWORD", unquote(url.password or ""))
        env.setdefault("MYSQL_DB", (url.path or "/web2").lstrip("/"))
    env.setdefault("MYSQL_HOST", "127.0.0.1")
    env.setdefault("MYSQL_PORT", "3306")
    env.setdefault("MYSQL_DB", "web2")
    env.setdefault("JUDGE_PLATFORM_NATIVE", "1")
    return env


def start_worker():
    """在看门狗进程内启动判题线程，返回线程对象。

    Windows 后台子进程在本机存在标准句柄继承问题；线程方案避免该问题，
    同时 Docker 子进程仍由 judge.py 独立创建。线程异常退出由主循环重建。
    """
    import threading
    env = load_env()
    if not env.get("MYSQL_PASSWORD"):
        raise RuntimeError("缺少 MYSQL_PASSWORD，拒绝启动判题 worker")
    os.environ.update(env)
    os.environ["JUDGE_WORKER_HEARTBEAT"] = str(WORKER_HEARTBEAT)
    from config import Config
    from worker import Worker
    box = {"error": None}
    def target():
        try:
            Worker(Config()).run()
        except Exception as e:
            box["error"] = e
            log.exception("判题线程异常退出")
    thread = threading.Thread(target=target, name="judge-worker-thread", daemon=True)
    thread.start()
    thread.error = box
    return thread


def run():
    logging.basicConfig(level=logging.INFO,
                        format="%(asctime)s %(levelname)s %(name)s: %(message)s")
    LOGS.mkdir(exist_ok=True)
    # 单实例：发现已有看门狗心跳则退出，避免多个看门狗重复拉起。
    try:
        other_pid = int(PID_FILE.read_text(encoding="ascii").strip())
    except (OSError, ValueError):
        other_pid = 0
    if other_pid and other_pid != os.getpid() and process_alive(other_pid):
        log.info("已有看门狗 pid=%s，退出", other_pid)
        return
    PID_FILE.write_text(str(os.getpid()), encoding="ascii")
    restarts = []
    global _worker_thread
    _worker_thread = None
    LOGS.mkdir(exist_ok=True)
    # 标准流由启动器重定向到有效日志文件；不要 dup2 替换进程句柄，
    # 否则同进程内 Docker Popen 的管道继承会受影响。
    log.info("看门狗启动 pid=%s poll=%ss stale=%ss", os.getpid(), POLL_SEC, STALE_SEC)
    while True:
        heartbeat = {"pid": os.getpid(), "time": time.time(), "restarts": len(restarts)}
        tmp = HEARTBEAT.with_name(HEARTBEAT.name + ".%d.tmp" % os.getpid())
        tmp.write_text(json.dumps(heartbeat), encoding="utf-8")
        tmp.replace(HEARTBEAT)
        if FLAG.exists():
            time.sleep(POLL_SEC)
            continue
        alive = load_heartbeat(WORKER_HEARTBEAT)
        if alive:
            (LOGS / "worker.pid").write_text(str(alive["pid"]), encoding="ascii")
        current = globals().get("_worker_thread")
        alive_thread = current is not None and current.is_alive()
        if alive and alive_thread:
            time.sleep(POLL_SEC)
            continue
        now = time.time()
        restarts = [t for t in restarts if now - t < WINDOW_SEC]
        if len(restarts) >= MAX_RESTARTS:
            log.error("10 分钟内重启已达 %d 次，停止自动拉起，请检查 worker.err.log", MAX_RESTARTS)
            time.sleep(max(60, WINDOW_SEC))
            restarts.clear()
            continue
        try:
            _worker_thread = start_worker()
            restarts.append(now)
            log.info("已拉起判题线程")
        except Exception:
            log.exception("拉起判题线程失败")
        time.sleep(RESTART_SEC)


if __name__ == "__main__":
    try:
        run()
    except KeyboardInterrupt:
        pass
