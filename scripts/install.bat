@echo off
setlocal EnableExtensions DisableDelayedExpansion

set "SCRIPT_DIR=%~dp0"
set "ROOT=%SCRIPT_DIR%.."

set "YES=0"
set "SKIP_BUILD=0"
set "HELP=0"
set "NO_PAUSE=0"
set "VERBOSE=0"

:parse
if "%~1"=="" goto :parsed
if /I "%~1"=="--no-pause" (
  set "NO_PAUSE=1"
  shift
  goto :parse
)
if /I "%~1"=="--yes" (
  set "YES=1"
  shift
  goto :parse
)
if /I "%~1"=="--skip-build" (
  set "SKIP_BUILD=1"
  shift
  goto :parse
)
if /I "%~1"=="--verbose" (
  set "VERBOSE=1"
  shift
  goto :parse
)
if /I "%~1"=="--help" (
  set "HELP=1"
  shift
  goto :parse
)
echo error: unknown flag: %~1 1>&2
exit /b 2
:parsed

if "%HELP%"=="1" (
  echo Usage: scripts\install.bat [--yes] [--skip-build] [--no-pause] [--verbose] [--help]
  echo.
  echo Build the Rovue CLI and run optional install steps.
  echo.
  echo Flags:
  echo   --yes         Accept the default Yes for every prompt.
  echo   --skip-build  Skip the cargo build step.
  echo   --no-pause    Do not wait for a key before the window closes.
  echo   --verbose     Restore the environment block and live tool output.
  echo   --help        Print this usage and exit 0.
  exit /b 0
)

pushd "%ROOT%" || exit /b 1

rem One capture file per run: two instances of the script must not write to
rem the same file.
set "TMPF=%TEMP%\rovue_out_%RANDOM%.txt"

set "VERSION="
for /f "usebackq tokens=2 delims== " %%a in (`findstr /R /C:"^version = " Cargo.toml`) do (
  if not defined VERSION set "VERSION=%%~a"
)
if not defined VERSION (
  echo error: could not read version from Cargo.toml 1>&2
  popd
  exit /b 1
)

echo rovue %VERSION%
if not "%VERBOSE%"=="1" goto :afterenv
echo.
echo environment
call :getver cargo
echo   cargo     %VER%
call :getver rustc
echo   rustc     %VER%
call :getver node
echo   node      %VER%
call :getver npm
echo   npm       %VER%
call :getver code
echo   code      %VER%
:afterenv

set "BIN="
if exist "target\release\rovue.exe" set "BIN=target\release\rovue.exe"

echo.
echo   building the cli
if "%SKIP_BUILD%"=="0" (
  call :do_build
) else (
  call :use_existing_binary
)
echo.
set "LABEL=install the cli on PATH"
if not defined BIN goto :step1_failbin
if not exist "%BIN%" goto :step1_failbin
goto :step1_ok
:step1_failbin
echo     failed  binary not found
set "STATUS1=failed"
set "DETAIL1=binary not found"
goto :step1_done
:step1_ok
call :ask "%LABEL%"
if "%DOIT%"=="0" (
echo     skipped
set "STATUS1=skipped"
set "DETAIL1="
  goto :step1_done
)
if defined CARGO_HOME (
  set "DESTDIR=%CARGO_HOME%\bin"
) else if defined USERPROFILE (
  set "DESTDIR=%USERPROFILE%\.cargo\bin"
) else (
  set "DESTDIR=%HOME%\.cargo\bin"
)
if not exist "%DESTDIR%" mkdir "%DESTDIR%"
for %%F in ("%BIN%") do set "BINNAME=%%~nxF"
set "DESTBIN=%DESTDIR%\%BINNAME%"
copy /Y "%BIN%" "%DESTBIN%" >nul
set "DISP=%DESTBIN:\=/%"
echo     ok      %DISP%
set "STATUS1=ok"
set "DETAIL1=%DISP%"
:step1_done

