#!/bin/sh
# 官方 MySQL 镜像的空卷初始化入口；存量卷不会执行本脚本。
set -eu
exec sh /migrations/init.sh
