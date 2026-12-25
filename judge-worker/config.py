# -*- coding: utf-8 -*-
"""judge-worker 配置：全部项可用环境变量覆盖，默认对齐平台原生编程队列。"""
import os


def _env(key, default=None):
    v = os.environ.get(key)
    return default if v is None or v == "" else v


def _int(key, default):
    return int(_env(key, str(default)))


class Config:
    # ---------- Platform-native queue (only supported mode) ----------
    if _int("JUDGE_PLATFORM_NATIVE", 1) != 1:
        raise ValueError("旧 OJ 已删除，worker 仅支持 JUDGE_PLATFORM_NATIVE=1")
    # 提交用例表结构：legacy=当前 3306 双表(judge_case 快照 + submission_case 结果)
    # unified=baseline_v2 单表(submission_case 同时存快照与结果, expected_score/status NULL)
    # 默认 legacy，保证生产 3306 行为不变；切到 baseline_v2 前需显式设置并做隔离验证。
    submission_case_schema = _env("JUDGE_SUBMISSION_CASE_SCHEMA", "legacy").strip().lower()
    if submission_case_schema not in ("legacy", "unified"):
        raise ValueError(
            "JUDGE_SUBMISSION_CASE_SCHEMA 只接受 legacy 或 unified，当前=%r"
            % submission_case_schema)
    native_lease_seconds = _int("JUDGE_NATIVE_LEASE_SECONDS", 180)
    native_image_cpp = _env("JUDGE_NATIVE_IMAGE_CPP")
    native_image_c = _env("JUDGE_NATIVE_IMAGE_C")
    native_image_java = _env("JUDGE_NATIVE_IMAGE_JAVA")
    native_image_python = _env("JUDGE_NATIVE_IMAGE_PYTHON")
    native_retry_limit = _int("JUDGE_NATIVE_RETRY_LIMIT", 3)
    native_batch_size = _int("JUDGE_NATIVE_BATCH", 4)
    native_poll_sec = _int("JUDGE_NATIVE_POLL_SEC", 3)
    # 平台题库没有 language_config 表，运行倍率/编译额度由这里给出（与旧 OJ 语义一致）
    native_time_multiplier = float(_env("JUDGE_NATIVE_TIME_MULTIPLIER", "2.0"))
    native_memory_multiplier = float(_env("JUDGE_NATIVE_MEMORY_MULTIPLIER", "2.0"))
    native_compile_budget_sec = _int("JUDGE_NATIVE_COMPILE_BUDGET_SEC", 20)

    # ---------- MySQL（原生队列与终态回写） ----------
    mysql_host = _env("MYSQL_HOST", "127.0.0.1")
    mysql_port = _int("MYSQL_PORT", 3306)
    mysql_user = _env("MYSQL_USER", "web2")
    # 不内置默认口令：必须通过环境变量 MYSQL_PASSWORD 注入（由 db.py 在连接前校验，缺失则明确报错）
    mysql_password = _env("MYSQL_PASSWORD", None)
    mysql_db = _env("MYSQL_DB", "web2")

    # ---------- 沙箱 ----------
    docker_bin = _env("JUDGE_DOCKER", "docker")
    mem_mode = _env("JUDGE_MEM_MODE", "cgroup")        # cgroup | rlimit
    max_cases = _int("JUDGE_MAX_CASES", 64)
    out_limit_bytes = _int("JUDGE_OUT_LIMIT_BYTES", 1024 * 1024)
    timeout_slack = _int("JUDGE_TIMEOUT_SLACK", 5)     # 外层兜底余量(秒)
    # 外层容器额度覆盖编译期和所有测试点；默认给 1.6GB 主机上的平台/MySQL 留足余量。
    container_memory = _env("JUDGE_CONTAINER_MEMORY", "512m").strip()
    container_cpus = float(_env("JUDGE_CONTAINER_CPUS", "1"))
    if not container_memory:
        raise ValueError("JUDGE_CONTAINER_MEMORY 不能为空")
    if container_cpus <= 0:
        raise ValueError("JUDGE_CONTAINER_CPUS 必须大于 0")
    # nsjail 宿主适配开关：留空则由镜像内按语言取默认（WSL2 需 no_pivotroot=1/disable_proc=1）
    nsj_no_pivotroot = _env("JUDGE_NSJ_NO_PIVOTROOT")
    nsj_disable_proc = _env("JUDGE_NSJ_DISABLE_PROC")

    # ---------- 评测预热池（守护容器，stdin 注入，替代每次 docker run） ----------
    pool_enabled = _int("JUDGE_POOL_ENABLED", 1)      # 1=预热池优先，0=回退 bind mount
    pool_size = _int("JUDGE_POOL_SIZE", 1)            # 串行 worker 默认每语言 1 个，避免空池占资源
    # 只预热平台实际开放的语言；Java 没有生产镜像，不再被默认拉起。
    pool_warm_langs = tuple(
        lang.strip().lower()
        for lang in _env("JUDGE_POOL_WARM_LANGS", "cpp,c,python").split(",")
        if lang.strip()
    )
    pool_idle_sec = _int("JUDGE_POOL_IDLE_SEC", 600)  # 空闲回收(秒)，0=不回收
    pool_boot_timeout = _int("JUDGE_POOL_BOOT_TIMEOUT", 15)  # 容器冷启动容忍(秒)，失败快速回退
