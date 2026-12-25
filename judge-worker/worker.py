# -*- coding: utf-8 -*-
"""judge-worker 主进程。

职责：
  1. 从 MySQL 原生队列按租约领取提交，读取提交时冻结的测试点快照。
  2. 调用 Docker 沙箱评测，按租约原子回写终态与逐用例结果。
  3. 回收超时租约，将超过重试上限的失败提交标记为 RE。
"""
import datetime
import json
import logging
import os
import signal
import threading
import time

from config import Config
from db import DB
from judge import LANG_SOURCE_FILE, get_pool, judge_submission

log = logging.getLogger("judge-worker")

_running = True


def _as_text(value):
    """MEDIUMBLOB 在 pymysql 下是 bytes，统一还原为测试用例文本。"""
    if value is None:
        return ""
    if isinstance(value, (bytes, bytearray)):
        return bytes(value).decode("utf-8", "replace")
    return str(value)


def native_cases(sub):
    """把提交时的测试点快照转成运行器期望的用例结构（不读题目当前测试点）。"""
    cases = []
    for item in sub.get("cases") or []:
        cases.append({
            "case_id": int(item["case_no"]),
            "input": _as_text(item.get("input_data")),
            "expected_output": _as_text(item.get("expected_output")),
            "score": int(item.get("score") or 0),
        })
    return cases


def native_problem(sub):
    """运行器按 ms / MB 读取限制，平台提交已在创建时固化这两个值。"""
    return {
        "language": (sub.get("language_key") or "").lower(),
        "time_limit": int(sub.get("time_limit_ms") or 0),
        "memory_limit": int(sub.get("memory_limit_mb") or 0),
    }


def native_lang_cfg(cfg, language):
    """平台题库没有 language_config 表；镜像取环境变量，未配置时回退部署约定的镜像名。"""
    image = getattr(cfg, "native_image_%s" % language, None)
    if not image and language == "c":
        # C 与 C++ 共用同一个 g++/gcc 工具链镜像，避免服务器重复保存大镜像。
        image = getattr(cfg, "native_image_cpp", None) or "judge-cpp:latest"
    image = image or ("judge-%s:latest" % language)
    return {
        "language": language,
        "image_name": image,
        "compile_budget_sec": int(cfg.native_compile_budget_sec),
        "run_time_multiplier": float(cfg.native_time_multiplier),
        "memory_multiplier": float(cfg.native_memory_multiplier),
        "enabled": 1,
    }


# 平台生产镜像只包含三种语言；Java 等登记在 LANG_SOURCE_FILE 的语言没有镜像，预热必须跳过。
WARMABLE_LANGS = ("cpp", "c", "python")


def warm_pool(cfg):
    """按配置预热语言容器（默认 C++/C/Python 各 1 个），避免把无镜像的语言也拉起来。"""
    if not cfg.pool_enabled:
        return []
    pool = get_pool(cfg)
    warmed = []
    for language in getattr(cfg, "pool_warm_langs", WARMABLE_LANGS):
        if language not in WARMABLE_LANGS:
            log.warning("预热池跳过未部署镜像的语言：%s", language)
            continue
        if language in warmed:
            continue
        pool.ensure(language, native_lang_cfg(cfg, language)["image_name"])
        warmed.append(language)
    log.info("判题预热池语言=%s 每语言=%s 容器上限=%s CPU=%s",
             ",".join(warmed) or "无", getattr(cfg, "pool_size", 1),
             getattr(cfg, "container_memory", "512m"),
             getattr(cfg, "container_cpus", 1))
    return warmed


def _handle_stop(signum, _frame):
    global _running
    _running = False
    log.info("收到信号 %s，当前任务结束后退出", signum)


