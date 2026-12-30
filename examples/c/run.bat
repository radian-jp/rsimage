@echo off
rem Usage: run.bat [file]   (default: the sample files in examples\data)
setlocal
set "RESULT=1"
call "%~dp0..\prepare.bat" || goto end
set "PATH=%~dp0..\native;%PATH%"
set "EXE=%~dp0bin\thumbnail.exe"
where cl >nul 2>nul && goto build
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
set "VS="
if exist "%VSWHERE%" for /f "usebackq delims=" %%I in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS=%%I"
if not defined VS (echo ERROR: Visual C++ was not found. & goto end)
call "%VS%\VC\Auxiliary\Build\vcvars64.bat" >nul 2>nul
:build
if not exist "%~dp0bin" mkdir "%~dp0bin"
pushd "%~dp0bin"
lib /nologo /def:..\..\..\include\rsimage.def /machine:x64 /out:rsimage.lib >nul && cl /nologo /utf-8 /W4 /O2 /I ..\..\..\include ..\thumbnail.c rsimage.lib /Fe:thumbnail.exe
popd
if errorlevel 1 goto end
set "OUT=%~dp0..\out"
if not "%~1"=="" ("%EXE%" "%~1" "%OUT%") else ("%EXE%" "%~dp0..\data\scenery.jpg" "%OUT%" && "%EXE%" "%~dp0..\data\document.pdf" "%OUT%")
set "RESULT=%ERRORLEVEL%"

:end
pause
exit /b %RESULT%
