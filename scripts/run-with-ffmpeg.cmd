@echo off
rem Cargo runner (see .cargo/config.toml): run the given program with the FFmpeg DLLs on PATH.
setlocal
set "PATH=%~dp0..\third_party\ffmpeg\sdk\bin;%PATH%"
%*
exit /b %ERRORLEVEL%
