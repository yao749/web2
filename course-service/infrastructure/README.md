# Infrastructure crate

本 crate 实现 domain 端口。`src/` 包含数据库、安全、存储、导入解析等适配器；Cargo.toml 定义技术依赖。事务、外部连接和实现错误处理在本层维护，禁止把具体实现类型泄漏为领域模型。修改适配器时同步更新对应目录 README 与验证范围。
