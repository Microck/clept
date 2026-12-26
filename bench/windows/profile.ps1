#Requires -Version 7
# A short diagnostic trace of the two Clept processes, separate from the scored trials.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Only run on a disposable GitHub-hosted desktop'
}

$work = (New-Item -ItemType Directory -Path (Join-Path $env:USERPROFILE 'clept-profile')).FullName
$env:CLEPT_DIR = Join-Path $work 'state'
New-Item -ItemType Directory -Path $env:CLEPT_DIR | Out-Null
$tool = (Get-Content "$PSScriptRoot/tools.json" -Raw | ConvertFrom-Json -AsHashtable).tools.clept
foreach ($file in $tool.files.Keys) {
    [IO.File]::WriteAllText((Join-Path $env:CLEPT_DIR (Split-Path $file -Leaf)), $tool.files[$file].Replace('{items}', '500'))
}
Expand-Archive bench-package/clept.zip -DestinationPath $work
$timer = (Resolve-Path bench-package/clept-bench.exe).Path

function Get-CleptProcess {
    Get-Process -Name clept, clept-window -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith("$work\", [StringComparison]::OrdinalIgnoreCase) }
}

function Write-CleptMemory([string]$Phase) {
    $running = @(Get-CleptProcess)
    if (!$running) { throw "Clept exited during $Phase" }
    Get-CimInstance Win32_PerfRawData_PerfProc_Process | Where-Object { $_.IDProcess -in $running.Id } |
        ForEach-Object {
            [ordered]@{
                phase = $Phase; name = $_.Name; id = $_.IDProcess; threads = $_.ThreadCount
                private_kib = $_.WorkingSetPrivate / 1KB; commit_kib = $_.PrivateBytes / 1KB
                working_kib = $_.WorkingSet / 1KB
            } | ConvertTo-Json -Compress
        }
}

function Start-CleptProfile {
    Start-Process -FilePath $env:ComSpec -ArgumentList '/d /c clept.exe 2>>phases.log' -WorkingDirectory $work -WindowStyle Hidden
    Start-Sleep 20
}

function Stop-CleptProfile {
    Get-CleptProcess | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep 2
    if (Get-CleptProcess) { throw 'Clept did not stop' }
}

try {
    & $timer display 1920x1080
    if ($LASTEXITCODE) { throw 'Display setup failed' }
    Start-CleptProfile
    Write-CleptMemory 'empty'
    & $timer fill 50 300
    if ($LASTEXITCODE) { throw 'Copy failed' }
    Start-Sleep 5
    Write-CleptMemory 'filled'
    Stop-CleptProfile
    Start-CleptProfile
    Write-CleptMemory 'restarted'
    & $timer open $tool.keys 5 "$work\open.bmp"
    if ($LASTEXITCODE) { throw 'Open failed' }
    Write-CleptMemory 'dismissed'
    & $timer search $tool.keys $tool.focus 3 50 "$work\search.bmp"
    if ($LASTEXITCODE) { throw 'Search failed' }
    Write-CleptMemory 'searched'
    Start-Sleep 12
    Write-CleptMemory 'rested'
    Start-Sleep 48
    Write-CleptMemory 'idle'
    & $timer open $tool.keys 3 "$work\reopen.bmp"
    if ($LASTEXITCODE) { throw 'Reopen failed' }
    Write-CleptMemory 'reopened'
    # Compare reopening the retained window with launching the same window from scratch.
    $picker = Get-CleptProcess | Where-Object ProcessName -eq 'clept-window'
    if (!$picker) { throw 'No picker to close' }
    $picker | Stop-Process -Force
    if (!$picker.WaitForExit(10000)) { throw 'Picker did not close' }
    Write-CleptMemory 'tray-only'
    & $timer open $tool.keys 3 "$work\relaunch.bmp"
    if ($LASTEXITCODE) { throw 'Relaunch failed' }
    Write-CleptMemory 'relaunched'
} finally {
    Stop-CleptProfile
    Get-Content "$work\phases.log" | Where-Object { $_ -match '^(stamp|marks) ' }
}
