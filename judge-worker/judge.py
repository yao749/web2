# -*- coding: utf-8 -*-
"""沙箱评测执行：容器预热池（守护模式，stdin 注入）或 临时目录 bind mount（回退）。

设计对齐 docs/设计总结.md 6.2 / 7.3：
- 预热池：容器常驻，任务 JSON（代码+用例）经 stdin 注入，省去每次 docker run 冷启动。
  容器内 judge_runner.py 以 JUDGE_DAEMON=1 循环处理；单行结果 JSON 经 stdout 回传。
- 回退路径：临时目录 → docker run（bind mount code/cases）→ 结果 JSON → 映射逐用例得分。
- 编译额度由外层容器限额提供（默认 512m，可用 JUDGE_CONTAINER_MEMORY 调整）；
  运行内存/时间由 nsjail 按题目 limit 单独卡。
"""
import json
import os
import queue
import shutil
import subprocess
import tempfile
import threading
import time
import uuid

from config import Config


# 语言 → 容器内源文件名（需与 judge-image/judge_runner.py 的 _LANG_SPECS 对齐）
LANG_SOURCE_FILE = {"cpp": "main.cpp", "c": "main.c", "java": "Main.java", "python": "main.py"}


def _win_path(p):
    """Windows 路径转 Docker 可识别的挂载源（正斜杠）。"""
    return os.path.abspath(p).replace("\\", "/")


def _write(path, text):
    # newline="\n"：禁止 Windows 换行翻译，保证容器内以 LF 解析
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text if text is not None else "")


def _skip_rows(cases, status):
    return [{"case_id": tc["case_id"], "status": status,
             "exec_time": 0, "exec_memory": 0, "score": 0} for tc in cases]


def _sandbox_mem_mode(cfg):
    """校验内存限制模式；cgroup 所需宿主权限在调用处显式组装并告警。"""
    if cfg.mem_mode not in ("cgroup", "rlimit"):
        raise ValueError("JUDGE_MEM_MODE 只允许 cgroup 或 rlimit，当前=%r" % (cfg.mem_mode,))
    return cfg.mem_mode


def _container_resource_args(cfg):
    """预热池和 bind mount 共用同一组外层资源预算，禁止两条路径配置漂移。"""
    memory = getattr(cfg, "container_memory", "512m")
    cpus = float(getattr(cfg, "container_cpus", 1))
    if not str(memory).strip() or cpus <= 0:
        raise ValueError("判题容器内存不能为空且 CPU 额度必须大于 0")
    return ["--memory", str(memory), "--memory-swap", str(memory),
            "--cpus", "%g" % cpus]


def _sandbox_privilege_args(cfg, mem_mode):
    """集中组装 nsjail 需要的容器权限参数，避免两条运行路径配置漂移。"""
    import logging
    logging.getLogger("judge-worker").warning(
        "启动不可信代码沙箱：授予 SYS_ADMIN 并解除容器 AppArmor（nsjail 需要 mount 传播）；内存模式=%s%s。生产运行需在独立评测机完成隔离评审。",
        mem_mode,
        "，并挂载宿主 /sys/fs/cgroup:rw" if mem_mode == "cgroup" else "")
    # Ubuntu 默认 docker-default AppArmor 会拒绝 nsjail 的 mount(MS_PRIVATE)；
    # 用 apparmor=unconfined 放行，保留 network=none、只读根、SYS_ADMIN 与 nsjail 自身隔离。
    args = ["--cap-add", "SYS_ADMIN", "--security-opt", "apparmor=unconfined"]
    if mem_mode == "cgroup":
        args += ["--cgroupns", "host", "-v", "/sys/fs/cgroup:/sys/fs/cgroup:rw"]
    return args


def _parse_result(stdout, stderr):
    lines = [ln for ln in stdout.splitlines() if ln.strip()]
    data = None
    if lines:
        try:
            data = json.loads(lines[-1])
        except json.JSONDecodeError:
            data = None
    if data is None:
        return None, "沙箱无有效输出；stderr=" + stderr[:2000]
    return data, None


