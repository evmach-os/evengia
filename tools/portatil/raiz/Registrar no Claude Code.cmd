@echo off
rem Registra o servidor MCP da Evengia no Claude Code (escopo do usuário), se o `claude` existir.
chcp 65001 >nul
setlocal EnableDelayedExpansion
cd /d "%~dp0"
title Evengia - registrar no Claude Code
set "padrao=%~dp0exemplos\fase-3d"
echo.
echo  Registra o servidor MCP "evengia" no Claude Code, apontando para um projeto.
set "pasta="
set /p "pasta= Pasta do projeto (Enter = !padrao!): "
if not defined pasta set "pasta=!padrao!"
set "pasta=!pasta:"=!"
set "cmdline=claude mcp add --scope user evengia -- "%~dp0bin\evengia-mcp.exe" --projeto "!pasta!""
echo.
echo  Comando:
echo    !cmdline!
echo.
where claude >nul 2>nul
if errorlevel 1 (
  echo  O Claude Code (claude) não foi encontrado no PATH. Instale-o e rode o comando acima,
  echo  ou rode este atalho de novo.
  pause
  exit /b 1
)
claude mcp add --scope user evengia -- "%~dp0bin\evengia-mcp.exe" --projeto "!pasta!"
if errorlevel 1 (
  echo  O registro falhou (se já existe um servidor "evengia", remova com: claude mcp remove --scope user evengia^).
) else (
  echo  Pronto: abra o Claude Code e use /mcp para ver o servidor "evengia".
)
pause
