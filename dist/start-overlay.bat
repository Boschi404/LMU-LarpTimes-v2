@echo off
rem Convenience launcher: overlay only (transparent always-on-top window).
pushd "%~dp0.."
if not exist "target\release\lmu-larptimes.exe" (
    echo [lmu-larptimes] binary not found - run cargo build --release first
    popd
    exit /b 1
)
target\release\lmu-larptimes.exe overlay %*
set EXITCODE=%ERRORLEVEL%
popd
exit /b %EXITCODE%
