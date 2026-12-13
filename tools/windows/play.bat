@echo off
rem Raven Shield, translated. Uses your own Steam Rainbow Six 3 Gold (1.60) install; nothing in
rem it is changed (saves and settings go to %APPDATA%\rs3).
rem Usage: play.bat ["C:\path\to\the game folder"] [extra rs3 options]
setlocal
set "GAME=%~1"
if not "%GAME%"=="" goto run
for /d %%D in ("%ProgramFiles(x86)%\Steam\steamapps\common\*") do (
  if exist "%%D\System\RavenShield.exe" set "GAME=%%D"
)
if "%GAME%"=="" (
  echo Could not find Rainbow Six 3 under Steam. Run: play.bat "C:\path\to\the game folder"
  pause
  exit /b 1
)
:run
echo Game: %GAME%
"%~dp0rs3.exe" play --game "%GAME%" --stats %2 %3 %4 %5 %6
echo.
echo Session files: %APPDATA%\rs3\current
pause
