@echo off
rem Builds rsimage.dll into target\<target>\release. Called from build64.bat and build32.bat.
rem Usage: build.bat <target> [--no-pause]
rem If building turbojpeg-sys fails, set CMAKE_GENERATOR=NMake Makefiles
setlocal
set "TARGET=%~1"
if not defined CARGO_HOME set "CARGO_HOME=%USERPROFILE%\.cargo"

rem Do not leave the path of the crates (it contains the user name) in the DLL.
rem This is added to the rustflags in .cargo\config.toml
pushd "%~dp0"
cargo build --release --locked --target %TARGET% --target-dir target --config "target.%TARGET%.rustflags=['--remap-path-prefix=%CARGO_HOME%=cargo']"
set "RESULT=%ERRORLEVEL%"
popd

if /i not "%~2"=="--no-pause" pause
exit /b %RESULT%