echo.
set "LABEL=build the roblox studio plugin"
if not exist "%BIN%" goto :step2_failbin
goto :step2_ok
:step2_failbin
echo     failed  binary not found
set "STATUS2=failed"
set "DETAIL2=binary not found"
goto :step2_done
:step2_ok
call :ask "%LABEL%"
if "%DOIT%"=="0" (
echo     skipped
set "STATUS2=skipped"
set "DETAIL2="
  goto :step2_done
)
if not exist "build" mkdir "build"
if "%VERBOSE%"=="1" goto :step2_verbose
call "%BIN%" build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model >"%TMPF%" 2>&1
call :capturerc
if not "%RC%"=="0" call :printcaptured "%TMPF%"
goto :step2_check
:step2_verbose
call "%BIN%" build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model
call :capturerc
:step2_check
if "%RC%"=="0" (
echo     ok      build/rovue-roblox-plugin.rbxm
set "STATUS2=ok"
set "DETAIL2=build/rovue-roblox-plugin.rbxm"
) else (
echo     failed  %RC%
set "STATUS2=failed"
set "DETAIL2=%RC%"
)
:step2_done
echo.
set "LABEL=install the roblox studio plugin"
if not defined BIN goto :step3_failbin
if not exist "%BIN%" goto :step3_failbin
goto :step3_ok
:step3_failbin
echo     failed  binary not found
set "STATUS3=failed"
set "DETAIL3=binary not found"
goto :step3_done
:step3_ok
call :ask "%LABEL%"
if "%DOIT%"=="0" (
echo     skipped
set "STATUS3=skipped"
set "DETAIL3="
  goto :step3_done
)
if not exist "build\rovue-roblox-plugin.rbxm" (
  if not exist "build" mkdir "build"
  call "%BIN%" build --path plugin/src --output build/rovue-roblox-plugin.rbxm --target model >"%TMPF%" 2>&1
  call :capturerc
  if not "%RC%"=="0" (
    call :printcaptured "%TMPF%"
    echo     failed  %RC%
    set "STATUS3=failed"
    set "DETAIL3=%RC%"
    goto :step3_done
  )
)
if not defined LOCALAPPDATA goto :step3_unknown
set "STUDIO_DIR=%LOCALAPPDATA%\Roblox\Plugins"
if not exist "%STUDIO_DIR%" mkdir "%STUDIO_DIR%"
copy /Y "build\rovue-roblox-plugin.rbxm" "%STUDIO_DIR%\Rovue.rbxm" >nul
if errorlevel 1 goto :step3_copyfail
rem An earlier version of this script installed the model under its long name.
rem Studio would load both copies, so the old one is removed.
if exist "%STUDIO_DIR%\rovue-roblox-plugin.rbxm" del "%STUDIO_DIR%\rovue-roblox-plugin.rbxm" >nul 2>&1
rem The XML flavour of the same plugin is a second copy: Studio loads every
rem model in that folder, so it would show up as a second Rovue plugin.
if exist "%STUDIO_DIR%\Rovue.rbxmx" del "%STUDIO_DIR%\Rovue.rbxmx" >nul 2>&1
set "DISP=%STUDIO_DIR%\Rovue.rbxm"
set "DISP=%DISP:\=/%"
echo     ok      %DISP%
echo     note    restart roblox studio to load the plugin
set "STATUS3=ok"
set "DETAIL3=%DISP%"
goto :step3_done
:step3_copyfail
echo     failed  copy failed
set "STATUS3=failed"
set "DETAIL3=copy failed"
goto :step3_done
:step3_unknown
echo     ok      build/rovue-roblox-plugin.rbxm
set "STATUS3=ok"
set "DETAIL3=build/rovue-roblox-plugin.rbxm"
echo     note    import build/rovue-roblox-plugin.rbxm into roblox studio
goto :step3_done
:step3_done
echo.
where npm >nul 2>&1
if errorlevel 1 (
echo     failed  npm not found
set "STATUS4=failed"
set "DETAIL4=npm not found"
  goto :step4_done
)
set "LABEL=build the vs code extension"
call :ask "%LABEL%"
if "%DOIT%"=="0" (
echo     skipped
set "STATUS4=skipped"
set "DETAIL4="
  goto :step4_done
)
pushd "editors\vscode"
set "LICENSE_EXISTED=0"
set "README_EXISTED=0"
if exist "LICENSE" set "LICENSE_EXISTED=1"
if exist "README.md" set "README_EXISTED=1"
copy /Y "%ROOT%\LICENSE" "LICENSE" >nul
powershell -NoProfile -Command "$src = Get-Content -Raw '%ROOT%\README.md'; $src = [regex]::Replace($src, '<img[^>]*>', ''); $lines = $src -split '\r?\n'; $lines = $lines | Where-Object { $_ -notmatch '\.svg' }; [System.IO.File]::WriteAllText('%ROOT%\editors\vscode\README.md', ($lines -join [Environment]::NewLine))"
set "RC=0"
if "%VERBOSE%"=="1" goto :step4_verbose
call npm ci >"%TMPF%" 2>&1
call :capturerc
if not "%RC%"=="0" goto :step4_ci_failed
goto :step4_afterci
:step4_ci_failed
call :printcaptured "%TMPF%"
call npm install >"%TMPF%" 2>&1
call :capturerc
if not "%RC%"=="0" call :printcaptured "%TMPF%"
goto :step4_afterci
goto :step4_afterci
:step4_verbose
call npm ci
call :capturerc
if not "%RC%"=="0" (
  call npm install
  call :capturerc
)
:step4_afterci
if not "%RC%"=="0" goto :step4_skipcompile
if "%VERBOSE%"=="1" goto :step4_compile_verbose
call npm run compile >"%TMPF%" 2>&1
call :capturerc
if not "%RC%"=="0" call :printcaptured "%TMPF%"
goto :step4_aftercompile
:step4_compile_verbose
call npm run compile
call :capturerc
:step4_aftercompile
:step4_skipcompile
if "%RC%"=="0" goto :step4_version
goto :step4_afterversion
rem Not inside a parenthesised block on purpose: cmd expands every %VAR% of a
rem block when it parses it, so %VSCODE_VERSION% would still be empty here
rem and the package would be written to a file named "rovue-vscode-.vsix".
:step4_version
set "VSCODE_VERSION="
for /f "delims=" %%v in ('powershell -NoProfile -Command "(Get-Content '%ROOT%\editors\vscode\package.json' | ConvertFrom-Json).version"') do set "VSCODE_VERSION=%%v"
if not defined VSCODE_VERSION (
  set "REASON=version not found"
  set "RC=1"
  goto :step4_afterversion
)
if not exist "%ROOT%\build" mkdir "%ROOT%\build"
call :runvsce "%ROOT%\build\rovue-vscode-%VSCODE_VERSION%.vsix"
:step4_afterversion
if "%LICENSE_EXISTED%"=="0" if exist "LICENSE" del "LICENSE"
if "%README_EXISTED%"=="0" if exist "README.md" del "README.md"
popd
if "%RC%"=="0" (
echo     ok      build/rovue-vscode-%VSCODE_VERSION%.vsix
set "STATUS4=ok"
set "DETAIL4=build/rovue-vscode-%VSCODE_VERSION%.vsix"
) else (
  if defined REASON (
echo     failed  %REASON%
set "STATUS4=failed"
set "DETAIL4=%REASON%"
    set "REASON="
  ) else (
echo     failed  %RC%
set "STATUS4=failed"
set "DETAIL4=%RC%"
  )
)
:step4_done
echo.
set "VSIX="
rem Install the package this version builds, not whichever .vsix sorts first:
rem "rovue-vscode-0.1.5.vsix" sorts before "rovue-vscode-0.2.1.vsix", so a
rem stale package left in build\ used to win and the freshly built one was
rem never installed. The glob is only a fallback.
if defined VSCODE_VERSION if exist "%ROOT%\build\rovue-vscode-%VSCODE_VERSION%.vsix" set "VSIX=%ROOT%\build\rovue-vscode-%VSCODE_VERSION%.vsix"
if not defined VSIX for /f "delims=" %%F in ('dir /b "%ROOT%\build\rovue-vscode-*.vsix" 2^>nul') do if not defined VSIX set "VSIX=%ROOT%\build\%%F"
if not defined VSIX (
echo     failed  vsix not found
set "STATUS5=failed"
set "DETAIL5=vsix not found"
  goto :step5_done
)
where code >nul 2>&1
if errorlevel 1 (
  where code.cmd >nul 2>&1
  if errorlevel 1 (
echo     failed  vs code cli not found
set "STATUS5=failed"
set "DETAIL5=vs code cli not found"
    goto :step5_done
  )
)
set "LABEL=install the vs code extension"
call :ask "%LABEL%"
if "%DOIT%"=="0" (
echo     skipped
set "STATUS5=skipped"
set "DETAIL5="
  goto :step5_done
)
set "CODECMD=code"
where code >nul 2>&1
if errorlevel 1 set "CODECMD=code.cmd"
if "%VERBOSE%"=="1" goto :step5_verbose
call %CODECMD% --install-extension "%VSIX%" --force >"%TMPF%" 2>&1
call :capturerc
if not "%RC%"=="0" call :printcaptured "%TMPF%"
goto :step5_check
:step5_verbose
call %CODECMD% --install-extension "%VSIX%" --force
call :capturerc
:step5_check
if "%RC%"=="0" (
echo     ok      furymob-git.rovue-vscode
set "STATUS5=ok"
set "DETAIL5=furymob-git.rovue-vscode"
) else (
echo     failed  %RC%
set "STATUS5=failed"
set "DETAIL5=%RC%"
)
:step5_done

