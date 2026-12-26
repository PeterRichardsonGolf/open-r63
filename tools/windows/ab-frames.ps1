<#
Measures frame times on a Windows PC that other people use: the game's code run directly (native)
against the translator (jit), with one program.

  ab-frames.ps1 -Program <rs3.exe> -Game <game folder> -Data <player folder of our own> -Out <folder>
                [-Scenes penthouse,observe,fight,kill] [-Rounds 5] [-Seed 7] [-LimitSec 900]

Each scene gets a folder in -Out with one RS3_FRAME_TRACE file per run, <round>-<arm>.jsonl, for
tools/perf/frame-ab.py. Before the rounds each arm runs once without being counted, so that the
translator has its list of known code, as a returning player's has. The order of the arms changes
with every round. The runs have no window and no sound; the picture is drawn. -Data must hold the mod
profile "overhaul" for the last three scenes.

Nothing runs while a game may be running (run-native-tests.ps1 -CheckOnly, asked before every run
and every 10 seconds). When one starts, our program is ended and the series stops; its files count
for nothing. Only processes started here are ever ended.

Exit code: 0 done, 1 a run failed, 2 refused or stopped by a game.
#>
param(
    [Parameter(Mandatory)][string]$Program,
    [Parameter(Mandatory)][string]$Game,
    [Parameter(Mandatory)][string]$Data,
    [Parameter(Mandatory)][string]$Out,
    [string]$Scenes = 'penthouse,observe,fight,kill',
    [int]$Rounds = 5,
    [int]$Seed = 7,
    [int]$LimitSec = 900
)
$ErrorActionPreference = 'Stop'
$check = Join-Path $PSScriptRoot 'run-native-tests.ps1'

# The whole path: the program runs in another folder (-Out). It has no '\' at its end, which would
# take the quote after it into the argument; a drive gets a '.' after its own.
function Get-WholePath([string]$Path) {
    $whole = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Path)
    $whole = [IO.Path]::GetFullPath($whole).TrimEnd('\', '/')
    if ($whole -match '^[A-Za-z]:$') { return "$whole\." }
    return $whole
}

# Why nothing of ours may run now, or nothing. While our own run lasts it is $Ours: its load on the
# graphics card is expected, that of any other process is not. Another Open-R63 is somebody's game.
function Get-Refusal([int]$Ours = 0) {
    $others = @(Get-Process rs3, open-r63 -ErrorAction SilentlyContinue | Where-Object { $_.Id -ne $Ours })
    if ($others) { return "REFUSED: $($others[0].ProcessName) ($($others[0].Id)) runs, and it is not ours" }
    $said = & powershell -NoProfile -ExecutionPolicy Bypass -File $check -CheckOnly -AllowPid $Ours
    if ($LASTEXITCODE -eq 0 -and "$said" -match 'CLEAR') { return }
    if ("$said") { return "$said" }
    return 'REFUSED: cannot tell whether a game runs: the check said nothing'
}

# The steps of a scene. The mission is in play well before frame 600; frame-ab.py leaves out what
# comes before its --from. The fights are shorter: the translator needs minutes for them.
function Get-Steps([string]$Scene) {
    $fight = '600 console GodAll', '660 console tSprayFire', '700 console CallTerro', '1400 console CallTerro'
    switch ($Scene) {
        'penthouse' { return '100 map penthouse game hunt', '3000 quit' }
        'observe'   { return '100 map Embassy observer game hunt', '3000 quit' }
        'fight'     { return @('100 map Embassy game hunt') + $fight + '630 console GodTerro' + '2000 quit' }
        'kill'      { return @('100 map Embassy game hunt') + $fight + '2000 quit' }
        default     { throw "no scene named $Scene" }
    }
}

function Start-Run([string]$Scene, [string]$Arm, [string]$Trace) {
    $why = Get-Refusal
    if ($why) { Write-Output "STOPPED before $Scene $Arm`: $why"; exit 2 }
    $script = Join-Path $Out "$Scene.txt"
    Get-Steps $Scene | Set-Content -Encoding ascii $script
    $list = "play --headless --no-audio --window 1920x1080 --game `"$Game`" --script `"$script`""
    if ($Scene -ne 'penthouse') { $list += ' --profile overhaul' }
    $set = @{
        RS3_DATA_DIR = $Data; RS3_EXEC = $Arm; RS3_EXEC_REQUIRE = '1'; RS3_SEED = "$Seed"
        RS3_SKIP_MOVIES = '1'; RS3_FRAME_TRACE = $Trace
    }
    # A program gets the variables of this process, which can be the caller's own window: they are
    # as they were once it has started.
    $before = @{}
    foreach ($name in $set.Keys) {
        $was = [Environment]::GetEnvironmentVariable($name)
        $before[$name] = if ($null -eq $was) { [NullString]::Value } else { $was }   # not an empty one
    }
    try {
        foreach ($name in $set.Keys) { [Environment]::SetEnvironmentVariable($name, $set[$name]) }
        $p = Start-Process -FilePath $Program -ArgumentList $list -WorkingDirectory $Out -NoNewWindow -PassThru `
            -RedirectStandardOutput "$Trace.out.txt" -RedirectStandardError "$Trace.err.txt"
    } finally {
        foreach ($name in $set.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
    }
    $null = $p.Handle   # else the exit code is lost; it also keeps the number from another process
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while (-not $p.WaitForExit(10000)) {
        $why = Get-Refusal -Ours $p.Id
        # Our own run ended while the check measured, and its last frames count for nobody: ask about the others.
        if ($why -and $p.HasExited -and $why -match "process $($p.Id), which cannot be found") { $why = Get-Refusal }
        if (-not $why -and $clock.Elapsed.TotalSeconds -gt $LimitSec) { $why = 'TIME LIMIT' }
        if (-not $why) { continue }
        try { $p.Kill() } catch { }
        $null = $p.WaitForExit(10000)
        Write-Output "STOPPED in $Scene $Arm`: $why"
        if ($why -eq 'TIME LIMIT') { exit 1 }
        exit 2
    }
    if ($p.ExitCode -ne 0) { Write-Output "FAILED: $Scene $Arm, exit code $($p.ExitCode), see $Trace.err.txt"; exit 1 }
    # The game goes on without its trace file when it cannot write it.
    if (-not (Test-Path -LiteralPath $Trace) -or (Get-Item -LiteralPath $Trace).Length -eq 0) {
        Write-Output "FAILED: $Scene $Arm wrote no frame times in $Trace"; exit 1
    }
    Write-Output ('{0} {1} {2}: {3:n0} s' -f $Scene, (Split-Path -Leaf $Trace), $Arm, $clock.Elapsed.TotalSeconds)
}

$Program = (Resolve-Path -LiteralPath $Program).ProviderPath
$Game = Get-WholePath $Game
$Data = Get-WholePath $Data
$Out = Get-WholePath $Out
New-Item -ItemType Directory -Force $Out | Out-Null
foreach ($scene in $Scenes -split ',') {
    $null = Get-Steps $scene
    $dir = Join-Path $Out $scene
    if (Test-Path $dir) { Write-Output "$dir is there already: a series starts in an empty folder"; exit 1 }
    New-Item -ItemType Directory $dir, "$dir\warm" | Out-Null
    foreach ($arm in 'jit', 'native') { Start-Run $scene $arm "$dir\warm\0-$arm.jsonl" }
    for ($r = 1; $r -le $Rounds; $r++) {
        $arms = if ($r % 2) { 'jit', 'native' } else { 'native', 'jit' }
        foreach ($arm in $arms) { Start-Run $scene $arm "$dir\$r-$arm.jsonl" }
    }
}
