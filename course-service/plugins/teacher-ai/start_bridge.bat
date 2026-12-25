@echo off
setlocal EnableDelayedExpansion
cd /d "%~dp0"

if not exist "bridge-token.txt" (
  for /f %%i in ('powershell -NoProfile -Command "[guid]::NewGuid().ToString('N')"') do set "BRIDGE_TOKEN=%%i"
  > "bridge-token.txt" echo !BRIDGE_TOKEN!
) else (
  set /p BRIDGE_TOKEN=<"bridge-token.txt"
)

if not defined BRIDGE_TOKEN (
  echo Could not create bridge-token.txt.
  pause
  exit /b 1
)

if "%PORT%"=="" set "PORT=8765"
if "%AI_BASE%"=="" set "AI_BASE=http://127.0.0.1:11434/v1"
if "%AI_MODEL%"=="" set "AI_MODEL=qwen2.5:7b"
if "%BRIDGE_ALLOWED_ORIGINS%"=="" set "BRIDGE_ALLOWED_ORIGINS=http://127.0.0.1:9000,http://localhost:9000"
set "MOCK_ARG="
if /i "%MOCK_AI:~0,1%"=="1" set "MOCK_ARG=--mock-ai"

echo ==========================================
echo Teacher Local Agent Bridge
echo URL   : http://127.0.0.1:%PORT%
echo Token : %BRIDGE_TOKEN%
echo AI    : %AI_BASE%  model=%AI_MODEL%
echo CORS  : %BRIDGE_ALLOWED_ORIGINS%
echo ==========================================
echo Fill the URL and Token into Teacher AI Assistant - Local Agent / Direct mode.
echo Close this window to stop the bridge.
echo.

python "%~dp0agent_bridge.py" ^
  --host 127.0.0.1 --port %PORT% ^
  --token "%BRIDGE_TOKEN%" ^
  --ai-base "%AI_BASE%" --ai-model "%AI_MODEL%" --ai-key "%AI_KEY%" ^
  --skills-dir "%~dp0skills" --workspace "%~dp0workspace" %MOCK_ARG%

if errorlevel 1 (
  echo.
  echo Startup failed: install Python 3 and make sure the "python" command works.
  pause
)
endlocal
