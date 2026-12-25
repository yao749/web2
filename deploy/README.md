# 部署与交付

> 文档状态（2026-12-15）：旧 Java OJ、Vue OJ 前端和 Redis Stream 判题模式已从源码树删除。当前只支持**平台原生部署**：Nginx + Rust course-service + MySQL，判题由专用评测机上的原生 worker 消费 MySQL 队列。旧版不再提供配置级回滚；历史证据见 `docs/audit/`。
>
> 本地源码删除和隔离验证不代表生产部署、数据表清理或停服已经执行。生产变更仍须单独审批、备份和验收。

## 目录职责

- `docker-compose.yml`、`.env.example`：平台原生编排。
- `nginx/`：统一入口、裸机网关和 TLS 示例；`Dockerfile` 是默认前端入口镜像。
- `k8s/`：平台原生 Deployment、Service、存储、Ingress、HPA 与灰度清单。
- `monitoring/`：Prometheus blackbox 健康探测与平台告警。
- `build.ps1`、`start.ps1`：构建和启动入口；执行前核验副作用。
- `init-db.sh`、`../course-service/migrations/init.sh`：仅新空卷首次初始化时先导入历史 `sql/schema.sql` 基线，再按 manifest 顺序建立账本并执行 0001～0047；不依赖镜像内 Python。已有卷不自动重放，存量库仍用 `migrate.py` 审计与审批。
- `../judge-worker/`：专用评测机原生进程，仅消费 MySQL 原生队列。

## 一、部署形态：业务机与评测机分离

```text
业务机
  Nginx :9005
    └── 全部请求反代 course-service:9000
          ├── 平台页面与 /api/*（Rust）
          ├── /programming 与 /api/*/programming/*（原生 OJ）
          ├── /oj、/oj/ → 302 /programming
          └── /oj-api/* → 410 Gone
  MySQL :3306（平台与原生判题队列唯一数据源）

评测机（可水平扩展）
  judge-worker（仅原生模式）
    └── Docker 沙箱镜像 judge-cpp/java/python
```

- 默认 Compose 服务只有 `mysql`、`course-service`、`web`。
- Redis 仅在 `cache` profile 下启动，用于可选课程版本协调；判题不依赖 Redis。
- worker 必须直接调用宿主机 Docker daemon，并挂载宿主机临时目录，因此仍以专用评测机原生进程运行，不放入业务容器。
- 后端不再提供 `/oj-api` 代理或旧 OJ 页面；直接访问后端旧路径返回 404，经过 Nginx 的 `/oj-api` 返回 410。

## 二、前置条件

| 组件 | 版本 | 说明 |
| --- | --- | --- |
| Docker / Docker Compose | 24+ / v2+ | 业务机和评测机均需 |
| Rust | 1.x | 构建平台后端；镜像内完成 release 构建 |
| Python（评测机） | 3.9+ | 安装 `judge-worker/requirements.txt` |

默认平台不再需要 Node.js 或 Java 构建旧 OJ 前端/后端。

## 三、业务机部署

```powershell
cd deploy
copy .env.example .env          # 必须设置数据库口令、JWT_SECRET、PLATFORM_INTERNAL_KEY
powershell -ExecutionPolicy Bypass -File start.ps1 -Action up
# 浏览器打开 http://<业务机IP>:9005/
```

等价原生命令：

```bash
cd deploy
cp .env.example .env
docker compose --env-file .env up -d --build
```

默认镜像目标：

- `course-service/Dockerfile`：Rust 二进制 + 平台静态资源，不含旧 OJ。
- `deploy/nginx/Dockerfile`：Nginx 统一反代，不直接复制平台 HTML，避免绕过服务端鉴权。

首次初始化空数据卷时，Compose 会挂载 `sql/schema.sql`。**存量数据库禁止把初始化脚本当作迁移工具**，必须先使用 `course-service/tools/migrate.py` 预检并执行 `0001～0047` 迁移链。迁移账本、启动校验和失败门禁见 `course-service/migrations/README.md`。

### 裸机部署

```powershell
cd course-service
cargo build --locked --release -p course-service-api
# 配置 DATABASE_URL、JWT_SECRET、BIND、STATIC_DIR、UPLOAD_ROOT 等后启动 target/release/course-service
```

Nginx 使用 `deploy/nginx/platform-local.conf`，全部请求反代 `http://127.0.0.1:9000`。

### TLS 与安全头（生产必读）

生产必须有 TLS。可以选择前置 LB 终止 TLS，或使用 `nginx/web2-tls.conf.example` 由 Nginx 终止。登录凭据和会话 cookie 不得明文过公网。

