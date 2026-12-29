@echo off
setlocal
cd /d "%~dp0"
if not defined VCToolsInstallDir (
  for /f "usebackq tokens=*" %%i in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSROOT=%%i"
  if not defined VSROOT (
    echo Visual Studio C++ Build Tools not found.
    exit /b 1
  )
)
if not defined VCToolsInstallDir (
  call "%VSROOT%\VC\Auxiliary\Build\vcvars64.bat"
  if errorlevel 1 exit /b 1
)
if not exist out mkdir out
cl /nologo /std:c++20 /Zc:__cplusplus /EHsc /O2 /W4 /DUNICODE /D_UNICODE /D_WIN32_WINNT=0x0A00 /I "%WindowsSdkDir%Include\%WindowsSDKVersion%cppwinrt" /Foout\portal.obj /Feout\arco-portal.exe portal.cpp /link d3d11.lib dxgi.lib dwmapi.lib d3dcompiler.lib windowsapp.lib ole32.lib user32.lib gdi32.lib wtsapi32.lib
if errorlevel 1 exit /b 1
out\arco-portal.exe --self-test
exit /b %errorlevel%
