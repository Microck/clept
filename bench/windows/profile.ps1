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
    Start-Process -FilePath "$work\clept.exe" -WorkingDirectory $work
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
    Get-CimInstance Win32_Processor | Format-Table Name, NumberOfLogicalProcessors
    & $timer fill 500 300
    if ($LASTEXITCODE) { throw 'Copy failed' }
    Start-Sleep 10
    Stop-CleptProfile
    # Keep the scored workflow and settings unchanged. These runs only separate
    # a reserved shortcut's delivery from the cost of showing a layered window.
    $path = Join-Path $env:CLEPT_DIR 'settings.txt'
    $original = [IO.File]::ReadAllText($path)
    if (!$original.Contains('hotkey Win+V')) { throw 'Unexpected hotkey' }
    $env:CLEPT_REGISTRATION = Join-Path $work 'registration.txt'
    $order = @('current','chord','both','plain', 'chord','plain','current','both',
               'plain','both','chord','current', 'both','current','plain','chord')
    foreach ($variant in $order) {
        $env:CLEPT_GDI_DIRECT = if ($variant -in 'plain','both') { 'yes' } else { $null }
        $key = if ($variant -in 'chord','both') { 'Ctrl+Shift+D' } else { 'Win+V' }
        [IO.File]::WriteAllText($path,$original.Replace('hotkey Win+V',"hotkey $key"))
        Write-Host "Series $variant"
        Start-CleptProfile
        Write-Host "Registration $key $(Get-Content $env:CLEPT_REGISTRATION)"
        Write-CleptMemory $variant
        $samples = & $timer open ($key.ToLowerInvariant()) 21 "$work\open.bmp"
        if ($LASTEXITCODE) { throw 'Open failed' }
        $samples | Write-Output
        $rows = @($samples | ForEach-Object { $_ | ConvertFrom-Json })
        if ($rows.Count -ne 21 -or ($rows | Where-Object {
            $null -eq $_.drawn_ms -or $_.escapes -ne 1 -or $_.top -notlike 'clept-window.exe/*'
        })) { throw "Could not verify every open of $variant" }
        Stop-CleptProfile
    }
} finally {
    Stop-CleptProfile
}
