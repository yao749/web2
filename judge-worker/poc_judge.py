#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""judge-worker 最小 PoC（不含 Redis，供本地验证沙箱链路）。

用法：
    python poc_judge.py <源码.cpp> <用例目录> [--time 2] [--mem 256]
                        [--mem-mode cgroup|rlimit] [--build] [--debug]

用例目录约定：case0.in / case0.out / case1.in / case1.out ...
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile

IMAGE = "judge-cpp:poc"
HERE = os.path.dirname(os.path.abspath(__file__))
IMAGE_DIR = os.path.join(os.path.dirname(HERE), "judge-image")


def win_path(p: str) -> str:
    """把 Windows 路径转成 Docker 可识别的挂载源。"""
    return os.path.abspath(p).replace("\\", "/")


def build_image():
    print(">> docker build judge-cpp:poc ...")
    r = subprocess.run(["docker", "build", "-t", IMAGE, IMAGE_DIR])
    if r.returncode != 0:
        sys.exit("镜像构建失败")


def list_cases(case_dir: str):
    n = 0
    while os.path.exists(os.path.join(case_dir, "case%d.in" % n)):
        n += 1
    return n


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("source")
    ap.add_argument("cases")
    ap.add_argument("--time", type=int, default=2, help="单用例时限(秒)")
    ap.add_argument("--mem", type=int, default=256, help="运行内存上限(MB)")
    ap.add_argument("--mem-mode", default="cgroup", choices=["cgroup", "rlimit"])
    ap.add_argument("--compile-budget", type=int, default=30, help="编译预留秒数")
    ap.add_argument("--build", action="store_true")
    ap.add_argument("--debug", action="store_true")
    args = ap.parse_args()

    if args.build:
        build_image()

    n_cases = list_cases(args.cases)
    if n_cases == 0:
        sys.exit("用例目录下没有 caseN.in")

    code_dir = tempfile.mkdtemp(prefix="code_")
    shutil.copyfile(args.source, os.path.join(code_dir, "main.cpp"))

    # 外层兜底：编译额度 + N × 单用例上限 + 余量（修 v0.5 只按单用例算的缺陷）
    outer = args.compile_budget + n_cases * (args.time + 1) + 5

    container = "judge_poc_run"
    subprocess.run(["docker", "rm", "-f", container], capture_output=True)

    cmd = [
        "docker", "run", "--rm", "--name", container,
        "--network", "none",
        "--cap-add", "SYS_ADMIN",
        "--security-opt", "no-new-privileges",
        "--pids-limit", "128",
        "--memory", "1024m", "--memory-swap", "1024m",   # 编译额度
        "--cpus", "1",
        "--read-only",
        "--tmpfs", "/tmp:rw,size=32m,mode=1777",         # nsjail 暂存 chroot 用
        "--tmpfs", "/work:rw,exec,size=64m,mode=1777",  # 编译产物需可执行，补 exec（Docker tmpfs 默认 noexec）
    ]
    if args.mem_mode == "cgroup":
        # cgroup v2 主机：nsjail 需访问 host cgroup 层级才能建子 cgroup（实测）
        cmd += ["--cgroupns", "host",
                "-v", "/sys/fs/cgroup:/sys/fs/cgroup:rw"]
    cmd += [
        "-v", win_path(code_dir) + ":/code:ro",
        "-v", win_path(args.cases) + ":/testcases:ro",
        # 挂载本地评测入口，改 judge_runner.py 后无需重建镜像
        "-v", win_path(os.path.join(IMAGE_DIR, "judge_runner.py")) + ":/usr/local/bin/judge_runner.py:ro",
        "-e", "NSJ_TIME=%d" % args.time,
        "-e", "NSJ_MEM_KB=%d" % (args.mem * 1024),
        "-e", "NSJ_MEM_MODE=%s" % args.mem_mode,
        "-e", "NSJ_DEBUG=%d" % (1 if args.debug else 0),
        IMAGE,
    ]
    print(">> 运行评测（单用例上限 %ds，内存 %dMB，mem-mode=%s，外层兜底 %ds，用例数 %d）"
          % (args.time, args.mem, args.mem_mode, outer, n_cases))

    # 用 Python 层超时替代 coreutils timeout（Windows 上 timeout 语义冲突），超时则强杀容器。
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=outer)
        rc, stdout, stderr = r.returncode, r.stdout, r.stderr
    except subprocess.TimeoutExpired as e:
        subprocess.run(["docker", "kill", container], capture_output=True)
        sys.exit("外层兜底超时（>%ds），容器已强杀" % outer)

    print(">> 容器退出码:", rc)
    if stderr.strip():
        print(">> stderr:\n" + stderr.strip())

    out = stdout.strip()
    if not out:
        sys.exit("容器没有输出 JSON（可能沙箱启动失败，见上方 stderr）")
    try:
        data = json.loads(out.splitlines()[-1])
    except json.JSONDecodeError:
        sys.exit("无法解析输出 JSON：\n" + out)

    print("\n=== 评测结果 ===")
    print(json.dumps(data, ensure_ascii=False, indent=2))

    shutil.rmtree(code_dir, ignore_errors=True)


if __name__ == "__main__":
    main()
