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

# Temporary diagnostic. Count private resident pages of these two test programs by
# allocation, without reading any page contents. PSAPI_WORKING_SET_BLOCK is 64 bits here.
Add-Type -TypeDefinition @'
using System;
using System.Linq;
using System.Diagnostics;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Collections.Generic;
public static class CleptPages {
    [DllImport("kernel32", SetLastError=true)]
    static extern bool K32QueryWorkingSet(IntPtr process, [Out] ulong[] pages, int bytes);
    [StructLayout(LayoutKind.Sequential)]
    struct Region {
        public ulong start, allocation;
        public uint protection;
        public ushort partition;
        public ulong bytes;
        public uint state, access, kind;
    }
    [DllImport("kernel32", SetLastError=true)]
    static extern ulong VirtualQueryEx(IntPtr process, ulong address, out Region region, ulong size);

    public static string Summary(Process process) {
        var counts = new Dictionary<ulong, int>();
        var kinds = new Dictionary<ulong, uint>();
        var files = process.Modules.Cast<ProcessModule>().ToDictionary(m => (ulong)m.BaseAddress.ToInt64(), m => m.ModuleName);
        var pages = new ulong[262145];
        if (!K32QueryWorkingSet(process.Handle, pages, pages.Length * 8))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        var info = new Region();
        int skipped = 0;
        for (int i = 1; i <= (int)pages[0]; i++) {
            if ((pages[i] & 256) != 0) continue;
            ulong page = pages[i] & ~4095UL;
            if ((page < info.start || page >= info.start + info.bytes) &&
                VirtualQueryEx(process.Handle, page, out info, (ulong)Marshal.SizeOf<Region>()) == 0) {
                skipped++;
                continue;
            }
            kinds[info.allocation] = info.kind;
            counts.TryGetValue(info.allocation, out var previous);
            counts[info.allocation] = 4 + previous;
        }
        var groups = counts.GroupBy(n => kinds[n.Key]).Select(g => $"{g.Key:x}={g.Sum(n=>n.Value)}");
        var largest = counts.OrderByDescending(n => n.Value).Take(12).Select(n =>
            (files.TryGetValue(n.Key, out var file) ? file : $"{kinds[n.Key]:x}@{n.Key:x}") + "=" + n.Value);
        return $"{process.ProcessName} KiB missed={skipped} " + string.Join(" ",groups) + " largest " + string.Join(" ",largest);
    }
}
'@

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
    foreach ($program in $running) {
        Write-Host "$Phase $([CleptPages]::Summary($program))"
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
    Write-CleptMemory 'empty'
    & $timer fill 50 300
    if ($LASTEXITCODE) { throw 'Copy failed' }
    Start-Sleep 5
    Write-CleptMemory 'filled'
    Stop-CleptProfile
    Start-CleptProfile
    Write-CleptMemory 'restarted'
    Start-Sleep 165
    Write-CleptMemory 'before-open'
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
} finally {
    Stop-CleptProfile
}