def _non_negative_int(value, label):
    """协议字段必须是数字型非负整数；bool/字符串/负数一律视为协议异常。"""
    if isinstance(value, bool) or not isinstance(value, int):
        raise ValueError("%s 必须为整数" % label)
    if value < 0:
        raise ValueError("%s 不能为负" % label)
    return value


def _to_rows(cases, data, err):
    """把容器结果 JSON 映射为 submission_case 明细行；协议异常一律拒绝计分。"""
    if not isinstance(data, dict):
        return "RE", 0, _skip_rows(cases, "RE"), "沙箱结果格式无效"
    # judge_runner 输出整数 1/0；这里同时接受 int 与 bool，但缺失/未知值按协议异常处理
    compile_ok = data.get("compile_ok")
    if type(compile_ok) not in (int, bool) or compile_ok not in (0, 1):
        return "RE", 0, _skip_rows(cases, "RE"), "沙箱结果缺少有效编译状态"
    if not compile_ok:
        ce = str(data.get("compile_error", ""))[:2000]
        return "CE", 0, [], "编译失败：" + (ce or err or "")
    returned_cases = data.get("cases")
    if not isinstance(returned_cases, list) or len(returned_cases) != len(cases):
        return "RE", 0, _skip_rows(cases, "RE"), "沙箱用例结果数量不匹配"

    expected = {i: tc for i, tc in enumerate(cases)}
    results = {}
    allowed_statuses = {"AC", "WA", "TLE", "MLE", "RE", "OLE", "CE"}
    try:
        for item in returned_cases:
            if not isinstance(item, dict):
                raise ValueError("沙箱用例结果项格式无效")
            idx = item["case_id"]
            if type(idx) is not int:
                raise ValueError("沙箱用例编号必须为整数")
            if idx not in expected or idx in results:
                raise ValueError("沙箱用例编号越界或重复")
            status = item.get("status")
            if status not in allowed_statuses:
                raise ValueError("沙箱用例状态无效")
            exec_time = _non_negative_int(item.get("exec_time_ms", 0), "沙箱运行时间")
            exec_memory = _non_negative_int(item.get("exec_memory_kb", 0), "沙箱内存用量")
            tc = expected[idx]
            score = int(tc["score"]) if status == "AC" else 0
            results[idx] = {"case_id": tc["case_id"], "status": status,
                            "exec_time": exec_time, "exec_memory": exec_memory,
                            "score": score}
    except (KeyError, TypeError, ValueError, OverflowError) as exc:
        return "RE", 0, _skip_rows(cases, "RE"), str(exc)[:2000]

    if len(results) != len(cases):
        return "RE", 0, _skip_rows(cases, "RE"), "沙箱遗漏测试用例"
    rows = [results[i] for i in range(len(cases))]
    total = sum(row["score"] for row in rows)
    overall = next((row["status"] for row in rows if row["status"] != "AC"), "AC")
    return overall, total, rows, None


# =========================================================================
# 预热容器池
# =========================================================================

