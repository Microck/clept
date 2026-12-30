#Requires -Version 7.4
# Temporary: compares two Setup.exe files made from the same binaries, on a disposable GitHub machine.
param([string]$Study, [int]$Machine, [string]$Output)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Only for machines of GitHub Actions' }
$env:PATH += ';C:\Program Files\7-Zip'
$names = 'LICENSE', 'THIRD-PARTY-NOTICES.md', 'clept-window.exe', 'clept.exe'
$decoder = 'adf62bfb345ea21e32eafc14d9aedc6fe064cfab2a0bcb972b28c435f1ef1dc4'
$link = "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Clept.lnk"
$entry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Clept'
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$standard = "$env:LOCALAPPDATA\Programs\Clept"
$unicode = "$env:RUNNER_TEMP\Clept 安装"
$data = "$env:LOCALAPPDATA\Clept"
$hash = { param($path) (Get-FileHash -LiteralPath $path).Hash.ToLower() }
New-Item -ItemType Directory -Force $Output | Out-Null
$report = [ordered]@{
    machine = $Machine; image = $env:ImageVersion; processor = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name.Trim()
    windows = (Get-CimInstance Win32_OperatingSystem).Version; defender = (Get-MpComputerStatus -ErrorAction SilentlyContinue).RealTimeProtectionEnabled
    packages = [ordered]@{}; checks = @(); times = @()
}
function Pass($what) { $report.checks += $what; Write-Host "OK $what" }
function Need($condition, $what) { if (-not $condition) { throw "FAILED $what" }; Pass $what }
# Waits for the process itself. The installer's own children end before it does.
function Invoke-Timed($file, $arguments, $folder) {
    $start = [Diagnostics.ProcessStartInfo]::new($file, $arguments)
    $start.WorkingDirectory = $folder; $start.UseShellExecute = $false; $start.CreateNoWindow = $true
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($start); $process.WaitForExit(); $clock.Stop()
    if ($process.ExitCode) { throw "$file ended with $($process.ExitCode)" }
    $clock.Elapsed.TotalMilliseconds
}
function Install($setup, $folder) { Invoke-Timed $setup ($folder ? "/S /D=$folder" : '/S') $env:RUNNER_TEMP }
function Test-Installed($folder, $what) {
    $found = Get-ChildItem -LiteralPath $folder -Recurse | ForEach-Object Name | Sort-Object
    Need (($found -join '|') -eq ((@($names) + 'Uninstall.exe' | Sort-Object) -join '|')) "$what holds the four files and Uninstall.exe"
    foreach ($name in $names) { Need ((& $hash "$folder\$name") -eq $want[$name]) "$what has the same $name as the ZIP" }
    $target = (New-Object -ComObject WScript.Shell).CreateShortcut($link).TargetPath
    Need ((Test-Path -LiteralPath $link) -and (Split-Path $target -Leaf) -eq 'clept.exe') "$what has its shortcut ($target)"
    Need ((Get-ItemProperty $entry).InstallLocation -eq $folder) "$what has its uninstall entry"
}
function Uninstall($folder, $what) {
    Set-ItemProperty $run -Name Clept -Value 'left by the study'
    # It copies itself to the temporary folder and returns before it is done.
    Invoke-Timed "$folder\Uninstall.exe" '/S' $env:RUNNER_TEMP | Out-Null
    $clock = [Diagnostics.Stopwatch]::StartNew()
    while ((Test-Path $entry) -and $clock.Elapsed.TotalSeconds -lt 30) { Start-Sleep -Milliseconds 100 }
    Need (-not (Test-Path -LiteralPath $folder) -and -not (Test-Path -LiteralPath $link) -and -not (Test-Path $entry)) "$what is removed with its shortcut and entry"
    Need ($null -eq (Get-ItemProperty $run).PSObject.Properties['Clept']) "$what no longer starts with Windows"
    foreach ($file in $kept.Keys) { Need ((& $hash $file) -eq $kept[$file]) "$what leaves $(Split-Path $file -Leaf) alone" }
}
try {
    $setups = @{}; $payloads = @{}; $decoders = @{}; $zips = @{}
    foreach ($arm in 'old', 'new') {
        $setup = Get-Item "$Study\$arm\*-Setup.exe"; $zip = Get-Item "$Study\$arm\*-portable.zip"
        $inside = "$env:RUNNER_TEMP\inside-$arm"
        7z x $setup.FullName "-o$inside" -y | Out-Null
        if ($LASTEXITCODE) { throw '7-Zip cannot open the setup' }
        $setups[$arm] = $setup.FullName
        $payloads[$arm] = (Get-ChildItem -LiteralPath $inside -Recurse -Filter app.7z).FullName
        $decoders[$arm] = (Get-ChildItem -LiteralPath $inside -Recurse -Filter 7zdec.exe).FullName
        $zips[$arm] = "$env:RUNNER_TEMP\zip-$arm"
        Expand-Archive $zip.FullName $zips[$arm]
        $listing = 7z l -slt $payloads[$arm]
        $report.packages[$arm] = [ordered]@{
            setup = $setup.Length; setup_sha256 = & $hash $setup.FullName
            payload = (Get-Item -LiteralPath $payloads[$arm]).Length; payload_sha256 = & $hash $payloads[$arm]
            zip = $zip.Length; zip_sha256 = & $hash $zip.FullName; decoder_sha256 = & $hash $decoders[$arm]
            methods = @($listing | Select-String '^Method = ' | ForEach-Object Line | Sort-Object -Unique)
        }
        Need ($report.packages[$arm].decoder_sha256 -eq $decoder) "$arm carries the pinned x64 decoder"
    }
    $want = @{}
    foreach ($name in $names) {
        $want[$name] = & $hash "$($zips.new)\$name"
        Need ((& $hash "$($zips.old)\$name") -eq $want[$name]) "both ZIPs hold the same $name"
    }
    $report.files = $want
    Need (@(Get-ChildItem $zips.new -Recurse).Count -eq 4) 'the ZIP holds four files'

    # Stands for a person's settings and history.
    New-Item -ItemType Directory -Force $data | Out-Null
    $kept = @{}
    foreach ($name in 'settings-of-the-study.txt', 'history-of-the-study.bin') {
        $bytes = [byte[]]::new(70000); [Random]::new(7).NextBytes($bytes)
        [IO.File]::WriteAllBytes("$data\$name", $bytes); $kept["$data\$name"] = & $hash "$data\$name"
    }
    foreach ($arm in ($Machine % 2 ? ('old', 'new') : ('new', 'old'))) {
        Install $setups[$arm] $unicode | Out-Null
        Test-Installed $unicode "$arm in the Unicode folder"; Uninstall $unicode "$arm in the Unicode folder"
        Install $setups[$arm] '' | Out-Null
        Test-Installed $standard "$arm in the default folder"; Uninstall $standard "$arm in the default folder"
    }
    Install $setups.old '' | Out-Null; Install $setups.new '' | Out-Null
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
                foreach ($name in $names) { if ((& $hash "$folder\$name") -ne $want[$name]) { throw "$kind of $arm gave a wrong $name in pair $pair" } }
                Remove-Item -LiteralPath $folder -Recurse -Force
            }
        }
        Pass "all 40 timed runs of the $kind gave the right files"
    }
    $report.complete = $true
} catch {
    $report.error = "$_"; throw
} finally {
    $report | ConvertTo-Json -Depth 6 | Set-Content "$Output\study-$Machine.json"
}
