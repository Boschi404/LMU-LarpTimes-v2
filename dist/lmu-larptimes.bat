@echo off
rem LMU LarpTimes launcher (R-08): runs the built binary with all arguments.
pushd "%~dp0.."
if not exist "target\release\lmu-larptimes.exe" (
    echo [lmu-larptimes] binary not found: target\release\lmu-larptimes.exe
    echo Build it first:  cargo build --release
    popd
    exit /b 1
)
target\release\lmu-larptimes.exe %*
set EXITCODE=%ERRORLEVEL%
popd
exit /b %EXITCODE%
