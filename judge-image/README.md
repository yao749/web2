# 判题隔离镜像

本目录提供 Docker 镜像及容器内判题运行器，用于执行不可信学生代码，不承载平台教学业务。

- `Dockerfile`：镜像构建和工具链。
- `judge_runner.py`、`judge_runner.sh`：容器内运行入口及结果协议。
- `test_judge_runner.py`：运行器测试。2026-12-15 修正 Java 环境断言，与当前默认 `NSJ_DISABLE_PROC=1` 一致；29/29 通过，未重跑真实 Docker 沙箱。

必须核验资源上限、网络隔离、文件挂载和私有测试数据保护；不得直接以特权容器作为生产安全方案。运行器测试不代表容器隔离实测已通过。变更语言、运行参数或协议时同步更新 worker 与本 README。

2026-12-22 新增 C 语言支持：judge_runner.py _LANG_SPECS 增加 c（main.c，gcc -O2 -std=gnu17），Dockerfile cpp 镜像显式安装 g++ gcc；test_judge_runner 增加 C 映射用例 30/30 通过，真实 Docker C/C++ 编译运行通过。
