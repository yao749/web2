<#
启动脚本（平台原生部署）

业务机：
  powershell -ExecutionPolicy Bypass -File deploy\start.ps1 -Action up
  powershell -ExecutionPolicy Bypass -File deploy\start.ps1 -Action down
  powershell -ExecutionPolicy Bypass -File deploy\start.ps1 -Action restart
  powershell -ExecutionPolicy Bypass -File deploy\start.ps1 -Action logs

评测机：
  powershell -ExecutionPolicy Bypass -File deploy\start.ps1 -Action worker -BusinessHost 10.0.0.10

worker 直接操作宿主机 Docker，必须原生运行在经安全评审的专用评测机。
旧 OJ 已删除，不再提供 Redis 队列回滚模式。
#>
param(
    [ValidateSet('up', 'down', 'restart', 'logs', 'worker')]
    [string]$Action = 'up',
    [string]$BusinessHost = '127.0.0.1',
    [int]$MysqlPort = 3306,
    [string]$MysqlUser = 'web2',
    [string]$MysqlPassword = $env:MYSQL_PASSWORD,
    [string]$MysqlDb = 'web2',
    [string]$PythonExe = 'D:\python\python.exe'
)

$ErrorActionPreference = 'Stop'
$root = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$envFile = Join-Path $PSScriptRoot '.env'
$envArgs = @()
if (Test-Path $envFile) { $envArgs = @('--env-file', $envFile) }

function Write-Step([string]$msg) {
    Write-Host ("[{0}] {1}" -f (Get-Date -Format 'HH:mm:ss'), $msg) -ForegroundColor Cyan
}

switch ($Action) {
    'up' {
        Write-Step '构建并后台启动平台原生业务栈 ...'
        & docker compose -f (Join-Path $PSScriptRoot 'docker-compose.yml') @envArgs up -d --build
        if ($LASTEXITCODE -ne 0) { throw "compose up 失败，退出码 $LASTEXITCODE" }
        & docker compose -f (Join-Path $PSScriptRoot 'docker-compose.yml') @envArgs ps
    }
    'down' {
        Write-Step '停止并移除业务栈 ...'
        & docker compose -f (Join-Path $PSScriptRoot 'docker-compose.yml') @envArgs down
    }
    'restart' {
        Write-Step '重启业务栈 ...'
        & docker compose -f (Join-Path $PSScriptRoot 'docker-compose.yml') @envArgs down
        & docker compose -f (Join-Path $PSScriptRoot 'docker-compose.yml') @envArgs up -d --build
    }
    'logs' {
        & docker compose -f (Join-Path $PSScriptRoot 'docker-compose.yml') @envArgs logs -f --tail=100
    }
    'worker' {
        if (-not $MysqlPassword) { throw '缺少 MySQL 口令：请传 -MysqlPassword 或先设置环境变量 MYSQL_PASSWORD' }
        Write-Step "启动 judge-worker（平台原生队列，业务机 $BusinessHost）..."
        $env:JUDGE_PLATFORM_NATIVE = '1'
        $env:MYSQL_HOST = $BusinessHost
        $env:MYSQL_PORT = "$MysqlPort"
        $env:MYSQL_USER = $MysqlUser
        $env:MYSQL_PASSWORD = $MysqlPassword
        $env:MYSQL_DB = $MysqlDb
        Push-Location (Join-Path $root 'judge-worker')
        try {
            & $PythonExe worker.py
        } finally {
            Pop-Location
        }
    }
}
