# 平台后端镜像：仅包含 Rust 平台与平台静态资源。
FROM rust:1-bookworm AS build
ARG CARGO_BUILD_JOBS=1
WORKDIR /src
COPY course-service/ ./
# 国内构建源：crates.io 完整索引在国内服务器极慢，构建阶段改用 rsproxy 稀疏源。
# 缓存依赖与编译产物，镜像站临时故障或构建重试时无需从零开始。
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    printf '[source.crates-io]\nreplace-with = "rsproxy-sparse"\n[source.rsproxy-sparse]\nregistry = "sparse+https://rsproxy.cn/index/"\n' > /usr/local/cargo/config.toml \
    && CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS} CARGO_NET_RETRY=10 CARGO_HTTP_MULTIPLEXING=false CARGO_HTTP_TIMEOUT=120 \
       cargo build --locked --release --manifest-path Cargo.toml -p course-service-api \
    && cp /src/target/release/course-service /src/course-service

FROM debian:bookworm-slim AS runtime
RUN sed -i 's|http://deb.debian.org/debian|http://mirrors.aliyun.com/debian|g; s|http://deb.debian.org/debian-security|http://mirrors.aliyun.com/debian-security|g' /etc/apt/sources.list.d/debian.sources \
    && apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 python3 python3-pip \
    && pip3 install --no-cache-dir --break-system-packages python-pptx==1.0.2 \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /src/course-service /app/course-service
COPY course-service/static /app/static
COPY course-service/tools/pptx_import.py /app/tools/pptx_import.py
ENV BIND=0.0.0.0:9000 STATIC_DIR=/app/static \
    PPTX_PYTHON=python3 PPTX_IMPORT_SCRIPT=/app/tools/pptx_import.py
EXPOSE 9000
ENTRYPOINT ["/app/course-service"]
