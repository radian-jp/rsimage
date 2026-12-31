@echo off
rem Puts the DLLs into examples\native and checks that rsimage.dll can encode images.
rem Called from run.bat of each sample.
call "%~dp0..\prepare.bat" || exit /b 1
findstr /m /c:"rsimage_encode_memory" "%~dp0..\native\rsimage.dll" >nul && exit /b 0
echo ERROR: rsimage.dll in examples\native is too old to encode images.
echo Delete the DLLs in examples\native and run this again to build them.
exit /b 1
