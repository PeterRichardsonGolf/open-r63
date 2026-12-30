<#
Runs our native test programs on a Windows PC that other people use.

  run-native-tests.ps1 -Folder <our folder> [-Only name,...] [-TimeoutSec 60]
  run-native-tests.ps1 -CheckOnly [-AllowPid <process>]

-CheckOnly runs no program: it says whether one may run now. With -AllowPid the rs3 of that number may
use the graphics card: the caller started it and wants to know about all others.

It runs every test program (*.exe) in -Folder; -Only picks programs by the start of their name. One
line is printed for each test. Nothing runs while a game may be running: that is checked before
each program and once a second while it runs. When a game starts, our program is ended and the
series stops; a stopped series counts for nothing and is repeated whole. Only processes started
here are ever ended, and no setting is changed.

Exit code: 0 all passed, 1 a test failed or hung, 2 refused to start, 3 stopped by a game.
#>
param(
    [string]$Folder,
    [string[]]$Only = @(),
    [int]$TimeoutSec = 60,
    [switch]$CheckOnly,
    [int]$AllowPid = 0
)
$ErrorActionPreference = 'Stop'
$Only = @($Only -split ',' | Where-Object { $_ })   # powershell -File hands a list over as one text

# Folders of game libraries, and the parts of Windows whose program file cannot be read.
$GameFolders = '\\steamapps\\common\\|\\XboxGames\\|\\ModifiableWindowsApps\\|\\GOG Galaxy\\Games\\|\\GOG Games\\|' +
    '\\Epic Games\\(?!Launcher\\)|\\EA Games\\|\\Ubisoft Game Launcher\\games\\|\\Riot Games\\|\\Games\\|' +
    '\\QuiverLauncher[^\\]*\\data\\apps\\|\\RetroBat\\emulators\\(?!QuiverLauncher)'
$Hidden = 'csrss', 'winlogon', 'dwm', 'fontdrvhost', 'LogonUI', 'ctfmon', 'DefenderSessionHelper'
$DrawsTheDesktop = 'dwm', 'explorer', 'csrss', 'LogonUI', 'LockApp'

# Why a game may be running, or nothing. What cannot be told counts as a game.
function Get-GameReason {
    try {
        foreach ($user in Get-ChildItem Registry::HKEY_USERS -ErrorAction SilentlyContinue) {
            $steam = Get-ItemProperty "Registry::$($user.Name)\Software\Valve\Steam" -ErrorAction SilentlyContinue
            if ($steam -and $steam.RunningAppID) { return "Steam runs app $($steam.RunningAppID)" }
        }
        foreach ($p in Get-Process) {
            if ($p.SessionId -eq 0) { continue }   # services: they have no screen
            if ($p.Path) {
                if ($p.Path -match $GameFolders) { return "$($p.ProcessName) runs from a game folder" }
            } elseif ($Hidden -notcontains $p.ProcessName -and (Get-Process -Id $p.Id -ErrorAction SilentlyContinue)) {
                # (Asking a protected process whether it has ended is refused, so look for it again.)
                return "cannot tell what $($p.ProcessName) ($($p.Id)) is"
            }
        }
        # Two samples a second apart; the load of each process on the 3D part of the graphics card.
        # This also stands for "holds the full screen", which another session cannot see.
        $load = @{}
        # A process that ends between the samples spoils them all: then measure again.
        $counter = '\GPU Engine(*engtype_3D)\Utilization Percentage'
        $samples = $null
        for ($try = 1; $try -le 4 -and -not $samples; $try++) {
            try { $samples = (Get-Counter $counter).CounterSamples } catch { if ($try -eq 4) { throw } }
        }
        if (-not $samples) { return 'cannot tell whether a game runs: the graphics card gives no numbers' }
        foreach ($s in $samples) {
            if ($s.InstanceName -match '^pid_(\d+)_') { $load[[int]$Matches[1]] += $s.CookedValue }
        }
        foreach ($id in $load.Keys) {
            if ($load[$id] -lt 5) { continue }
            $p = Get-Process -Id $id -ErrorAction SilentlyContinue
            # Only this one process: every other one is looked at, whatever its name.
            if ($CheckOnly -and $AllowPid -gt 0 -and $id -eq $AllowPid -and $p.ProcessName -eq 'rs3') { continue }
            if (-not $p) { return "process $id, which cannot be found, uses the graphics card ($([int]$load[$id])%)" }
            if ($DrawsTheDesktop -notcontains $p.ProcessName) {
                return "$($p.ProcessName) uses the graphics card ($([int]$load[$id])%)"
            }
        }
    } catch {
        return "cannot tell whether a game runs: $($_.Exception.Message)"
    }
}

if ($CheckOnly) {
    $why = Get-GameReason
    if ($why) { Write-Output "REFUSED: $why"; exit 2 }
    Write-Output 'CLEAR: no game found'
    exit 0
}
if (-not $Folder) { Write-Output 'REFUSED: no -Folder given'; exit 2 }

$programs = @(Get-ChildItem -LiteralPath $Folder -Filter *.exe | Sort-Object Name | Where-Object {
        $name = $_.Name
        $Only.Count -eq 0 -or ($Only | Where-Object { $name.StartsWith($_) })
    })
if ($programs.Count -eq 0) { Write-Output "REFUSED: no test program in $Folder"; exit 2 }

$failed = 0
$started = $false
foreach ($exe in $programs) {
    $why = Get-GameReason
    if ($why) {
        if ($started) { Write-Output "STOPPED: $why"; exit 3 }
        Write-Output "REFUSED: $why"; exit 2
    }
    $started = $true
    $out = Join-Path $Folder "$($exe.BaseName).out"
    $err = Join-Path $Folder "$($exe.BaseName).err"
    $p = Start-Process -FilePath $exe.FullName -ArgumentList '--test-threads=1', '--nocapture' -WorkingDirectory $Folder `
        -NoNewWindow -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    $null = $p.Handle   # without it the exit code is lost
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $end = $null
    while (-not $p.WaitForExit(1000)) {
        $why = Get-GameReason
        if ($why) { $end = "STOPPED: $why" }
        elseif ($p.HasExited) { break }
        elseif ($clock.Elapsed.TotalSeconds -gt $TimeoutSec) { $end = "HUNG after $TimeoutSec s" }
        if ($end) {
            try { $p.Kill() } catch { }   # it may have ended by itself
            $null = $p.WaitForExit(10000)
            break
        }
    }
    # With --nocapture a test's own output may stand between its name and its result.
    $test = $null
    foreach ($line in Get-Content -LiteralPath $out) {
        if ($line -match '^test (\S+) \.\.\. ?(.*)$') { $test = $Matches[1]; $line = $Matches[2] }
        if ($test -and $line -match '(?:^|\s)(ok|FAILED|ignored.*)$') {
            Write-Output "$($exe.BaseName) $test $($Matches[1])"
            $test = $null
        }
    }
    if ($test) { Write-Output "$($exe.BaseName) $test NOT FINISHED" }
    if ($end -like 'STOPPED*') { Write-Output $end; exit 3 }
    if ($end -or $p.ExitCode -ne 0) {
        $failed++
        $code = if ($end) { $end } else { 'exit code 0x{0:X8}' -f $p.ExitCode }
        Write-Output "$($exe.BaseName): $code"
        Get-Content -LiteralPath $err | Select-Object -Last 20
    }
}
Write-Output "$($programs.Count) programs, $failed failed"
if ($failed) { exit 1 }
exit 0