class PooledContainer:
    """单个常驻评测容器：守护模式进程，任务经 stdin 注入、结果经 stdout 回传。"""

    def __init__(self, cfg, lang, image):
        self.cfg = cfg
        self.lang = lang
        self.image = image
        self.name = "judge_pool_%s_%s" % (lang, uuid.uuid4().hex[:8])
        self.proc = None
        self._lock = threading.Lock()
        self.busy = False
        self.last_used = 0.0
        self.healthy = False
        self._stdout_q = queue.Queue()
        self._stdout_thread = None
        self._stdout_error = None

    # ---------------------------- 启动/销毁 ----------------------------
    def start(self):
        cmd = self._run_cmd()
        # 每次 docker run 前清理同名残留容器（守护容器 --rm 无需手动清理）
        self.proc = subprocess.Popen(
            cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL, text=True, encoding="utf-8", errors="replace",
            bufsize=1,          # 行缓冲：守护模式按行收发
        )
        try:
            # 握手：镜像入口先输出 READY，未就绪不得接任务。避免冷启动/权限故障
            # 被误判为 42 秒评测超时，也让 ensure() 只保留真正可用的容器。
            line = self._readline(self.cfg.pool_boot_timeout, allow_empty=False)
            try:
                ready = json.loads(line or "")
            except json.JSONDecodeError:
                ready = None
            if not isinstance(ready, dict) or ready.get("ready") is not True:
                raise RuntimeError("预热容器启动握手失败：%s" % ((line or "无输出")[:300]))
            self.healthy = True
            self.last_used = time.time()
            return self
        except Exception:
            self.close()
            raise

    def _run_cmd(self):
        mem_mode = _sandbox_mem_mode(self.cfg)
        cmd = [
            self.cfg.docker_bin, "run", "--rm", "-i", "--name", self.name,
            "--network", "none",
            "--security-opt", "no-new-privileges",
            "--pids-limit", "128",
        ] + _container_resource_args(self.cfg) + [
            "--read-only",
            "--tmpfs", "/tmp:rw,size=32m,mode=1777",
            "--tmpfs", "/work:rw,exec,size=64m,mode=1777",
        ]
        cmd += _sandbox_privilege_args(self.cfg, mem_mode)
        cmd += [
            "-e", "JUDGE_LANG=%s" % self.lang,
            "-e", "JUDGE_DAEMON=1",
            "-e", "NSJ_MEM_MODE=%s" % mem_mode,
            "-e", "OUT_LIMIT_BYTES=%d" % self.cfg.out_limit_bytes,
        ]
        # 宿主适配开关：留空则由镜像内按语言取默认
        for env_key, env_val in (("NSJ_NO_PIVOTROOT", self.cfg.nsj_no_pivotroot),
                                 ("NSJ_DISABLE_PROC", self.cfg.nsj_disable_proc)):
            if env_val is not None:
                cmd += ["-e", "%s=%s" % (env_key, env_val)]
        cmd += [self.image]
        return cmd

    def close(self):
        self.healthy = False
        proc = self.proc
        try:
            if proc and proc.poll() is None:
                subprocess.run([self.cfg.docker_bin, "kill", self.name],
                               capture_output=True, timeout=10)
                proc.wait(timeout=10)
        except Exception:
            pass
        # 先关管道再丢弃进程句柄；避免 Windows 上析构 TextIOWrapper 抛 Errno 22。
        for stream in (getattr(proc, "stdin", None), getattr(proc, "stdout", None),
                       getattr(proc, "stderr", None)):
            try:
                if stream is not None:
                    stream.close()
            except (OSError, ValueError):
                pass
        self.proc = None
        self._stdout_q = queue.Queue()
        self._stdout_thread = None

    # ---------------------------- 执行 ----------------------------
    def execute(self, task, timeout):
        """注入一个任务并返回单行结果 JSON（超时则判死重建，由调用方处理）。"""
        with self._lock:
            if self.proc is None or self.proc.poll() is not None:
                raise RuntimeError("容器已退出")
            payload = json.dumps(task, ensure_ascii=False)
            try:
                self.proc.stdin.write(payload + "\n")
                self.proc.stdin.flush()
            except (BrokenPipeError, OSError) as e:
                raise RuntimeError("stdin 写入失败：%s" % e)
            self.last_used = time.time()
            # 行读取：docker run attach 的 stdout 以行转发
            line = self._readline(timeout)
            if line is None:
                raise TimeoutError("评测超时（>%ds）" % timeout)
            try:
                return json.loads(line)
            except json.JSONDecodeError as e:
                raise RuntimeError("容器结果解析失败：%s；行=%s" % (e, line[:300]))

    def _readline(self, timeout, allow_empty=True):
        """带真实截止时间的行读取；超时后容器必须重建，不能留下阻塞读线程。"""
        if self.proc is None:
            return None
        if self._stdout_thread is None:
            self._stdout_thread = threading.Thread(
                target=self._stdout_pump, name="judge-stdout-%s" % self.name, daemon=True)
            self._stdout_thread.start()
        deadline = time.monotonic() + max(0.1, float(timeout))
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return None
            try:
                line = self._stdout_q.get(timeout=min(0.2, remaining))
            except queue.Empty:
                if self._stdout_error is not None:
                    raise RuntimeError("stdout 读取失败：%s" % self._stdout_error)
                if self.proc.poll() is not None:
                    # 退出前最后写入的一行仍可能已经入队。
                    try:
                        line = self._stdout_q.get_nowait()
                    except queue.Empty:
                        return None
                else:
                    continue
            if line is None:
                raise RuntimeError("评测容器 stdout 已关闭")
            line = line.rstrip("\r\n")
            if line or not allow_empty:
                return line

    def _stdout_pump(self):
        """唯一线程阻塞读 stdout；超时/故障时关闭容器，不让旧读取污染新容器。"""
        try:
            for line in self.proc.stdout:
                self._stdout_q.put(line)
        except Exception as e:
            self._stdout_error = str(e)
        finally:
            self._stdout_q.put(None)


