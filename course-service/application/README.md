# Application crate

`Cargo.toml` 定义应用层依赖；`src/` 实现课程平台用例，详见 `src/README.md`。只能通过领域端口访问外部能力，不直接依赖基础设施或 HTTP 框架。教师编程访问统一由 `PlatformCapabilityService::has_programming_access` 表达，必须同时具备信息技术学科资格和 programming 能力；页面、旧 OJ 入口不得自行复制判断。修改用例行为、资格/权限规则时同步维护源码目录说明和相关测试。