- Nginx 模板覆盖 `X-Forwarded-For` 为 `$remote_addr`，不信任客户端伪造链。
- 上传请求体上限为 `300m`，流式上传仍有应用层类型、大小和完整性校验。
- 安全头包括 `X-Content-Type-Options`、`X-Frame-Options: DENY`、`Referrer-Policy` 和 CSP；HSTS 仅由 HTTPS 模板下发。
- 上线前按 `docs/安全优化方案.md` 第五节逐项实测，不以配置文件存在替代验收。
- 公网加固入口使用 `docker-compose.hardened.yml` 覆盖 `nginx/web2-hardened.conf`，启用 HTTPS、安全头、连接数限制和登录/API/上传限流。证书、防火墙和验收步骤见 `安全加固部署说明.md`；默认 Compose 不受影响。

### 关键环境变量（平台后端）

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `DATABASE_URL` 或 `MYSQL_HOST/PORT/DB/USER/PASSWORD` | 见代码 | MySQL 连接；口令必须显式注入 |
| `JWT_SECRET` | 无安全默认值 | 生产必须设置高强度随机值 |
| `BIND` | `127.0.0.1:9000` | 容器中设为 `0.0.0.0:9000` |
| `STATIC_DIR` | `./static` | 平台静态资源 |
| `UPLOAD_ROOT` | `./data/course-uploads` | 课件正式目录 |
| `UPLOAD_TEMP_DIR` | 临时目录 | 流式上传临时目录，应与正式目录同文件系统 |
| `COURSE_CACHE_REDIS_URL` | 空 | 可选课程版本协调；空时使用进程内 TTL |
| `PLATFORM_INTERNAL_KEY` | 无 | 平台内部接口密钥，仅服务端持有 |

`WEB2_LEGACY_OJ_ENABLED`、`OJ_ORIGIN`、`OJ_FRONTEND_DIR` 已移除，设置后不再产生作用。`.env` 已被 Git 忽略；Compose 对缺失的必需变量直接拒绝启动。不要把真实口令、JWT 密钥或内部密钥提交到仓库。

## 四、评测机部署

### 构建沙箱镜像

```bash
cd judge-image
docker build --build-arg LANG=cpp    -t judge-cpp:latest    .
docker build --build-arg LANG=java   -t judge-java:latest   .
docker build --build-arg LANG=python -t judge-python:latest .
```

真实 Docker 多语言验收已在隔离环境完成 **12/12**：C++ 覆盖 AC/WA/CE/TLE/MLE/RE，Java 覆盖 AC/CE，Python 覆盖 AC/WA/语法错误 RE/运行时异常 RE。证据见 `docs/audit/docker-sandbox-validation-2026-12-14.md`。

### 安装依赖并启动原生 worker

```bash
pip install -r judge-worker/requirements.txt
export MYSQL_HOST=10.0.0.10 MYSQL_PORT=3306 MYSQL_DB=web2
export MYSQL_USER=web2 MYSQL_PASSWORD=...
export JUDGE_PLATFORM_NATIVE=1
# 按目标数据库实际模式显式选择，不能凭环境猜测：
export JUDGE_SUBMISSION_CASE_SCHEMA=legacy   # 或 unified
python judge-worker/worker.py
```

Windows 启动入口固定使用原生模式：

```powershell
powershell -ExecutionPolicy Bypass -File deploy\start.ps1 -Action worker -BusinessHost 10.0.0.10
```

`JUDGE_PLATFORM_NATIVE=0` 现在会明确报错，不再回退到 Redis Stream。原生队列通过 `FOR UPDATE SKIP LOCKED` 领取租约，读取提交时冻结的 `programming_submission_judge_case`，并以租约令牌 + `RUNNING` 状态约束终态回写。不得让两个消费者同时处理同一提交。

### 生产用 systemd（Linux 评测机）

```ini
[Unit]
Description=Web2 Native Judge Worker
After=network-online.target docker.service
Requires=docker.service

[Service]
WorkingDirectory=/opt/web2/judge-worker
Environment=MYSQL_HOST=10.0.0.10
Environment=MYSQL_PORT=3306
Environment=MYSQL_DB=web2
Environment=MYSQL_USER=web2
Environment=JUDGE_PLATFORM_NATIVE=1
Environment=JUDGE_SUBMISSION_CASE_SCHEMA=legacy
Environment=JUDGE_MEM_MODE=cgroup
EnvironmentFile=/etc/web2/judge-worker.env
ExecStart=/usr/bin/python3 /opt/web2/judge-worker/worker.py
Restart=always
RestartSec=3
User=web2judge
SupplementaryGroups=docker

[Install]
WantedBy=multi-user.target
```

口令放在权限 600 的 EnvironmentFile 中。加入 `docker` 组等价于拥有 daemon 访问权限，因此 worker 只能部署在经隔离评审的专用评测机。

### 宿主机适配开关

