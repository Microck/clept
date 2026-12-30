#Requires -Version 7.4
# Temporary: compares two Setup.exe files made from the same binaries, on a disposable GitHub machine.
param([string]$Study, [int]$Machine, [string]$Output)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Only for machines of GitHub Actions' }
$env:PATH += ';C:\Program Files\7-Zip'
$names = 'LICENSE', 'THIRD-PARTY-NOTICES.md', 'clept-window.exe', 'clept.exe'
# What run 52806287281 stored. Checked before anything is unpacked or started.
$pinned = @{
    old = 'ff06fcdcabbee292fd868f0bf2a50e05c3338edc00fab604c9a81452c7b301d7'
    new = '33df470a814081383be67bfc5413090cfdb971e5fd691795eaa0e90fcb6b343c'
    zip = 'e3723e524f0c1c9e8c1a2ff96d7b54cef4a1363a82868c69f6e8dadc93bb1162'
    decoder = 'adf62bfb345ea21e32eafc14d9aedc6fe064cfab2a0bcb972b28c435f1ef1dc4'
}
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Clept.lnk"
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Clept'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$standard = "$env:LOCALAPPDATA\Programs\Clept"
$unicode = "$env:RUNNER_TEMP\Clept 安装"
$data = "$env:LOCALAPPDATA\Clept"
New-Item -ItemType Directory -Force $Output | Out-Null
$report = [ordered]@{
    machine = $Machine; image = $env:ImageVersion; processor = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
    windows = (Get-CimInstance Win32_OperatingSystem).Version; defender = (Get-MpComputerStatus -ErrorAction SilentlyContinue).RealTimeProtectionEnabled
    packages = [ordered]@{}; checks = @(); uninstalls = @(); times = @(); complete = $false
}
function Get-Sha($path) { (Get-FileHash -LiteralPath $path).Hash.ToLower() }
# A fault of the study or its input. Stops at once.
function Need($condition, $what) { if (-not $condition) { throw "STUDY FAULT: $what" } }
# A result of the product. A failure is kept, the study goes on, and the job fails at its end.
function Check($condition, $what, $seen) {
    $report.checks += [ordered]@{ what = $what; ok = [bool]$condition; seen = $seen }
    Write-Host "$($condition ? 'OK' : 'FAILED') $what$($seen ? ": $seen" : '')"
}
function Same($one, $two) { [string]::Equals($one, $two, 'OrdinalIgnoreCase') }

# WScript.Shell gives the target in the ANSI code page, so 安装 becomes ??. This interface is Unicode.
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Runtime.InteropServices.ComTypes; using System.Text;
[ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IShellLinkW {
    void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder file, int length, IntPtr found, uint flags);
    void GetIDList(out IntPtr list); void SetIDList(IntPtr list);
    void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder text, int length);
    void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string text);
    void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder folder, int length);
    void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string folder);
    void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder text, int length);
    void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string text);
    void GetHotkey(out short key); void SetHotkey(short key);
    void GetShowCmd(out int show); void SetShowCmd(int show);
    void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path, int length, out int icon);
    void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string path, int icon);
    void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string path, uint reserved);
    void Resolve(IntPtr window, uint flags);
    void SetPath([MarshalAs(UnmanagedType.LPWStr)] string file);
}
[ComImport, Guid("00021401-0000-0000-C000-000000000046")] class ShellLink { }
public static class Shortcut {
    public static string Read(string path) {
        object link = new ShellLink();
        try {
            ((IPersistFile)link).Load(path, 0);
            var target = new StringBuilder(1024);
            ((IShellLinkW)link).GetPath(target, target.Capacity, IntPtr.Zero, 0);
            return target.ToString();
        } finally { Marshal.FinalReleaseComObject(link); }
    }
    public static void Write(string path, string target) {
        object link = new ShellLink();
        try { ((IShellLinkW)link).SetPath(target); ((IPersistFile)link).Save(path, true); }
        finally { Marshal.FinalReleaseComObject(link); }
    }
}
'@

