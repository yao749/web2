<#
打包脚本（阶段 9 · 生产部署与交付）

职责：在开发/构建机上产出可交付物
  1) 平台后端：Rust course-service 测试与 release 构建
  2) 可选 -Docker：构建 web2-course-service / web2-web 两个运行镜像
  3) 平台静态页面随 Rust 服务提供，不再构建旧 Vue OJ 前端

用法：
  powershell -ExecutionPolicy Bypass -File deploy\build.ps1
  powershell -ExecutionPolicy Bypass -File deploy\build.ps1 -Docker
  powershell -ExecutionPolicy Bypass -File deploy\build.ps1 -SkipBackend   # 只构建镜像
#>
param(
    [switch]$Docker,
    [switch]$SkipBackend
)

$ErrorActionPreference = 'Stop'
$root = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))

function Write-Step([string]$msg) {
    Write-Host ("[{0}] {1}" -f (Get-Date -Format 'HH:mm:ss'), $msg) -ForegroundColor Cyan
}

# ---------------- 1. 平台后端 ----------------
if (-not $SkipBackend) {
    Write-Step '校验 Rust 平台后端（测试 + release 构建）...'
    Push-Location (Join-Path $root 'course-service')
    try {
        cargo test --locked
        if ($LASTEXITCODE -ne 0) { throw '平台后端测试失败' }
        cargo build --locked --release -p course-service-api
        if ($LASTEXITCODE -ne 0) { throw '平台后端构建失败' }
    } finally {
        Pop-Location
    }
    Write-Step '平台后端完成 -> course-service\target\release\course-service.exe'
}

# ---------------- 2. 运行镜像（可选） ----------------
if ($Docker) {
    Write-Step '构建运行镜像 web2-course-service / web2-web ...'
    & docker build -f (Join-Path $root 'course-service\Dockerfile') -t web2-course-service:latest $root
    if ($LASTEXITCODE -ne 0) { throw 'course-service 镜像构建失败' }
    & docker build -f (Join-Path $root 'deploy\nginx\Dockerfile') -t web2-web:latest $root
    if ($LASTEXITCODE -ne 0) { throw 'web2-web 镜像构建失败' }
    Write-Step '运行镜像构建完成'
}

Write-Step '打包结束'
