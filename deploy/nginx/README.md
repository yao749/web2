# Nginx 入口配置

保存平台原生反向代理、裸机调试和 TLS 示例配置。旧 OJ 回滚配置已删除，不再提供旧版路由。

| 文件 | 用途 |
| --- | --- |
| `web2.conf` | 默认统一入口。全站反代 `course-service:9000`，`/oj` 重定向 `/programming`，`/oj-api/` 返回 410 |
| `web2-tls.conf.example` | 平台原生拓扑的 TLS 示例 |
| `web2-hardened.conf` | 生产加固入口：HTTPS、安全头、连接数和登录/API/上传限流，配合 `docker-compose.hardened.yml` 使用 |
| `platform-local.conf` | 本机直连 `127.0.0.1:9000` 的调试入口 |
| `Dockerfile` | 默认 `web` 服务入口镜像，仅复制 `web2.conf` |

配置检查必须提供可解析的上游别名，例如：

```bash
docker run --rm --add-host course-service:127.0.0.1 --entrypoint nginx web2-web:post-removal -t
```

直接运行镜像内 `nginx -t` 会因 Compose 服务名 `course-service` 无法解析而失败，这不是配置语法错误。每次路由变更需同步更新 Compose/K8s、服务端路径和本说明，并记录实际验证范围。