| 变量 | 默认 | 说明 |
| --- | --- | --- |
| `JUDGE_PLATFORM_NATIVE` | `1` | 仅允许 `1`；`0` 明确报错 |
| `JUDGE_SUBMISSION_CASE_SCHEMA` | `legacy` | 必须与目标表结构一致：`legacy` 或 `unified` |
| `JUDGE_MEM_MODE` | `cgroup` | `cgroup` 量 RSS；资源紧张时可用 `rlimit` |
| `JUDGE_NSJ_NO_PIVOTROOT` | 镜像内按语言默认 | WSL2 需要 `1` |
| `JUDGE_NSJ_DISABLE_PROC` | 镜像内按语言默认 | WSL2 需要 `1` |
| `JUDGE_POOL_ENABLED` | 镜像配置 | 预热池路径尚未完成生产验收 |
| `JUDGE_SHARD_INDEX` / `JUDGE_SHARD_COUNT` | `0` / `1` | 多 worker 分片扫描 |

WSL2 内核拒绝 nsjail 重挂载 `/proc` 子树，镜像内默认使用 `--no_pivotroot --disable_proc`；Java 追加 `-Xlog:disable` 抑制 JVM cgroup 告警污染 stdout。真实 Linux 服务器需复核 cgroup 委托、只读根文件系统和 `SYS_ADMIN` 权限。

## 五、验证

```bash
curl -fsS http://<业务机IP>/api/health
curl -fsS http://<业务机IP>/programming
curl -i http://<业务机IP>/oj-api/health   # 预期 410
curl -i http://<业务机IP>/oj               # 预期 302 到 /programming
docker compose -f deploy/docker-compose.yml config --quiet
```

- `course-service/tools/verify_migration_chain.py`：独立 `127.0.0.1:3311` 完整迁移链和核心 HTTP 回归。
- `course-service/tools/verify_native_oj_replacement.py`：旧 Java OJ 不启动时验证原生 OJ API、MySQL 租约、快照和终态回写；沙箱执行结果为确定性测试替身。
- `course-service/tools/verify_docker_sandbox.py`：真实 Docker 编译运行与多状态判题。
- `course-service/tools/verify_legacy_queue.py`：历史 Redis 排空证据脚本；旧 worker 删除后不可原样复跑，仅保留作历史记录。

生产 Kubernetes API 校验、完整 E2E、灰度、备份恢复和停服审批仍需单独完成。

## 六、备份

平台数据以 MySQL 为事实源。生产备份必须包含：

1. 全库一致性备份及校验和。
2. 课件共享存储快照或对象存储版本清单。
3. 配置、迁移账本、镜像版本和发布记录的只读归档。
4. 隔离恢复演练和关键业务抽查记录。

删除旧源码前的压缩包位于 `backup/legacy-oj-removal-20261215/`，仅用于审计与紧急恢复，不接入当前运行链路。敏感备份需加密并限制访问。

## 七、监控告警

当前配置使用 blackbox_exporter 探测平台健康接口，不抓取旧 Java Actuator：

| 文件 | 用途 |
| --- | --- |
| `prometheus.yml` | 探测 `course-service:9000/api/health` 和 `web/api/health` |
| `web2-alerts.yml` | `Web2PlatformDown` 与 `Web2PlatformSlow` |

```bash
promtool check rules deploy/monitoring/web2-alerts.yml
prometheus --config.file=deploy/monitoring/prometheus.yml
```

生产还需补充数据库连接池、原生队列积压、worker 心跳、判题失败率和容器资源指标。

## 八、Kubernetes 编排与灰度

清单位于 `deploy/k8s/`，按文件名顺序 apply：

| 清单 | 内容 |
| --- | --- |
| `00-namespace.yaml` | 命名空间 `web2` |
| `10-config.yaml` | 平台 ConfigMap 与 Secret |
| `15-storage-pvc.yaml` | 课件共享 PVC（RWX，50Gi） |
| `20-backend.yaml` | `web2-platform` Deployment + Service `course-service:9000` |
| `30-frontend.yaml` | 反代 Deployment + Service `web` |
| `40-ingress.yaml` | Ingress，转发到 Service `web` |
| `50-hpa.yaml` | 平台与前端 HPA |
| `60-backend-canary.yaml` | `web2-platform-canary`，默认 0 副本 |

当前只完成 YAML 结构解析；本机没有 Kubernetes 集群，**尚未进行真实 API 校验或部署**。

灰度流程：将 canary 镜像更新为已验收版本 → 缩放到 1 副本 → 验证登录、课件、考试、提交、判题和成绩 → 通过后升级稳定版并缩回 0；失败直接缩回 0。稳定版和 canary 共用 `service: course-service` 标签。

判题 worker 不进入集群，继续按评测机 systemd 方式部署。
