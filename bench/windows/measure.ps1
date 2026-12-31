#Requires -Version 7
<#
Measures one tool with one length of history. bench/README.md says what is measured and why.

  measure.ps1 -Tool ditto -Count 500 -Timer <folder> -Output <new folder>
  measure.ps1 -Tool clept -Count 500 -Timer <folder> -Output <new folder> -Package Setup.exe -Commit <sha>

The timer folder holds clept-bench.exe and timer.json. It runs in two places only: on a machine that
GitHub throws away afterwards, and in the account of laptop.md.
#>
param(
    [Parameter(Mandatory)][string]$Tool,
    [Parameter(Mandatory)][int]$Count,
    [Parameter(Mandatory)][string]$Timer,
    [Parameter(Mandatory)][string]$Output,
    [string]$Package,
    [string]$Commit
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

# It installs a program that records every copy, replaces that program's settings and presses keys.
# So it only runs where nobody has a clipboard to lose. The account is asked for by its real name and
# not by a variable, and an administrator is refused, so that no tool can write outside of the account.
Add-Type -AssemblyName System.Windows.Forms
$account = [Security.Principal.WindowsIdentity]::GetCurrent().Name.Split('\')[-1]
$administrator = [bool]((whoami /groups) -match 'S-1-5-32-544')
$place = if ($env:GITHUB_ACTIONS -eq 'true' -and $env:RUNNER_ENVIRONMENT -eq 'github-hosted') {
    'github'
} elseif ($account -eq 'clept-bench' -and !$administrator) {
    'laptop'
} else {
    throw 'Only for a machine of GitHub, or for the account clept-bench of laptop.md without the rights of an administrator'
}
if ($place -eq 'laptop' -and [Windows.Forms.SystemInformation]::TerminalServerSession) {
    throw 'A remote desktop draws in another way. Sign in at the laptop itself'
}
if (Test-Path $Output) { throw "$Output is there already" }

# A laptop on its battery, or one that has to swap, is another machine.
function Get-Power {
    $line = [string][Windows.Forms.SystemInformation]::PowerStatus.PowerLineStatus
    if ($line -eq 'Offline') { throw 'The laptop runs on its battery' }
    $line
}
$power = Get-Power
$system = Get-CimInstance Win32_OperatingSystem
$free = $system.FreePhysicalMemory * 1KB
if ($free -lt 6GB) { throw "Only $([Math]::Round($free / 1GB, 1)) GB of memory are free, and it takes 6" }

# Nobody presses a key while the clips are copied and the tool is idle, and the screen would go off. This
# keeps it on for as long as this program runs, and changes no setting: continuous, system, display.
Add-Type -Namespace Clept -Name Power -MemberDefinition '[DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint state);'
if (![Clept.Power]::SetThreadExecutionState([uint32]0x80000003L)) { throw 'Windows does not keep the screen on' }

$plan = [ordered]@{ gap_ms = 300; idle_seconds = 180; idle = 12; opens = 21; searches = 11; used = 6 }
$roster = Get-Content (Join-Path $PSScriptRoot 'tools.json') -Raw | ConvertFrom-Json -AsHashtable
$one = $roster.tools[$Tool]
if (!$one) { throw "tools.json has no $Tool" }
if ($place -eq 'laptop' -and $one.laptop) { foreach ($key in $one.laptop.Keys) { $one[$key] = $one.laptop[$key] } }
$exe = Join-Path (Resolve-Path $Timer).Path 'clept-bench.exe'
$Output = (New-Item -ItemType Directory $Output).FullName
# Inside of the account. Not in its temporary folder, whose name can be a short one like RUNNER~1:
# Windows names a process by the long one, and so the processes would not be found.
$folder = Join-Path $env:USERPROFILE "clept-bench-$Tool"

# Runs the timer and keeps every line that it prints.
function Invoke-Timer([string]$Name, [string[]]$Arguments) {
    Write-Host "$Name`: $Arguments"
    $lines = @(& $exe @Arguments)
    $code = $LASTEXITCODE
    $lines | Set-Content (Join-Path $Output "$Name.jsonl")
    $lines | Write-Host
    if ($code) { throw "$Name failed ($code)" }
}

function Get-ToolProcess {
    @(Get-Process | Where-Object { $_.Path -and $_.Path.StartsWith("$folder\", [StringComparison]::OrdinalIgnoreCase) })
}

function Start-Tool {
    $start = @{ FilePath = Join-Path $folder $one.program; WorkingDirectory = $folder }
    if ($one.arguments) { $start.ArgumentList = $one.arguments }
    Start-Process @start
    Start-Sleep 20
    if (!(Get-ToolProcess)) { throw "$($one.name) did not stay" }
}

function Stop-Tool {
    if ($one.quit -and (Get-ToolProcess)) {
        Start-Process (Join-Path $folder $one.program) -ArgumentList $one.quit
        $until = [DateTime]::UtcNow.AddSeconds(60)
        while ((Get-ToolProcess) -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Milliseconds 200 }
        if (Get-ToolProcess) { throw "$($one.name) did not exit" }
    }
    $until = [DateTime]::UtcNow.AddSeconds(5)
    while (Get-ToolProcess) {
        if ([DateTime]::UtcNow -gt $until) { throw "$($one.name) is still there" }
        Get-ToolProcess | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 100
    }
}

# The memory that only this tool uses, over all of its processes, every five seconds.
function Measure-Memory([string]$Name, [int]$Samples) {
    $rows = foreach ($run in 0..($Samples - 1)) {
        $ids = @(Get-ToolProcess | ForEach-Object Id)
        if (!$ids) { throw "$($one.name) is gone" }
        $bytes = (Get-CimInstance Win32_PerfFormattedData_PerfProc_Process |
            Where-Object { $ids -contains $_.IDProcess } | Measure-Object WorkingSetPrivate -Sum).Sum
        [ordered]@{ run = $run; processes = $ids.Count; mib = [Math]::Round($bytes / 1MB, 3) } | ConvertTo-Json -Compress
        Start-Sleep 5
    }
    $rows | Set-Content (Join-Path $Output "$Name.jsonl")
    $rows | Write-Host
}

# ------------------------------------------------------------------------------- the machine, the timer

# The machines of GitHub start with a small display. The laptop is measured as its owner uses it.
$display = @(if ($place -eq 'github') { & $exe display '1920x1080' } else { & $exe display })
if ($LASTEXITCODE) { throw 'No display to measure on' }
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
[ordered]@{
    place = $place
    os = [ordered]@{
        caption = $system.Caption; version = $system.Version
        revision = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion').UBR
    }
    cpu = [ordered]@{ name = $cpu.Name.Trim(); logical = $cpu.NumberOfLogicalProcessors }
    memory = (Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory
    free_memory = $free
    gpu = @(Get-CimInstance Win32_VideoController | Sort-Object Name | ForEach-Object {
        [ordered]@{ name = $_.Name; driver = $_.DriverVersion }
    })
    power = [ordered]@{
        line = $power; plan = [string](powercfg /getactivescheme)
        # The "power mode" in the settings of Windows 11, which lies on top of the plan.
        mode = (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes').ActiveOverlayAcPowerScheme
    }
    display = $display[0] | ConvertFrom-Json
    timer = Get-Content (Join-Path $Timer 'timer.json') -Raw | ConvertFrom-Json
    image = $env:ImageVersion
} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $Output 'environment.json')

Invoke-Timer 'selftest' 'selftest', 3
$floor = Start-Process $exe -ArgumentList 'floor' -PassThru -WindowStyle Hidden
try {
    Start-Sleep 1
    Invoke-Timer 'floor' 'open', 'ctrl+shift+f11', $plan.opens, (Join-Path $Output 'floor.bmp')
} finally {
    $floor | Stop-Process -Force -ErrorAction SilentlyContinue
}

# -------------------------------------------------------------------------------------------- the tool

if ($one.url) {
    $Package = Join-Path ([IO.Path]::GetTempPath()) ([Uri]$one.url).Segments[-1]
    Invoke-WebRequest $one.url -OutFile $Package
    if ((Get-FileHash $Package).Hash -ne $one.sha256) { throw "$Package is not the pinned file" }
} elseif ($place -eq 'github') {
    # The build supplies Clept's installer here. The laptop uses the portable ZIP.
    $one.install = '/S /D={folder}'
}
$packed = Get-Item $Package

if (Test-Path $folder) { throw "$folder is there already" }
if ($one.install) {
    # Not -Wait, which would also wait for the program that the installer starts.
    $setup = Start-Process $packed.FullName -ArgumentList $one.install.Replace('{folder}', $folder) -PassThru
    if (!$setup.WaitForExit(120000)) { throw 'The installer did not end' }
    if ($setup.ExitCode) { throw "The installer failed ($($setup.ExitCode))" }
    Start-Sleep 5
    # Ditto starts by itself after its installer, without the settings below.
    Get-ToolProcess | Stop-Process -Force
    Start-Sleep 1
} else {
    Expand-Archive $packed.FullName $folder
}
$installed = @(Get-ChildItem $folder -Recurse -File -Force | Sort-Object FullName | ForEach-Object {
    [ordered]@{ path = $_.FullName.Substring($folder.Length + 1).Replace('\', '/'); bytes = $_.Length; sha256 = (Get-FileHash $_.FullName).Hash.ToLower() }
})

# Only ever raises the limit: a tool that keeps more by default stays as it is.
$items = [string][Math]::Max($Count, $one.items)
foreach ($name in $one.files.Keys) {
    $file = [Environment]::ExpandEnvironmentVariables($name).Replace('{folder}', $folder)
    New-Item -ItemType Directory -Force (Split-Path $file) | Out-Null
    [IO.File]::WriteAllText($file, $one.files[$name].Replace('{items}', $items))
}
foreach ($key in $one.registry.Keys) {
    if (!(Test-Path $key)) { New-Item -Force $key | Out-Null }
    foreach ($name in $one.registry[$key].Keys) {
        $value = [int]$one.registry[$key][$name].Replace('{items}', $items)
        New-ItemProperty $key -Name $name -Value $value -PropertyType DWord -Force | Out-Null
    }
}

try {
    Start-Tool
    Invoke-Timer 'fill' 'fill', $Count, $plan.gap_ms
    Start-Sleep 10
    # So the memory is what a tool takes after the PC was started, and the clips have to be on the disk.
    Stop-Tool
    Start-Tool
    Start-Sleep $plan.idle_seconds
    Measure-Memory 'idle' $plan.idle
    Invoke-Timer 'open' 'open', $one.keys, $plan.opens, (Join-Path $Output 'open.bmp')
    Invoke-Timer 'search' 'search', $one.keys, $one.focus, $plan.searches, $Count, (Join-Path $Output 'search.bmp')
    # A helper that just drew the list may exit before the memory samples.
    $rest = [Diagnostics.Stopwatch]::StartNew()
    $processes = @(Get-ToolProcess | ForEach-Object { Split-Path $_.Path -Leaf } | Sort-Object -Unique)
    Start-Sleep -Duration ([TimeSpan]::FromSeconds(20) - $rest.Elapsed)
    Measure-Memory 'used' $plan.used
    Invoke-Timer 'recall' 'recall', $one.keys, $one.focus, $one.pick, $Count
} catch {
    Get-Process | Select-Object Id, ProcessName, Path, MainWindowTitle | ConvertTo-Json |
        Set-Content (Join-Path $Output 'processes-at-failure.json')
    throw
} finally {
    Stop-Tool
}

Get-Power | Out-Null

# Written last. A folder without it is a run that did not finish.
[ordered]@{
    schema = 1
    tool = $Tool
    version = $one.version
    commit = $Commit
    count = $Count
    plan = $plan
    keys = $one.keys
    items = [int]$items
    changed = $one.changed
    processes = $processes
    package = [ordered]@{ file = $packed.Name; bytes = $packed.Length; sha256 = (Get-FileHash $packed).Hash.ToLower() }
    installed = $installed
} | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $Output 'run.json')
