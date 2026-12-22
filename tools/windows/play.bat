@echo off
rem Plays Open-R63 with your own Rainbow Six 3 Gold (1.60). The first start runs the setup, which
rem finds the game. Your game folder is only read.
rem Usage: play.bat [options of "rs3 play", for example --window 1600x1200]
setlocal DisableDelayedExpansion
rem Help and a game folder named with --game need no setup.
rem CALL must never get the arguments: it would expand percent signs in them once more. SHIFT walks
rem through them and leaves the full list as it is. Each one is only looked at with delayed expansion,
rem so cmd.exe does not read it as a command; that is off again before the program gets the list.
:look
set ARG=%1
if not defined ARG goto looked
set "DIRECT="
setlocal EnableDelayedExpansion
set "ARG=!ARG:"=!"
if "!ARG!"=="--help" set "DIRECT=1"
if "!ARG!"=="-h" set "DIRECT=1"
if "!ARG!"=="--game" set "DIRECT=1"
rem "--game=D:\Folder", quoted as a whole.
if "!ARG:~0,7!"=="--game=" set "DIRECT=1"
if defined DIRECT (
  endlocal
  goto direct
)
endlocal
shift /1
goto look

:looked
rem The data folder, as rs3 picks it (setup leaves setup.json there).
set "DATA=%APPDATA%\rs3"
if defined XDG_DATA_HOME set "DATA=%XDG_DATA_HOME%\rs3"
if defined RS3_DATA_DIR set "DATA=%RS3_DATA_DIR%"
if exist "%DATA%\setup.json" goto play

:setup
"%~dp0rs3.exe" setup
if not "%errorlevel%"=="0" goto failed

:play
"%~dp0rs3.exe" play %*
if "%errorlevel%"=="0" exit /b 0
echo.
echo The game did not start, or stopped with an error. The message above says why.
echo If it asks for setup, or you added mods, setup can run again now.
choice /c YN /m "Run setup again"
if "%errorlevel%"=="1" goto setup
exit /b 1

:direct
"%~dp0rs3.exe" play %*
if "%errorlevel%"=="0" exit /b 0
echo.
echo The game did not start, or stopped with an error. The message above says why.
pause
exit /b 1

:failed
echo.
echo Setup did not finish. The message above says why.
pause
exit /b 1