# Waits for the process itself. The installer's own children end before it does.
function Invoke-Timed($file, $arguments, $folder) {
    $start = [Diagnostics.ProcessStartInfo]::new($file, $arguments)
    $start.WorkingDirectory = $folder; $start.UseShellExecute = $false; $start.CreateNoWindow = $true
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($start); $ended = $process.WaitForExit(120000); $clock.Stop()
    if (-not $ended) { throw "$file did not end in 120 s" }
    if ($process.ExitCode) { throw "$file ended with $($process.ExitCode)" }
    $clock.Elapsed.TotalMilliseconds
}
function Install($setup, $folder) { Invoke-Timed $setup ($folder ? "/S /D=$folder" : '/S') $env:RUNNER_TEMP }
function Get-StartValue { if (Test-Path $run) { (Get-Item $run).GetValue('Clept') } }
function Get-Left($folder) {
    if (Test-Path -LiteralPath $folder) { 'folder' }
    if (Test-Path -LiteralPath $link) { 'shortcut' }
    if (Test-Path $entry) { 'uninstall entry' }
    if ($null -ne (Get-StartValue)) { 'start value' }
}
function Test-Data($what) {
    $files = @(Get-ChildItem -LiteralPath $data -Recurse -Force)
    Check ($files.Count -eq $kept.Count) "$what leaves only the person's files in the data folder" ($files.Name -join ', ')
    foreach ($file in $kept.Keys) {
        $now = (Test-Path -LiteralPath $file) ? (Get-Sha $file) : 'missing'
        Check ($now -eq $kept[$file]) "$what leaves $(Split-Path $file -Leaf) alone" $now
    }
}
function Test-Installed($folder, $what) {
    $found = (Get-ChildItem -LiteralPath $folder -Recurse -Force | ForEach-Object Name | Sort-Object) -join '|'
    Check ($found -eq ((@($names) + 'Uninstall.exe' | Sort-Object) -join '|')) "$what holds the four files and Uninstall.exe" $found
    foreach ($name in $names) {
        $now = (Test-Path -LiteralPath "$folder\$name") ? (Get-Sha "$folder\$name") : 'missing'
        Check ($now -eq $want[$name]) "$what has the same $name as the ZIP" $now
    }
    $target = ''
    if (Test-Path -LiteralPath $link) {
        Copy-Item -LiteralPath $link "$Output\$($what -replace ' ', '-').lnk"
        $target = [Shortcut]::Read($link)
    }
    Check ($target -and (Same ([IO.Path]::GetFullPath($target)) ([IO.Path]::GetFullPath("$folder\clept.exe")))) "$what has a shortcut to its own clept.exe" $target
    $values = (Test-Path $entry) ? (Get-ItemProperty $entry) : $null
    foreach ($pair in @('InstallLocation', $folder), @('DisplayIcon', "$folder\clept.exe"), @('UninstallString', "`"$folder\Uninstall.exe`""), @('DisplayName', 'Clept')) {
        Check ($values -and (Same $values.($pair[0]) $pair[1])) "$what has $($pair[0]) in its uninstall entry" $values.($pair[0])
    }
}
function Uninstall($folder, $what) {
    if (-not (Test-Path $run)) { New-Item $run | Out-Null }  # A new account has none.
    Set-ItemProperty $run -Name Clept -Value 'left by the study'
    Need ((Get-StartValue) -eq 'left by the study') 'the start value was not written'
    $before = @(Get-Left $folder)
    # Uninstall.exe copies itself to the temporary folder and returns before the copy is done. So wait
    # for all four to go, not for one of them.
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Invoke-Timed "$folder\Uninstall.exe" '/S' $env:RUNNER_TEMP | Out-Null
    while (($left = @(Get-Left $folder)) -and $clock.Elapsed.TotalSeconds -lt 60) { Start-Sleep -Milliseconds 100 }
    $report.uninstalls += [ordered]@{ what = $what; before = $before; ms = [Math]::Round($clock.Elapsed.TotalMilliseconds); left = $left }
    foreach ($thing in 'folder', 'shortcut', 'uninstall entry', 'start value') { Check ($thing -notin $left) "$what loses its $thing" }
    # Its copy must have ended too, so it cannot touch the next install.
    while (($copy = @(Get-Process | Where-Object { $_.Path -like '*\~nsu*' })) -and $clock.Elapsed.TotalSeconds -lt 90) { Start-Sleep -Milliseconds 100 }
    Need (-not $copy) 'the copy of the uninstaller still runs'
    Test-Data "removing $what"
}
try {
    # Proves the reader on a shortcut whose target is known, before it judges the product.
    $sample = "$env:RUNNER_TEMP\读 sample"; New-Item -ItemType Directory $sample | Out-Null
    'sample' | Set-Content -LiteralPath "$sample\clept.exe"
    [Shortcut]::Write("$sample\sample.lnk", "$sample\clept.exe")
    $report.reader = [Shortcut]::Read("$sample\sample.lnk")
    Need (Same $report.reader "$sample\clept.exe") "the shortcut reader gave $($report.reader)"

    $setups = @{}; $payloads = @{}; $decoders = @{}; $zips = @{}
    foreach ($arm in 'old', 'new') {
        $setup = Get-Item "$Study\$arm\*-Setup.exe"; $zip = Get-Item "$Study\$arm\*-portable.zip"
        Need ((Get-Sha $setup.FullName) -eq $pinned[$arm]) "the $arm setup is not the stored one"
        Need ((Get-Sha $zip.FullName) -eq $pinned.zip) "the $arm ZIP is not the stored one"
        $inside = "$env:RUNNER_TEMP\inside-$arm"
        7z x $setup.FullName "-o$inside" -y | Out-Null
        Need (-not $LASTEXITCODE) '7-Zip cannot open the setup'
        $setups[$arm] = $setup.FullName
        $payloads[$arm] = (Get-ChildItem -LiteralPath $inside -Recurse -Filter app.7z).FullName
        $decoders[$arm] = (Get-ChildItem -LiteralPath $inside -Recurse -Filter 7zdec.exe).FullName
        Need ((Get-Sha $decoders[$arm]) -eq $pinned.decoder) "the $arm setup does not carry the pinned x64 decoder"
        $zips[$arm] = "$env:RUNNER_TEMP\zip-$arm"
        Expand-Archive $zip.FullName $zips[$arm]
        $listing = 7z l -slt $payloads[$arm]
        $report.packages[$arm] = [ordered]@{
            setup = $setup.Length; setup_sha256 = Get-Sha $setup.FullName
            payload = (Get-Item -LiteralPath $payloads[$arm]).Length; payload_sha256 = Get-Sha $payloads[$arm]
            zip = $zip.Length; zip_sha256 = Get-Sha $zip.FullName; decoder_sha256 = Get-Sha $decoders[$arm]
            methods = @($listing | Select-String '^Method = ' | ForEach-Object Line | Sort-Object -Unique)
        }
    }
    $want = [ordered]@{}
    foreach ($name in $names) { $want[$name] = Get-Sha "$($zips.new)\$name" }
    $report.files = $want
    Need (@(Get-ChildItem $zips.new -Recurse).Count -eq 4) 'the ZIP does not hold four files'
    Need (-not (Get-Left $standard) -and -not (Test-Path -LiteralPath $data)) 'the machine is not fresh'

    # Stands for a person's settings and history.
    New-Item -ItemType Directory $data | Out-Null
    $kept = @{}
    foreach ($name in 'settings-of-the-study.txt', 'history-of-the-study.bin') {
        $bytes = [byte[]]::new(70000); [Random]::new($name.Length).NextBytes($bytes)
        [IO.File]::WriteAllBytes("$data\$name", $bytes); $kept["$data\$name"] = Get-Sha "$data\$name"
    }
    foreach ($arm in ($Machine % 2 ? ('old', 'new') : ('new', 'old'))) {
        Install $setups[$arm] $unicode | Out-Null
        Test-Installed $unicode "$arm in the Unicode folder"; Uninstall $unicode "$arm in the Unicode folder"
        Install $setups[$arm] '' | Out-Null
        Test-Installed $standard "$arm in the default folder"; Uninstall $standard "$arm in the default folder"
    }
    Install $setups.old '' | Out-Null
    Test-Installed $standard 'old before the upgrade'
    Install $setups.new '' | Out-Null
    Test-Installed $standard 'new over old'; Uninstall $standard 'new over old'

    foreach ($kind in 'install', 'decoder') {
        foreach ($pair in 1..20) {
            $order = ($Machine + $pair) % 2 ? ('old', 'new') : ('new', 'old')
            foreach ($arm in $order) {
                if ($kind -eq 'install') {
                    $folder = $unicode
                    $took = Install $setups[$arm] $folder
                } else {
                    $folder = "$env:RUNNER_TEMP\decoded"; New-Item -ItemType Directory $folder | Out-Null
                    $took = Invoke-Timed $decoders[$arm] "e `"$($payloads[$arm])`"" $folder
                }
                $report.times += [ordered]@{ kind = $kind; pair = $pair; arm = $arm; first = $arm -eq $order[0]; ms = [Math]::Round($took, 3) }
                foreach ($name in $names) { if ((Get-Sha "$folder\$name") -ne $want[$name]) { throw "$kind of $arm gave a wrong $name in pair $pair" } }
                Remove-Item -LiteralPath $folder -Recurse -Force
            }
        }
        Check $true "all 40 timed runs of the $kind gave the right files"
    }
    $failed = @($report.checks | Where-Object { -not $_.ok })
    if ($failed) { throw "$($failed.Count) checks failed: $($failed.what -join '; ')" }
    $report.complete = $true
} catch {
    $report.error = "$_ $($_.InvocationInfo.PositionMessage)"; throw
} finally {
    $report | ConvertTo-Json -Depth 6 | Set-Content "$Output\study-$Machine.json"
}