class Worker:
    def __init__(self, cfg):
        self.cfg = cfg
        self.db = DB(cfg)
        self.last_native_reap = 0.0
        self._heartbeat_path = os.environ.get("JUDGE_WORKER_HEARTBEAT") or os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "logs", "worker-heartbeat.json")

    def heartbeat(self):
        """写进程级心跳；看门狗同时校验 PID 与新鲜度，卡死也能发现。"""
        try:
            os.makedirs(os.path.dirname(self._heartbeat_path), exist_ok=True)
            payload = json.dumps({"pid": os.getpid(), "time": time.time(),
                                  "running": True}, ensure_ascii=False)
            tmp = self._heartbeat_path + ".tmp"
            with open(tmp, "w", encoding="utf-8", newline="\n") as f:
                f.write(payload)
            os.replace(tmp, self._heartbeat_path)
        except OSError:
            log.exception("写入 worker 心跳失败")

    # ------------------------- 平台原生提交（MySQL 队列） -------------------------
    def run(self):
        """MySQL 为队列真相源：领取 → 沙箱评测 → 按租约回写终态。

        """
        c = self.cfg
        log.info("原生队列启动：batch=%d lease=%ss retry_limit=%d poll=%ss",
                 c.native_batch_size, c.native_lease_seconds, c.native_retry_limit, c.native_poll_sec)
        # 先写一次心跳，预热容器较慢时监控也能区分“启动中”和“进程僵死”。
        self.heartbeat()
        if c.pool_enabled:
            try:
                warm_pool(c)
            except Exception:
                # 预热失败不退出：真正领取任务时还会再 ensure，失败会自动回退一次性容器。
                log.exception("判题预热池启动失败，提交时再按需创建")
        self.heartbeat()
        try:
            while _running:
                self.heartbeat()
                try:
                    # 串行执行，每次只领取一条，避免后排任务在等待中租约过期。
                    subs = self.db.claim_native(
                        1, c.native_lease_seconds, c.native_retry_limit)
                except Exception:
                    log.exception("领取原生提交失败，%ss 后重试", c.native_poll_sec)
                    self._native_idle()
                    continue
                if not subs:
                    self.native_reap()
                    self._native_idle()
                    continue
                for sub in subs:
                    if not _running:
                        break
                    try:
                        self.process_native(sub)
                    except Exception:
                        # 不写终态：租约到期后由下一次领取重试，超过上限时 native_reap 置 RE
                        log.exception("submission_id=%s 评测异常（保留租约，等待超时重领）",
                                      sub.get("submission_id"))
        finally:
            if c.pool_enabled:
                try:
                    get_pool(c).close_all()
                except Exception as e:
                    log.warning("关闭预热容器池异常：%s", e)
        try:
            with open(self._heartbeat_path, "w", encoding="utf-8") as f:
                json.dump({"pid": os.getpid(), "time": time.time(), "running": False}, f)
        except OSError:
            pass
        log.info("原生判题 Worker 已退出")

    def _native_idle(self):
        """可被 SIGTERM 打断的轮询等待。"""
        deadline = time.time() + max(1, self.cfg.native_poll_sec)
        while _running and time.time() < deadline:
            time.sleep(0.2)

    def native_reap(self):
        """把超过重试上限、仍停在队列或过期租约的提交置 RE，避免永久占位。"""
        now = time.time()
        if now - self.last_native_reap < max(10, self.cfg.native_poll_sec * 5):
            return
        self.last_native_reap = now
        try:
            self.db.fail_exhausted_native(self.cfg.native_retry_limit)
        except Exception:
            log.exception("清理超限原生提交失败")

    def process_native(self, sub):
        submission_id = int(sub["submission_id"])
        token = sub.get("lease_token")
        language = (sub.get("language_key") or "").lower()
        if language not in LANG_SOURCE_FILE:
            log.error("submission_id=%s 语言 %s 不受支持，标记 RE", submission_id, language)
            self.db.save_native_result(
                submission_id, token, "RE", 0, [], "不支持的语言：" + (language or "(空)"))
            return

        cases = native_cases(sub)
        if not cases:
            log.error("submission_id=%s 缺少判题用例快照，标记 RE", submission_id)
            self.db.save_native_result(
                submission_id, token, "RE", 0, [], "提交缺少判题用例快照，请重新提交")
            return

        problem = native_problem(sub)
        lang_cfg = native_lang_cfg(self.cfg, language)
        code = _as_text(sub.get("source_code"))
        log.info("开始原生评测 submission_id=%s 语言=%s 用例=%d 镜像=%s",
                 submission_id, language, len(cases), lang_cfg["image_name"])
        t0 = time.time()
        stop_heartbeat = threading.Event()
        lease_lost = threading.Event()
        def heartbeat():
            interval = max(1.0, self.cfg.native_lease_seconds / 3.0)
            while not stop_heartbeat.wait(interval):
                try:
                    if not self.db.renew_native(submission_id, token, self.cfg.native_lease_seconds):
                        lease_lost.set()
                        log.warning("submission_id=%s 租约已失效，停止续租", submission_id)
                        return
                except Exception:
                    lease_lost.set()
                    log.exception("submission_id=%s 续租失败，丢弃终态回写", submission_id)
                    return
        beat = threading.Thread(target=heartbeat, name="lease-%s" % submission_id, daemon=True)
        beat.start()
        try:
            status, score, rows, err = judge_submission(
                self.cfg, submission_id, code, cases, problem, lang_cfg)
        finally:
            stop_heartbeat.set()
            beat.join(timeout=2)
        if lease_lost.is_set():
            log.warning("submission_id=%s 评测期间失去租约，结果丢弃", submission_id)
            return
        won = self.db.save_native_result(
            submission_id, token, status, score, rows, err)
        log.info("原生评测完成 submission_id=%s status=%s score=%s 用例=%d 耗时=%.1fs 回写=%s",
                 submission_id, status, score, len(rows), time.time() - t0,
                 "生效" if won else "租约已失效，丢弃结果")


def main():
    handlers = [logging.StreamHandler()]
    log_file = os.environ.get("JUDGE_LOG_FILE")
    if log_file:
        os.makedirs(os.path.dirname(os.path.abspath(log_file)), exist_ok=True)
        handlers.append(logging.FileHandler(log_file, encoding="utf-8"))
    logging.basicConfig(
        level=os.environ.get("JUDGE_LOG_LEVEL", "INFO").upper(),
        format="%(asctime)s %(levelname)s %(name)s: %(message)s", handlers=handlers)
    signal.signal(signal.SIGINT, _handle_stop)
    signal.signal(signal.SIGTERM, _handle_stop)
    Worker(Config()).run()


if __name__ == "__main__":
    main()
