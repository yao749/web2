# 判题 Worker

Python 消费者负责从 MySQL 原生队列接收评测任务，读取提交时冻结的用例快照，调用隔离容器并持久化结果。属于执行平面，不负责平台身份、教学班或考试准入。

> 2026-12-15：旧 OJ 已删除，Redis Stream 消费入口和旧提交/题目/考试数据访问代码已移除。本 worker 仅支持 `JUDGE_PLATFORM_NATIVE=1`；设为 `0` 会明确报错，不再有旧模式回退。

## 组成

- `worker.py`：MySQL 原生队列领取、评测、租约续期、终态回写和进程心跳编排。
- `judge.py`：评测执行适配；预热容器启动握手、单线程 stdout 读取、真实截止时间和故障重建。
- `watchdog.py`：Windows 本机单进程守护入口；判题线程异常退出后自动重建。当前 Windows 后台管道兼容性仍需持续观察，生产 Linux 优先使用 systemd。
- `db.py`、`config.py`：原生队列存储和环境配置。
- `test_native_worker.py`：原生判题链路与沙箱结果协议/权限参数的纯逻辑单测（不连数据库、不跑沙箱）。
- `samples/`、`poc_judge.py`：测试样本和验证入口。
- `logs/`：本机 worker 标准输出、错误日志和 PID；运行数据不提交 Git。
- `requirements.txt`：依赖，仅保留 PyMySQL。

## 平台原生编程题评测

worker 从 `programming_submission` 通过 MySQL `FOR UPDATE SKIP LOCKED` 领取任务，读取提交时快照的 `programming_submission_judge_case`，不读取旧 OJ 的 problem/testcase。

运行要点：

- 语言镜像取 `JUDGE_NATIVE_IMAGE_CPP` / `JUDGE_NATIVE_IMAGE_JAVA` / `JUDGE_NATIVE_IMAGE_PYTHON`，未设置时使用 `judge-<lang>:latest`。
- 时间/内存倍率与编译额度取 `JUDGE_NATIVE_TIME_MULTIPLIER`（默认 2.0）、`JUDGE_NATIVE_MEMORY_MULTIPLIER`（默认 2.0）、`JUDGE_NATIVE_COMPILE_BUDGET_SEC`（默认 20）；平台题库没有 `language_config` 表。
- 预热池和 bind mount 回退共用外层容器限额：`JUDGE_CONTAINER_MEMORY`（默认 `512m`，同时限制 memory-swap）与 `JUDGE_CONTAINER_CPUS`（默认 `1`），适配 1.6GB 业务主机并给平台/MySQL 留余量；如需调整须同时评估编译峰值和整机余量。
- 领取时写入随机租约令牌与到期时间；只有持令牌者能把 `RUNNING` 改成终态并落逐用例明细。
- 原生队列的 `started_at`、`finished_at`、`lease_until` 统一使用 `UTC_TIMESTAMP()`，与 course-service 的 UTC `DATETIME` 口径一致。
- 评测异常不写终态，租约到期后由其他 worker 重领；`attempts` 超过 `JUDGE_NATIVE_RETRY_LIMIT` 的提交会被置 `RE`。
- 原生模式不依赖 Redis 客户端。
- `JUDGE_SUBMISSION_CASE_SCHEMA=legacy`（默认）对应当前双表：`programming_submission_judge_case` 快照 + `programming_submission_case` 结果；`unified` 对应 baseline_v2 单表 `programming_submission_case`，提交时以 `expected_score` + `status=NULL` 冻结快照，判题后按 `case_no` 原地回写。切换前须在隔离库验证。

## 安全边界

沙箱结果必须包含全部且不重复的用例编号、合法状态与非负资源用量，否则整体按 RE 且不计分。nsjail 当前需要 `SYS_ADMIN`；cgroup 模式额外挂载宿主 cgroup 为可写。此配置仍需在专用评测机进行独立隔离审查，不能视为生产安全验收通过。不可信代码不得在业务 API 进程内执行。

## 验证

```bash
cd judge-worker
python -m unittest discover -s . -p test_native_worker.py -v
```

当前原生 worker 纯逻辑测试 **43/43 通过**，评测内核 **29/29 通过**。2026-12-16 已重建三语言镜像并完成真实 Docker 三语言判题 **12/12**；生产队列端到端提交在约 2 秒内领取并原子回写 `WA`，逐用例结果与资源用量均落库。预热池连续 AC/TLE/WA/RE 回归通过，强制杀容器后可自动重建并继续 AC。

Windows 本机使用 `watchdog.py` 时，看门狗与判题线程在同一进程内，避免本机后台子进程标准句柄继承导致的静默退出；生产 Linux 仍按 `deploy/README.md` 使用 systemd 原生进程。专用评测机隔离评审尚未完成，当前 `SYS_ADMIN` 和宿主 cgroup 可写挂载不能视为生产安全验收通过。

2026-12-22 同题多语言：judge.py LANG_SOURCE_FILE 新增 c->main.c；config.py 增加 native_image_c（JUDGE_NATIVE_IMAGE_C），未配置时 worker.native_lang_cfg 让 c 复用 native_image_cpp / judge-cpp:latest 镜像；worker 单测 43/43 通过。生产已部署 judge-cpp:latest 多语言镜像，学生 20260101 对题目 7 的 Python/C/C++ 提交均 AC 100。
