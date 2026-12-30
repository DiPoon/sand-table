@echo off
chcp 65001 >nul
setlocal

rem ============================================================
rem  더블클릭하면 서버를 켜고 브라우저로 게임을 엽니다.
rem  아래의 값은 메모장으로 이 파일을 열어 고칠 수 있습니다.
rem ============================================================

rem 어느 판인가: europe(유럽, 나라 열), north-africa(전역 하나, 프랑스 대 이탈리아), duel(대칭 지도, 둘),
rem generated(생성 지도, 둘), lifeline(보급을 해 보는 작은 지도), sample(가장 작은 지도)
set "SCENARIO=europe"

rem 판의 번호. 바꾸면 새 판을 시작하고, 되돌리면 하던 판을 잇습니다.
set "GAME=1"

rem 새 판의 시드(수). 비워 두면 판마다 다릅니다. 하던 판은 처음의 시드를 그대로 씁니다.
set "SEED="

rem 판의 기록을 남길 폴더. 이 묶음의 밖에 두어야 새 묶음으로 바꿔도 하던 판이 남습니다.
set "SAVES=%LOCALAPPDATA%\sandtable"

rem 서버의 포트(1024~65535).
set "PORT=8470"

rem ============================================================
rem  여기부터는 고치지 않아도 됩니다.
rem ============================================================

cd /d "%~dp0"
if not exist sandtable-server.exe goto packed
if not exist version.txt goto packed
for /f "tokens=1,2" %%a in (version.txt) do set "BUNDLE_%%a=%%b"
title sandtable %SCENARIO% %GAME%

rem 규칙의 버전이 다르면 앞의 기록을 읽지 못하므로 폴더를 나눕니다.
set "STATE=%SAVES%\v%BUNDLE_sim%-%SCENARIO%-%GAME%"
set "LOG=%STATE%\server.log"
set "SEED_OPTION="
if defined SEED set "SEED_OPTION=--seed %SEED%"

powershell -NoProfile -Command "try { (New-Object Net.Sockets.TcpClient).Connect('127.0.0.1', %PORT%) } catch { exit 0 }; exit 1"
if errorlevel 1 goto taken

if not exist "%STATE%" mkdir "%STATE%"
if not exist "%STATE%" goto nowhere

echo.
echo  sandtable  %SCENARIO%, 판 %GAME%   [%BUNDLE_date%, 커밋 %BUNDLE_commit%]
echo.
echo  곧 브라우저가 열립니다. 열리지 않으면 http://127.0.0.1:%PORT%/ 로 들어가세요.
echo  이 창이 서버입니다. 그만하려면 이 창을 닫으세요. 하던 판은 남아 있습니다.
echo  판의 기록: %STATE%
echo.

rem 서버가 받기 시작하면 브라우저를 엽니다.
start "" /b powershell -NoProfile -Command "foreach ($i in 1..60) { try { (New-Object Net.Sockets.TcpClient).Connect('127.0.0.1', %PORT%); Start-Process 'http://127.0.0.1:%PORT%/'; break } catch { Start-Sleep -Milliseconds 300 } }"

sandtable-server.exe --addr 127.0.0.1:%PORT% --data data --web client\dist --scenario %SCENARIO% --state-dir "%STATE%" %SEED_OPTION% 2>"%LOG%"
if errorlevel 1 goto failed
exit /b 0

:packed
echo.
echo  압축을 먼저 풀어 주세요. 받은 zip을 오른쪽 클릭하고 "압축 풀기"를 누른 다음,
echo  풀린 폴더 안의 sandtable.cmd를 더블클릭합니다.
goto stop

:taken
echo.
echo  포트 %PORT%을 이미 다른 것이 쓰고 있습니다.
echo  앞서 켠 sandtable 창이 있으면 닫고 다시 켜세요. 없으면 이 파일의 PORT를 바꾸세요.
goto stop

:nowhere
echo.
echo  판의 기록을 남길 폴더를 만들지 못했습니다: %STATE%
echo  이 파일의 SAVES를 바꾸세요.
goto stop

:failed
echo.
type "%LOG%"
echo.
echo  서버가 멈췄습니다. 까닭은 위에 있고, 같은 글이 %LOG% 에 남아 있습니다.
echo  하던 판을 읽지 못한 것이면 이 파일의 GAME을 다른 수로 바꿔 새 판을 시작하세요.

:stop
echo.
pause
exit /b 1