echo.
set "LABEL=build the neovim plugin"
call :ask "%LABEL%"
if "%DOIT%"=="0" (
echo     skipped
set "STATUS6=skipped"
set "DETAIL6="
  goto :step6_done
)
call :stage_nvim
if not exist "build\rovue.nvim\lua\rovue\init.lua" goto :step6_fail
echo     ok      build/rovue.nvim
set "STATUS6=ok"
set "DETAIL6=build/rovue.nvim"
goto :step6_done
:step6_fail
echo     failed  copy failed
set "STATUS6=failed"
set "DETAIL6=copy failed"
:step6_done

echo.
set "LABEL=install the neovim plugin"
call :ask "%LABEL%"
if "%DOIT%"=="0" (
echo     skipped
set "STATUS7=skipped"
set "DETAIL7="
  goto :step7_done
)
set "NVIM_DATA="
if defined LOCALAPPDATA set "NVIM_DATA=%LOCALAPPDATA%\nvim-data"
if not defined NVIM_DATA if defined USERPROFILE set "NVIM_DATA=%USERPROFILE%\AppData\Local\nvim-data"
if not defined NVIM_DATA set "NVIM_DATA=%HOME%\AppData\Local\nvim-data"
set "DEST=%NVIM_DATA%\site\pack\rovue\start\rovue.nvim"
if not exist "build\rovue.nvim\lua\rovue\init.lua" call :stage_nvim
if not exist "build\rovue.nvim\lua\rovue\init.lua" goto :step7_fail
if exist "%DEST%" rmdir /s /q "%DEST%"
if not exist "%NVIM_DATA%\site\pack\rovue\start" mkdir "%NVIM_DATA%\site\pack\rovue\start"
if not exist "%DEST%" mkdir "%DEST%"
xcopy "build\rovue.nvim\*" "%DEST%\" /E /I /H /Y >nul
if errorlevel 1 goto :step7_fail
set "DISP=%DEST:\=/%"
where nvim >nul 2>&1
if not errorlevel 1 nvim --headless -u NONE -c "lua vim.cmd('helptags ' .. vim.fn.fnameescape([[%DISP%/doc]]))" -c "qa!" >nul 2>&1
echo     ok      %DISP%
echo     note    restart neovim to load the plugin
set "STATUS7=ok"
set "DETAIL7=%DISP%"
goto :step7_done
:step7_fail
echo     failed  copy failed
set "STATUS7=failed"
set "DETAIL7=copy failed"
:step7_done

