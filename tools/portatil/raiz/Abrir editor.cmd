@echo off
rem Abre o editor da Evengia num exemplo, noutra pasta de projeto ou sem projeto.
chcp 65001 >nul
setlocal EnableDelayedExpansion
cd /d "%~dp0"
title Evengia - abrir o editor
echo.
echo  Evengia - abrir o editor
echo  ------------------------
set n=0
for /d %%D in ("exemplos\*") do (
  if exist "%%D\projeto.evengia.ron" (
    set /a n+=1
    set "proj!n!=%%~fD"
    echo    !n!^) exemplo %%~nxD
  )
)
echo    P^) outra pasta de projeto
echo    V^) editor sem projeto (Arquivo ^> Abrir / Novo)
echo.
set "esc="
set /p "esc= Escolha e Enter: "
if not defined esc goto :invalida
if /i "!esc!"=="V" (
  start "" "%~dp0bin\evengia-editor.exe"
  exit /b 0
)
if /i "!esc!"=="P" (
  set "pasta="
  set /p "pasta= Pasta do projeto (a que tem projeto.evengia.ron): "
  if not defined pasta goto :invalida
  start "" "%~dp0bin\evengia-editor.exe" --projeto "!pasta:"=!"
  exit /b 0
)
if defined proj!esc! (
  start "" "%~dp0bin\evengia-editor.exe" --projeto "!proj%esc%!"
  exit /b 0
)
:invalida
echo  Opção inválida.
pause
exit /b 1
