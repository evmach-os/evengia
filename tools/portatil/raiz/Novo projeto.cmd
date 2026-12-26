@echo off
rem Cria um projeto novo a partir do modelo e oferece abrir no editor.
chcp 65001 >nul
setlocal EnableDelayedExpansion
cd /d "%~dp0"
title Evengia - novo projeto
echo.
echo  Evengia - novo projeto
echo  ----------------------
set "nome="
set /p "nome= Nome do projeto: "
if not defined nome set "nome=meu_projeto"
set "padrao=%USERPROFILE%\Documents\Evengia\!nome!"
set "pasta="
set /p "pasta= Pasta (Enter = !padrao!): "
if not defined pasta set "pasta=!padrao!"
set "pasta=!pasta:"=!"
"%~dp0bin\evengia.exe" novo "!pasta!" --nome "!nome!" --mcp-absoluto
if errorlevel 1 (
  echo  Não foi possível criar o projeto.
  pause
  exit /b 1
)
echo.
set "abrir="
set /p "abrir= Abrir no editor agora? (S/n): "
if /i "!abrir!"=="n" exit /b 0
start "" "%~dp0bin\evengia-editor.exe" --projeto "!pasta!"
