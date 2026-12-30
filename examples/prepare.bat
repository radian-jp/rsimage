@echo off
rem Puts rsimage.dll and dav1d.dll into examples\native. Called from run.bat of each sample.
rem Without the Rust tools, copy the two DLLs from the IMV release into examples\native instead:
rem   https://github.com/radian-jp/IMV.Avalonia/releases/latest
setlocal
set "NATIVE=%~dp0native"
if exist "%NATIVE%\rsimage.dll" if exist "%NATIVE%\dav1d.dll" exit /b 0

for %%I in ("%~dp0..") do set "ROOT=%%~fI"
set "TARGET=x86_64-pc-windows-msvc"
where cargo >nul 2>nul || goto missing
where pkg-config >nul 2>nul || goto missing
set "DAV1D_PREFIX="
for /f "usebackq delims=" %%I in (`pkg-config --variable=prefix dav1d 2^>nul`) do set "DAV1D_PREFIX=%%I"
if not defined DAV1D_PREFIX goto missing

echo Building rsimage...
call "%ROOT%\build64.bat" --no-pause || exit /b 1

if not exist "%NATIVE%" mkdir "%NATIVE%"
copy /y "%ROOT%\target\%TARGET%\release\rsimage.dll" "%NATIVE%" >nul || exit /b 1
for %%I in ("%DAV1D_PREFIX%\bin\dav1d.dll") do copy /y "%%~fI" "%NATIVE%" >nul || exit /b 1
exit /b 0

:missing
echo ERROR: rsimage.dll and dav1d.dll were not found.
echo Copy them from the IMV release into "%NATIVE%", or install Rust, pkg-config and dav1d.
echo   https://github.com/radian-jp/IMV.Avalonia/releases/latest
exit /b 1