class JudgePool:
    """预热容器池：按语言维护常驻容器，空闲回收 + 故障重建。"""

    def __init__(self, cfg):
        self.cfg = cfg
        self._lock = threading.Lock()
        self._by_lang = {}       # lang -> [PooledContainer, ...]
        self._idle = {}          # lang -> deque 语义（用 list + index）

    # ---------------------------- 管理 ----------------------------
    def ensure(self, lang, image, count=None):
        """确保 lang 有 count 个健康容器（缺失即启动）。

        启动在锁外执行：冷启动不能阻塞 acquire/release，且失败容器立即关闭，
        不把未完成 READY 握手的进程留在池中。
        """
        count = count if count is not None else self.cfg.pool_size
        while True:
            with self._lock:
                pool = self._by_lang.setdefault(lang, [])
                ready = []
                for c in pool:
                    if c.healthy and c.proc is not None and c.proc.poll() is None:
                        ready.append(c)
                    else:
                        self._by_lang[lang] = [x for x in pool if x is not c]
                        c.close()
                pool = ready
                if len(pool) >= count:
                    return pool
            try:
                c = PooledContainer(self.cfg, lang, image).start()
            except Exception as e:
                log_warn("预热容器启动失败 lang=%s: %s", lang, e)
                return []
            with self._lock:
                pool = self._by_lang.setdefault(lang, [])
                ready = [x for x in pool if x.healthy and x.proc is not None and x.proc.poll() is None]
                ready.append(c)
                self._by_lang[lang] = ready

    def acquire(self, lang, image):
        """取一个空闲容器；池未满则新建，故障则重建。返回容器或 None。"""
        pool = self.ensure(lang, image)
        with self._lock:
            for c in pool:
                if not c.busy and c.healthy and c.proc is not None and c.proc.poll() is None:
                    c.busy = True
                    c.last_used = time.time()
                    return c
        # 池满但全忙：新建一个临时容器（守护模式），用完即归还
        try:
            c = PooledContainer(self.cfg, lang, image).start()
            c.busy = True
            with self._lock:
                self._by_lang.setdefault(lang, []).append(c)
            return c
        except Exception as e:
            log_warn("新建评测容器失败 lang=%s: %s", lang, e)
            return None

    def release(self, c):
        if c is None:
            return
        with self._lock:
            c.busy = False
            c.last_used = time.time()
        self._reap_idle()

    def _reap_idle(self):
        """空闲超过 idle_sec 的容器关闭并移出池（节省资源）。"""
        idle_sec = self.cfg.pool_idle_sec
        if idle_sec <= 0:
            return
        with self._lock:
            for lang, pool in list(self._by_lang.items()):
                keep = []
                for c in pool:
                    if (not c.busy and time.time() - c.last_used > idle_sec):
                        try:
                            c.close()
                        except Exception:
                            pass
                    else:
                        keep.append(c)
                self._by_lang[lang] = keep

    def close_all(self):
        with self._lock:
            for pool in self._by_lang.values():
                for c in pool:
                    try:
                        c.close()
                    except Exception:
                        pass
            self._by_lang.clear()


