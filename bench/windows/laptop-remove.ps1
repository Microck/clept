#Requires -RunAsAdministrator
<#
Removes everything that laptop.md put on the laptop: the account clept-bench with all that is in it, what
Windows keeps for that account elsewhere, and C:\clept-bench. The measurements go to Downloads first.

It can run again after it stopped half-way. It never looks at another account or folder.
#>
$ErrorActionPreference = 'Stop'
$name = 'clept-bench'
$base = 'C:\clept-bench'
Set-Location C:\

$user = Get-LocalUser | Where-Object Name -eq $name
$userProfile = if ($user) { Get-CimInstance Win32_UserProfile -Filter "SID='$($user.SID)'" }
if ($userProfile.Loaded) { throw "$name is still signed in. Sign it out, or restart the laptop, and try again" }

if (Test-Path "$base\runs") {
    $kept = Join-Path $env:USERPROFILE "Downloads\clept-bench-runs-$(Get-Date -Format yyyyMMdd-HHmmss)"
    Copy-Item "$base\runs" $kept -Recurse
    Write-Host "The measurements are in $kept"
}

if ($user) {
    $sid = $user.SID.Value
    $tasks = @(Get-ScheduledTask | Where-Object {
        $_.TaskName -like "*$sid*" -or $_.Principal.UserId -in $sid, $name, "$env:COMPUTERNAME\$name"
    })
    foreach ($task in $tasks) { Unregister-ScheduledTask -TaskPath $task.TaskPath -TaskName $task.TaskName -Confirm:$false }
    # The rules that Windows makes for the apps of each account, and those for a program inside of it.
    # Each goes by its name, as Remove-NetFirewallRule without one removes every rule of the laptop.
    $rules = @(Get-NetFirewallRule | Where-Object Owner -eq $sid | ForEach-Object Name)
    if ($userProfile) {
        $rules += @(Get-NetFirewallApplicationFilter | Where-Object Program -like "$($userProfile.LocalPath)\*" | ForEach-Object InstanceID)
    }
    foreach ($rule in $rules | Sort-Object -Unique) { Remove-NetFirewallRule -Name $rule }
    if ($userProfile) {
        # Its files and its part of the registry.
        $userProfile | Remove-CimInstance
        if (Test-Path $userProfile.LocalPath) { throw "$($userProfile.LocalPath) is still there. Restart the laptop and try again" }
    }
    $bin = "C:\`$Recycle.Bin\$sid"
    if (Test-Path -LiteralPath $bin) { Remove-Item -LiteralPath $bin -Recurse -Force }
    # Last, as everything above is found by its number.
    Remove-LocalUser $name
}
if (Test-Path $base) { Remove-Item $base -Recurse -Force }
Write-Host "The account $name and $base are gone"