echo.
echo   next
echo     rovue init      create a project
echo     rovue serve     start the server

popd
if exist "%TMPF%" del "%TMPF%" >nul 2>&1
call :maybe_pause
exit /b 0

:maybe_pause
if "%NO_PAUSE%"=="1" goto :eof
echo %cmdcmdline% | find /i "%~nx0" >nul
if errorlevel 1 goto :eof
echo.
echo Press any key to close this window.
pause >nul
goto :eof

:getver
set "VER=not found"
if /I "%~1"=="cargo" (
  for /f "tokens=2" %%v in ('cargo --version 2^>nul') do set "VER=%%v"
)
if /I "%~1"=="rustc" (
  for /f "tokens=2" %%v in ('rustc --version 2^>nul') do set "VER=%%v"
)
if /I "%~1"=="node" (
  for /f "delims=" %%v in ('node --version 2^>nul') do set "VER=%%v"
)
if /I "%~1"=="npm" (
  for /f "delims=" %%v in ('npm --version 2^>nul') do set "VER=%%v"
)
if /I "%~1"=="code" (
  for /f "delims=" %%v in ('code --version 2^>nul') do (
    set "VER=%%v"
    goto :getver_done
  )
)
:getver_done
goto :eof

:printbinary
for %%F in ("%~1") do set "BINSIZE=%%~zF"
call :humansize %BINSIZE%
set "DISP=%~1"
set "DISP=%DISP:\=/%"
echo     ok      %DISP%   %HSIZE%
goto :eof