def log_warn(msg, *a):
    import logging
    logging.getLogger("judge-worker").warning(msg, *a)


# 全局池（单进程单池，Worker 初始化时创建）
POOL = None


def get_pool(cfg):
    global POOL
    if POOL is None:
        POOL = JudgePool(cfg)
    return POOL


# =========================================================================
# 评测入口
# =========================================================================

def judge_submission(cfg, submit_id, code, testcases, problem, lang_cfg):
    """执行一次评测：优先预热池（守护模式），不可用时回退 bind mount。

    返回 (status, score, case_rows, log_text)。
    """
    if len(testcases) > cfg.max_cases:
        return "RE", 0, [], "测试点数量超过运行器上限，拒绝截断评测"
    cases = testcases
    if not cases:
        return "RE", 0, [], "题目没有可用测试用例"

    if cfg.pool_enabled:
        res = _judge_via_pool(cfg, submit_id, code, cases, problem, lang_cfg)
        if res is not None:
            return res
        log_warn("submit_id=%d 预热池不可用，回退 bind mount 路径", submit_id)

    return _judge_bindmount(cfg, submit_id, code, cases, problem, lang_cfg)


def _judge_via_pool(cfg, submit_id, code, cases, problem, lang_cfg):
    """经预热容器池评测；容器故障时尝试重建一次，仍失败返回 None（交由回退）。"""
    image = lang_cfg["image_name"]
    language = (lang_cfg.get("language") or problem.get("language") or "cpp").lower()
    run_sec = int(int(problem["time_limit"]) / 1000.0 * float(lang_cfg["run_time_multiplier"])) + 1
    run_mem_kb = int(int(problem["memory_limit"]) * float(lang_cfg["memory_multiplier"])) * 1024
    mem_mode = _sandbox_mem_mode(cfg)
    # 串行 worker 的队列串行等待不是评测超时；预热握手有独立预算，
    # 编译阶段也有镜像入口的看门狗，这里仅保留逐用例预算和少量余量。
    outer = len(cases) * (run_sec + 1) + cfg.timeout_slack

    pool = get_pool(cfg)
    task = {
        "submit_id": submit_id,
        "lang": language,
        "code": code,
        "cases": [{"input": tc["input"], "expected_output": tc["expected_output"],
                   "score": tc["score"]} for tc in cases],
        "nsj_time": run_sec,
        "nsj_mem_kb": run_mem_kb,
        "mem_mode": mem_mode,
        "max_cases": len(cases),
        "out_limit": cfg.out_limit_bytes,
    }
    for attempt in range(2):
        container = pool.acquire(language, image)
        if container is None:
            return None
        try:
            data = container.execute(task, timeout=outer + cfg.timeout_slack)
            status, score, rows, err = _to_rows(cases, data, "")
            pool.release(container)
            return status, score, rows, err
        except TimeoutError as e:
            container.close()          # 超时判死，重建
            pool.release(container)
            if attempt == 0:
                continue
            return "RE", 0, _skip_rows(cases, "RE"), str(e)
        except RuntimeError as e:
            container.close()
            pool.release(container)
            if attempt == 0:
                continue
            return "RE", 0, _skip_rows(cases, "RE"), str(e)
    return None


