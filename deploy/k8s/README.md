# Kubernetes 部署模板

本目录保存 Kubernetes namespace、配置、存储、服务、入口、HPA 与灰度模板。模板属于迁移期部署材料，必须按当前目标拓扑、机密管理和探针策略复核，不代表已部署或经过容量验证。

禁止将真实密钥提交到 manifest；生产应用前审查 RBAC、NetworkPolicy、持久化、滚动/回滚策略并在测试集群验证。修改资源时更新本 README 与 `../README.md`。