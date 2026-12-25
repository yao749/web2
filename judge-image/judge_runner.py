#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""沙箱容器内评测入口。

单次模式（默认）：在容器内完成「编译 -> 逐用例 nsjail 运行 -> 规范化比对 -> 结果 JSON 打到 stdout」。
守护模式（JUDGE_DAEMON=1）：预热池使用。容器常驻，从 stdin 逐行读取任务 JSON，
评测完成后把单行结果 JSON 写到 stdout，再循环等待下一条任务。

单次模式细节（PoC 修正，设计参照 docs/设计总结.md 6.2）：
  1. 选项名：nsjail 是 --rlimit_as / --rlimit_cpu（单数），v0.5 写的 --rlimits_* 会报未知选项。
  2. 单位：--cgroup_mem_max 吃「字节」，--rlimit_as 吃「MB」，两者不同。
  3. cgroup 模式必须 --cgroup_mem_swap_max 0，否则超额内存换出到宿主 swap，MLE 会误判为 WA。
  4. 结果只经 stdout 回传，不依赖 --rm 后即丢的容器内文件。

守护模式数据流：任务 JSON 经 stdin 注入（而非 bind mount 挂载目录），
代码与用例写入容器内可写目录（--tmpfs /work），nsjail 按同名路径 bindmount。
"""
import json
import os
import re
import shutil
import subprocess
import sys
import time

CASES = "/testcases"
BIN = "/work/a.out"
META = "/work/meta.txt"
USER_OUT = "/work/user_out.txt"

# 多语言：由 JUDGE_LANG 决定源文件名、编译命令、运行命令。
# 编译额度（编译期内存/超时）统一由外层 docker run 的 --memory/超时兜底提供。
LANG = os.environ.get("JUDGE_LANG", "cpp").lower()

_LANG_SPECS = {
    "cpp": {
        "src": "main.cpp",
        "compile": lambda src, out: ["g++", "-O2", "-std=gnu++17", src, "-o", out],
        "run": lambda src, out: [out],
    },
    "c": {
        "src": "main.c",
        "compile": lambda src, out: ["gcc", "-O2", "-std=gnu17", src, "-o", out],
        "run": lambda src, out: [out],
    },
    "java": {
        "src": "Main.java",
        # 编译产物落到 /work（可写 tmpfs），classpath 指向 /work
        "compile": lambda src, out: ["javac", "-encoding", "UTF-8", "-d", "/work", src],
        # -Xlog:disable：WSL2 下 nsjail 关闭 proc 后，JVM 会把 cgroup 路径探测告警打到 stdout
        # 污染选手输出（导致 WA）。关闭 JVM 统一日志即消除该噪声，真实 Linux 主机同样安全。
        "run": lambda src, out: ["java", "-cp", "/work", "-XX:+UseSerialGC", "-Xlog:disable", "Main"],
    },
    "python": {
        "src": "main.py",
        "compile": None,                       # 解释型无需编译
        "run": lambda src, out: ["python3", src],
    },
}
SPEC = _LANG_SPECS.get(LANG)
CODE = "/code/" + (SPEC["src"] if SPEC else "main.cpp")
# 说明：工作目录用 /work 而非 /tmp。nsjail 把 chroot 暂存目录建在 /tmp 下，
# 若再把 /tmp bind 进监狱会形成 /tmp/nsjail.X.root/tmp/... 递归，重挂载被内核拒绝。

NSJ_TIME = int(os.environ.get("NSJ_TIME", "2"))          # 单用例 CPU/墙钟上限(秒)
NSJ_MEM_KB = int(os.environ.get("NSJ_MEM_KB", "262144"))  # 运行内存上限(KB)
NSJ_MEM_MODE = os.environ.get("NSJ_MEM_MODE", "cgroup")    # cgroup | rlimit
MAX_CASES = int(os.environ.get("MAX_CASES", "64"))
COMPILE_TIMEOUT = int(os.environ.get("COMPILE_TIMEOUT_SEC", "20"))
OUT_LIMIT = int(os.environ.get("OUT_LIMIT_BYTES", str(1024 * 1024)))
DEBUG = os.environ.get("NSJ_DEBUG", "0") == "1"

# 宿主环境适配（实测得出，详见 PoC 结论）：
#   cgroup v2 主机需 --detect_cgroupv2，且容器要以 --cgroupns=host + rw 挂载 /sys/fs/cgroup 启动。
#   WSL2 内核下 pivot_root / proc 重挂载被拒，需 --no_pivotroot --disable_proc；
#   真实 Linux 服务器（裸机/VM）通常无需这两个开关。
# cgroup 版本：默认 auto 探测宿主（容器以 --cgroupns=host 启动时 /sys/fs/cgroup 即宿主层级）；
# 可用 NSJ_CGROUPV2=1/0 强制（便于在 v1 主机测试回退分支）。
_NSJ_CGROUPV2_ENV = os.environ.get("NSJ_CGROUPV2", "auto").lower()


def _detect_cgroupv2():
    # v2 统一层级根下有 cgroup.controllers；v1 下没有（只有 memory/、cpu/ 等子目录）
    return os.path.exists("/sys/fs/cgroup/cgroup.controllers")


NSJ_CGROUPV2 = (
    _detect_cgroupv2() if _NSJ_CGROUPV2_ENV == "auto"
    else _NSJ_CGROUPV2_ENV in ("1", "true", "yes")
)
NSJ_NO_PIVOTROOT = os.environ.get("NSJ_NO_PIVOTROOT", "1") == "1"
# WSL2 内核拒绝 nsjail 在启用 proc 时重挂载 /proc 子树（EINVAL），故默认整体关闭 proc；
# JVM 无 /proc 仍可运行（配合 -Xlog:disable 抑制告警）。真实 Linux 可置 NSJ_DISABLE_PROC=0 重开。
NSJ_DISABLE_PROC = os.environ.get("NSJ_DISABLE_PROC", "1") == "1"


def dbg(*a):
    if DEBUG:
        print("[dbg]", *a, file=sys.stderr)


def emit(obj):
    sys.stdout.write(json.dumps(obj, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def normalize(text: str):
    text = text.replace("\r\n", "\n").replace("\r", "\n")
    lines = [re.sub(r"[ \t]+", " ", ln).strip() for ln in text.split("\n")]
    while lines and lines[-1] == "":
        lines.pop()
    return lines


def _float_eq(x: str, y: str) -> bool:
    try:
        fx, fy = float(x), float(y)
    except ValueError:
        return False
    if fx == fy:
        return True
    return abs(fx - fy) <= 1e-6 or abs(fx - fy) <= 1e-6 * max(1.0, abs(fx))


def compare(expected: str, actual: str) -> bool:
    e, a = normalize(expected), normalize(actual)
    if len(e) != len(a):
        return False
    for le, la in zip(e, a):
        if le == la:
            continue
        te, ta = le.split(), la.split()
        if len(te) != len(ta):
            return False
        if not all(_float_eq(x, y) for x, y in zip(te, ta)):
            return False
    return True


def build_nsjail_cmd(code_path, cases_path):
    # 注意实测修正：nsjail 选项是 --rlimit_as / --rlimit_cpu（单数），
    # 且 --rlimit_as 单位是 MB、--cgroup_mem_max 单位是字节。
    # v0.5 文档写的 --rlimits_as / --rlimits_cpu（复数）在本机 nsjail 上直接报未知选项。
    cmd = ["nsjail", "--mode", "once", "--quiet"]
    if NSJ_NO_PIVOTROOT:
        cmd.append("--no_pivotroot")   # WSL2: pivot_root 被拒
    if NSJ_DISABLE_PROC:
        cmd.append("--disable_proc")   # WSL2: /proc 子挂载重挂载 EINVAL
    if NSJ_MEM_MODE == "cgroup":
        if NSJ_CGROUPV2:
            cmd.append("--detect_cgroupv2")
        cmd += ["--cgroup_mem_max", str(NSJ_MEM_KB * 1024)]     # 字节
        # 关键：限制 swap，否则超出内存上限的部分会换出到宿主 swap，进程不被 OOM kill，
        # 导致 MLE 被误判为 WA（实测 mle.cpp 分配 1GB 却因宿主 2GB swap 而正常退出）。
        if NSJ_CGROUPV2:
            cmd += ["--cgroup_mem_swap_max", "0"]
        else:
            cmd += ["--cgroup_mem_memsw_max", str(NSJ_MEM_KB * 1024)]
    else:
        cmd += ["--rlimit_as", str(max(1, NSJ_MEM_KB // 1024))]  # MB
    cmd += [
        "--time_limit", str(NSJ_TIME),       # 墙钟兜底
        "--rlimit_cpu", str(NSJ_TIME),        # CPU 时间上限
        "--bindmount", "/work",
        "--chroot", "/",
        "--",
        "/usr/bin/time", "-f", "%e %U %M", "-o", META,
    ]
    # 单次(bind mount)模式：用例目录 /testcases 为宿主目录，需 bind RO 进监狱。
    # 守护(tmpfs)模式：用例已位于 /work 下（已 rw bind），复用即可，不重复挂载。
    if not cases_path.startswith("/work"):
        cmd.insert(cmd.index("--bindmount"), "--bindmount_ro")
        cmd.insert(cmd.index("--bindmount"), cases_path)
    cmd += SPEC["run"](code_path, BIN)             # 逐语言运行命令（可直接跑二进制/解释器）
    return cmd


def run_case(cid, cases_path):
    in_path = os.path.join(cases_path, "case%d.in" % cid)
    exp_path = os.path.join(cases_path, "case%d.out" % cid)
    if os.path.exists(META):
        os.remove(META)

    cmd = build_nsjail_cmd(CODE, cases_path)
    t0 = time.time()
    with open(in_path, "rb") as fin, open(USER_OUT, "wb") as fout:
        proc = subprocess.run(cmd, stdin=fin, stdout=fout, stderr=subprocess.PIPE)
    wall = time.time() - t0
    rc = proc.returncode
    if DEBUG:
        try:
            got = open(USER_OUT, encoding="utf-8", errors="replace").read()
        except OSError:
            got = "<no user_out>"
        dbg("case", cid, "rc", rc, "wall", round(wall, 3),
            "out", repr(got[:200]),
            "stderr", proc.stderr.decode("utf-8", "replace")[:2000])

    exec_time_ms = int(round(wall * 1000))
    exec_mem_kb = 0
    cpu_s = None
    if os.path.exists(META):
        try:
            parts = open(META).read().split()
            if len(parts) >= 3:
                cpu_s = float(parts[1])
                exec_mem_kb = int(float(parts[2]))
                exec_time_ms = int(round(cpu_s * 1000))
        except (ValueError, IndexError):
            pass

    # 输出大小超限（防内存爆量）
    out_size = os.path.getsize(USER_OUT) if os.path.exists(USER_OUT) else 0
    if out_size > OUT_LIMIT:
        return {"case_id": cid, "status": "WA", "exec_time_ms": exec_time_ms, "exec_memory_kb": exec_mem_kb}

    # 判定优先级：TLE(CPU 超限) > MLE/RE > AC/WA
    if cpu_s is not None and cpu_s >= NSJ_TIME - 1e-3:
        return {"case_id": cid, "status": "TLE", "exec_time_ms": exec_time_ms, "exec_memory_kb": exec_mem_kb}
    if cpu_s is None and wall >= NSJ_TIME - 0.05:
        return {"case_id": cid, "status": "TLE", "exec_time_ms": exec_time_ms, "exec_memory_kb": exec_mem_kb}

    if rc != 0:
        # 被信号杀死（SIGKILL=-9/137、SIGXCPU=-24/152、SIGSEGV=-11/139）
        sig = -rc if rc < 0 else (rc - 128 if rc > 128 else 0)
        if sig in (9, 137) and wall < NSJ_TIME:
            status = "MLE"      # cgroup OOM 或 rlimit 触顶被 kill
        elif sig in (24, 152):
            status = "TLE"
        else:
            status = "RE"
        return {"case_id": cid, "status": status, "exec_time_ms": exec_time_ms, "exec_memory_kb": exec_mem_kb}

    actual = open(USER_OUT, encoding="utf-8", errors="replace").read()
    expected = open(exp_path, encoding="utf-8", errors="replace").read()
    status = "AC" if compare(expected, actual) else "WA"
    return {"case_id": cid, "status": status, "exec_time_ms": exec_time_ms, "exec_memory_kb": exec_mem_kb}


def _load_task_spec(task):
    """按任务 JSON 覆盖全局配置（守护模式每次任务独立参数）。"""
    global LANG, SPEC, CODE, NSJ_TIME, NSJ_MEM_KB, NSJ_MEM_MODE, MAX_CASES, OUT_LIMIT
    lang = (task.get("lang") or os.environ.get("JUDGE_LANG", "cpp")).lower()
    LANG = lang
    SPEC = _LANG_SPECS.get(lang)
    CODE = os.path.join("/work/code", SPEC["src"]) if SPEC else "/work/code/main.cpp"
    NSJ_TIME = int(task.get("nsj_time") or 2)
    NSJ_MEM_KB = int(task.get("nsj_mem_kb") or 262144)
    NSJ_MEM_MODE = task.get("mem_mode") or os.environ.get("JUDGE_MEM_MODE", "cgroup")
    MAX_CASES = int(task.get("max_cases") or 64)
    OUT_LIMIT = int(task.get("out_limit") or (1024 * 1024))


def _write(path, text):
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text if text is not None else "")


def _write_cases(cases, cases_dir):
    for i, tc in enumerate(cases):
        _write(os.path.join(cases_dir, "case%d.in" % i), tc.get("input", ""))
        _write(os.path.join(cases_dir, "case%d.out" % i), tc.get("expected_output", ""))


def _clean_work():
    """清空 /work（守护模式 tmpfs 的跨任务残留清理）。

    常驻容器复用同一 /work：上个任务的源码、编译产物（a.out/Java 类）、
    未清尽的用例文件会残留累积——轻则撑爆 64m tmpfs 导致后续任务 ENOSPC，
    重则被当前任务的用户程序读到上个任务的私有用例（泄题）。任务前后各清一次。
    """
    try:
        entries = os.listdir("/work")
    except OSError:
        return
    for name in entries:
        path = os.path.join("/work", name)
        try:
            if os.path.isdir(path) and not os.path.islink(path):
                shutil.rmtree(path, ignore_errors=True)
            else:
                os.remove(path)
        except OSError as e:
            print("[warn] clean /work/%s failed: %s" % (name, e), file=sys.stderr)


def _compile_once():
    """编译当前任务，返回 None 或 CE 结果。"""
    if SPEC["compile"] is None:
        return None
    try:
        comp = subprocess.run(
            SPEC["compile"](CODE, BIN),
            capture_output=True, text=True, timeout=COMPILE_TIMEOUT,
        )
    except subprocess.TimeoutExpired:
        # subprocess.run 会先 kill 编译进程并 wait，但 g++/javac 可能已启动子进程。
        # 容器内 pkill 清掉同语言编译器的残留，避免下一任务读到旧产物。
        try:
            subprocess.run(["pkill", "-9", "-f", SPEC["compile"](CODE, BIN)[0]],
                           capture_output=True, timeout=3)
        except Exception:
            pass
        return {"compile_ok": 0, "compile_error": "编译超时", "cases": []}
    if comp.returncode != 0:
        return {"compile_ok": 0, "compile_error": (comp.stderr or comp.stdout)[:4096], "cases": []}
    return None


def execute_task(task):
    """执行一次评测任务，返回结果 dict（守护模式使用）。"""
    if SPEC is None:
        return {"compile_ok": 0, "compile_error": "不支持的语言：%s" % LANG, "cases": []}
    _clean_work()   # 先清上个任务残留（源码/产物/用例），再写入本任务文件
    code_dir = "/work/code"
    cases_dir = "/work/cases"
    os.makedirs(code_dir, exist_ok=True)
    os.makedirs(cases_dir, exist_ok=True)
    _write(os.path.join(code_dir, SPEC["src"]), task.get("code", ""))
    cases = (task.get("cases") or [])[:MAX_CASES]
    _write_cases(cases, cases_dir)

    compile_result = _compile_once()
    if compile_result is not None:
        _clean_work()
        return compile_result

    try:
        results = [run_case(cid, cases_dir) for cid in range(len(cases))]
    finally:
        _clean_work()   # 归还容器前清场：释放 tmpfs，且不留任何本任务文件给下一任务
    return {"compile_ok": 1, "cases": results}


def run_once():
    """单次模式：从挂载目录读取并评测（PoC 兼容）。"""
    # 0) 语言合法性（未知语言直接判编译失败，由上层标 CE/RE）
    if SPEC is None:
        emit({"compile_ok": 0, "compile_error": "不支持的语言：%s" % LANG, "cases": []})
        return

    # 1) 编译（编译额度由外层容器 --memory=1024m 提供；解释型语言跳过）
    compile_result = _compile_once()
    if compile_result is not None:
        emit(compile_result)
        return

    # 2) 发现用例
    case_ids = sorted(
        int(m.group(1))
        for m in (re.fullmatch(r"case(\d+)\.in", n) for n in os.listdir(CASES))
        if m
    )[:MAX_CASES]

    results = [run_case(cid, CASES) for cid in case_ids]
    emit({"compile_ok": 1, "cases": results})


def run_daemon():
    """守护模式：先握手，再循环从 stdin 读任务 JSON，评测结果逐行输出到 stdout。"""
    emit({"ready": True, "lang": LANG})
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            task = json.loads(line)
        except json.JSONDecodeError:
            emit({"compile_ok": 0, "compile_error": "非法任务 JSON", "cases": []})
            continue
        try:
            _load_task_spec(task)
            result = execute_task(task)
        except Exception as e:          # 容器级异常：上报并继续服务下一条
            result = {"compile_ok": 0, "compile_error": "守护任务异常：%s" % e, "cases": []}
        emit(result)


def main():
    if os.environ.get("JUDGE_DAEMON", "0") == "1":
        run_daemon()
    else:
        run_once()


if __name__ == "__main__":
    main()