def _judge_bindmount(cfg, submit_id, code, testcases, problem, lang_cfg):
    """回退路径：临时目录 bind mount 启动一次性容器（原实现）。"""
    cases = testcases[:cfg.max_cases]
    image = lang_cfg["image_name"]
    language = (lang_cfg.get("language") or problem.get("language") or "cpp").lower()
    src_name = LANG_SOURCE_FILE.get(language, "main.cpp")
    compile_budget = int(lang_cfg["compile_budget_sec"])
    run_sec = int(int(problem["time_limit"]) / 1000.0 * float(lang_cfg["run_time_multiplier"])) + 1
    run_mem_kb = int(int(problem["memory_limit"]) * float(lang_cfg["memory_multiplier"])) * 1024
    outer = compile_budget + len(cases) * (run_sec + 1) + cfg.timeout_slack

    work = tempfile.mkdtemp(prefix="judge_%d_" % submit_id)
    code_dir = os.path.join(work, "code")
    case_dir = os.path.join(work, "cases")
    os.makedirs(code_dir)
    os.makedirs(case_dir)
    try:
        os.chmod(work, 0o700)   # 私有用例仅本机可读
    except OSError:
        pass

    _write(os.path.join(code_dir, src_name), code)
    for i, tc in enumerate(cases):
        _write(os.path.join(case_dir, "case%d.in" % i), tc["input"])
        _write(os.path.join(case_dir, "case%d.out" % i), tc["expected_output"])

    container = "judge_sub_%d_%s" % (submit_id, uuid.uuid4().hex[:8])
    subprocess.run([cfg.docker_bin, "rm", "-f", container], capture_output=True)

    mem_mode = _sandbox_mem_mode(cfg)
    cmd = [
        cfg.docker_bin, "run", "--rm", "--name", container,
        "--network", "none",
        "--security-opt", "no-new-privileges",
        "--pids-limit", "128",
    ] + _container_resource_args(cfg) + [
        "--read-only",
        "--tmpfs", "/tmp:rw,size=32m,mode=1777",
        "--tmpfs", "/work:rw,exec,size=64m,mode=1777",
    ]
    cmd += _sandbox_privilege_args(cfg, mem_mode)
    cmd += [
        "-v", _win_path(code_dir) + ":/code:ro",
        "-v", _win_path(case_dir) + ":/testcases:ro",
        "-e", "JUDGE_LANG=%s" % language,
        "-e", "NSJ_TIME=%d" % run_sec,
        "-e", "NSJ_MEM_KB=%d" % run_mem_kb,
        "-e", "NSJ_MEM_MODE=%s" % mem_mode,
        "-e", "MAX_CASES=%d" % len(cases),
        "-e", "OUT_LIMIT_BYTES=%d" % cfg.out_limit_bytes,
    ]
    # 宿主适配开关：留空则由镜像内按语言取默认（WSL2 需 no_pivotroot=1；真实 Linux 建议置 0）
    for env_key, env_val in (("NSJ_NO_PIVOTROOT", cfg.nsj_no_pivotroot),
                             ("NSJ_DISABLE_PROC", cfg.nsj_disable_proc)):
        if env_val is not None:
            cmd += ["-e", "%s=%s" % (env_key, env_val)]
    cmd += [image]

    stdout = ""
    stderr = ""
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=outer)
        stdout, stderr = r.stdout or "", r.stderr or ""
    except subprocess.TimeoutExpired:
        subprocess.run([cfg.docker_bin, "kill", container], capture_output=True)
        return "RE", 0, _skip_rows(cases, "RE"), "外层兜底超时 (>%ds)，容器已强杀" % outer
    finally:
        shutil.rmtree(work, ignore_errors=True)   # 立即清理私有用例临时目录

    data, err = _parse_result(stdout, stderr)
    if data is None:
        return "RE", 0, _skip_rows(cases, "RE"), err
    return _to_rows(cases, data, err)
