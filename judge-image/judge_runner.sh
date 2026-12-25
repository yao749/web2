#!/bin/sh
# 容器内入口：把评测逻辑交给 python（比对与 JSON 输出更健壮）
exec python3 /usr/local/bin/judge_runner.py
