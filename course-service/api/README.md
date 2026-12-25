# API crate

`Cargo.toml` 定义 HTTP 服务依赖；`src/` 实现 Axum 路由、提取器、handler 和组合根，详见 `src/README.md`。该层调用 application，不在 handler 内编写 SQL 或复制业务规则。修改接口和启动装配时同步更新本说明及源码目录 README。
