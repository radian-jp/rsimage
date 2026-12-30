@echo off
rem Usage: run.bat [file]   (default: the sample files in examples\data)
setlocal
set "RESULT=1"
call "%~dp0..\prepare.bat" || goto end
set "PATH=%~dp0..\native;%PATH%"
set "EXE=%~dp0bin\Release\net10.0\thumbnail.exe"
dotnet build "%~dp0thumbnail.csproj" -c Release -v quiet --nologo
if errorlevel 1 goto end
set "OUT=%~dp0..\out"
if not "%~1"=="" ("%EXE%" "%~1" "%OUT%") else ("%EXE%" "%~dp0..\data\scenery.jpg" "%OUT%" && "%EXE%" "%~dp0..\data\document.pdf" "%OUT%")
set "RESULT=%ERRORLEVEL%"

:end
pause
exit /b %RESULT%
