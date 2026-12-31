@echo off
rem Builds rsimage.dll into target\<target>\release. Called from build64.bat.
rem Usage: build.bat <target> [--no-pause] [cargo options]
rem If building turbojpeg-sys fails, set CMAKE_GENERATOR=NMake Makefiles
setlocal
set "TARGET=%~1"

rem Pass the options after the target to cargo, except --no-pause.
rem (%2, %3... cannot be used because they are split at commas)
set "OPTIONS="
for /f "tokens=1*" %%a in ("%*") do set "OPTIONS=%%b"
set "CARGO_OPTIONS=%OPTIONS%"
if defined OPTIONS set "CARGO_OPTIONS=%OPTIONS:--no-pause=%"
if not defined CARGO_HOME set "CARGO_HOME=%USERPROFILE%\.cargo"

rem Do not leave the path of the crates (it contains the user name) in the DLL.
rem This is added to the rustflags in .cargo\config.toml
pushd "%~dp0"
cargo build --release --locked --target %TARGET% --target-dir target --config "target.%TARGET%.rustflags=['--remap-path-prefix=%CARGO_HOME%=cargo']" %CARGO_OPTIONS%
set "RESULT=%ERRORLEVEL%"
popd

setlocal EnableDelayedExpansion
if "!OPTIONS!"=="!CARGO_OPTIONS!" pause
exit /b %RESULT%