:humansize
set "BYTES=%~1"
if not defined BYTES goto :eof
set "HSIZE=%BYTES% B"
if %BYTES% GEQ 1073741824 goto :humansize_gb
if %BYTES% GEQ 1048576 goto :humansize_mb
if %BYTES% GEQ 1024 goto :humansize_kb
goto :eof
:humansize_mb
set /a MBX=%BYTES% / 1048576
set /a MBREM=%BYTES% - %MBX% * 1048576
set /a MBT=%MBREM% * 10 / 1048576
set "HSIZE=%MBX%.%MBT% MB"
goto :eof
:humansize_kb
set /a KBX=%BYTES% / 1024
set /a KBREM=%BYTES% - %KBX% * 1024
set /a KBT=%KBREM% * 10 / 1024
set "HSIZE=%KBX%.%KBT% KB"
goto :eof
:humansize_gb
set /a GBX=%BYTES% / 1073741824
set /a GBREM=%BYTES% - %GBX% * 1073741824
set /a GBT=%GBREM% * 10 / 1073741824
set "HSIZE=%GBX%.%GBT% GB"
goto :eof

:stage_nvim
if exist "build\rovue.nvim" rmdir /s /q "build\rovue.nvim"
if not exist "build" mkdir "build"
mkdir "build\rovue.nvim"
xcopy "editors\nvim\*" "build\rovue.nvim\" /E /I /H /Y >nul
copy /Y LICENSE "build\rovue.nvim\LICENSE" >nul
goto :eof

:do_build
rem This lives in a subroutine on purpose: inside a parenthesised block cmd
rem expands every %VAR% when it parses the block, so %TMPF% would still be
rem empty when the redirection is set up.
if "%VERBOSE%"=="1" goto :do_build_verbose
call cargo build --release --locked --package rovue-cli >"%TMPF%" 2>&1
call :capturerc
if not "%RC%"=="0" call :printcaptured "%TMPF%"
goto :do_build_check
:do_build_verbose
call cargo build --release --locked --package rovue-cli
call :capturerc
:do_build_check
if not "%RC%"=="0" (
  echo     failed  cargo exited with %RC%
  goto :eof
)
set "BIN=target\release\rovue.exe"
if not exist "%BIN%" (
  echo     failed  binary not found
  goto :eof
)
call :printbinary "%BIN%"
goto :eof

:use_existing_binary
if not defined BIN if exist "target\release\rovue.exe" set "BIN=target\release\rovue.exe"
if not defined BIN (
  echo     failed  binary not found
  goto :eof
)
call :printbinary "%BIN%"
goto :eof

:capturerc
set "RC=%ERRORLEVEL%"
goto :eof

:ask
set "DOIT=1"
if "%YES%"=="1" (
  rem `echo` drops the trailing space, `set /p` keeps it: the prompt is printed
  rem the same way in both scripts so the two renderings stay identical.
  echo ? %~1 (Y/n^)
  goto :eof
)
set "ANSWER="
set /p "ANSWER=? %~1 (Y/n) "
if errorlevel 1 (
  echo.
  if not defined NO_TTY (
    set "NO_TTY=1"
    echo   note    stdin is not a terminal: the remaining prompts take their default answer
  )
  set "ANSWER="
)
set "CHOICE=%ANSWER:~0,1%"
set "DOIT=1"
if /I "%CHOICE%"=="n" set "DOIT=0"
goto :eof

:runvsce
if "%VERBOSE%"=="1" goto :runvsce_verbose
call npx --yes @vscode/vsce package --no-dependencies --out "%~1" >"%TMPF%" 2>&1
call :capturerc
if not "%RC%"=="0" call :printcaptured "%TMPF%"
goto :runvsce_done
:runvsce_verbose
call npx --yes @vscode/vsce package --no-dependencies --out "%~1"
call :capturerc
:runvsce_done
goto :eof

:printcaptured
if not exist "%~1" goto :eof
for /f "delims=" %%L in (%~1) do echo     %%L
goto :eof



