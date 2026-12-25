# 多语言评测沙箱镜像：同一 Dockerfile 通过 --build-arg LANG=cpp|java|python 产出不同镜像。
# 外层：Docker（资源/网络限制）；内层：nsjail。nsjail 官方仓库无包，改为源码编译。

# ---------- stage 1: 编译 nsjail ----------
FROM debian:trixie-slim AS nsjail-build
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        git make g++ pkg-config bison flex \
        libprotobuf-dev protobuf-compiler \
        libnl-route-3-dev libnl-3-dev \
        libseccomp-dev ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN git clone --depth 1 https://github.com/google/nsjail.git /src \
    && cd /src && make -j"$(nproc)"

# ---------- stage 2: 运行镜像 ----------
FROM debian:trixie-slim
ARG LANG=cpp
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        time \
        python3 \
        ca-certificates \
        libprotobuf32t64 \
        libnl-route-3-200 \
        libseccomp2 \
    && case "$LANG" in \
         cpp)    apt-get install -y --no-install-recommends g++ gcc ;; \
         java)   apt-get install -y --no-install-recommends openjdk-21-jdk-headless ;; \
         python) : ;; \
         *) echo "未知 LANG=$LANG" >&2; exit 1 ;; \
       esac \
    && rm -rf /var/lib/apt/lists/*

COPY --from=nsjail-build /src/nsjail /usr/local/bin/nsjail
COPY judge_runner.sh /usr/local/bin/judge_runner.sh
COPY judge_runner.py /usr/local/bin/judge_runner.py
RUN chmod +x /usr/local/bin/nsjail /usr/local/bin/judge_runner.sh /usr/local/bin/judge_runner.py

# 目标语言：judge_runner.py 据此选择源文件名/编译/运行命令（worker 也会以 -e JUDGE_LANG 覆盖）
ENV JUDGE_LANG=${LANG}

# 容器内以 root 启动（nsjail 需要建 namespace），nsjail 内部降权到 nobody。
ENTRYPOINT ["/usr/local/bin/judge_runner.sh"]
