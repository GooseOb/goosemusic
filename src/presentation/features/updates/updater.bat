@echo off
setlocal
set "OLD=%~1"
set "NEW=%~2"
:wait
tasklist /FI "PID eq {PID}" 2>NUL | findstr {PID} >NUL
if %errorlevel% == 0 ( timeout /t 1 /nobreak >NUL & goto wait )
move /Y "%NEW%" "%OLD%"
if errorlevel 1 exit /b 1
start "" "%OLD%"
