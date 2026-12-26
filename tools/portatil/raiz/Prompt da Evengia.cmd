@echo off
rem Abre um prompt com bin\ no PATH (evengia, evengia-editor, evengia-runtime, evengia-mcp).
chcp 65001 >nul
cd /d "%~dp0"
set "PATH=%~dp0bin;%PATH%"
start "Evengia" cmd /k "echo Evengia portátil: evengia --help, evengia-editor, evengia-runtime --projeto exemplos\fase-3d"
