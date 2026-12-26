@echo off
rem Joga o exemplo 3D (exemplos\fase-3d) no runtime: teclado e mouse (WASD, mouse, Espaço, E, Esc) ou controle.
chcp 65001 >nul
cd /d "%~dp0"
start "" "%~dp0bin\evengia-runtime.exe" --projeto "%~dp0exemplos\fase-3d" %*
