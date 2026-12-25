# Domain crate

`Cargo.toml` 定义纯领域依赖；`src/` 包含平台实体、值对象、规则和端口，详见 `src/README.md`。不得引入 SQL/HTTP 实现。模型与端口变更须核对应用服务和基础设施适配器，并同步目录说明及测试。
