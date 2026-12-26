@echo off
rem Joga o exemplo 2D (exemplos\fase-2d) no runtime: teclado (WASD, Espaço, E, Esc) ou controle.
chcp 65001 >nul
cd /d "%~dp0"
start "" "%~dp0bin\evengia-runtime.exe" --projeto "%~dp0exemplos\fase-2d" %*
