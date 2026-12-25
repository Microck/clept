# Measuring on the laptop

The machines of GitHub have no graphics card. Ropy and ClipboardX draw with one, so they may look slower there than on a normal PC. This is the second place, and only by hand: a laptop with a Core i7-1355U, Intel Iris Xe graphics and Windows 11 Pro.

Its numbers go into their own file, `laptop.json.gz`. They are never mixed with those of GitHub, and the gate does not read them.

**Nobody starts this before the owner of the laptop has said yes to that very run.** No test may write to the clipboard of a computer that somebody uses, and this is the one exception.

The tools record everything that is copied. So they run in a temporary Windows account with the name `clept-bench`, which has no rights of an administrator. `measure.ps1` and the timer refuse every other account of a PC. `measure.ps1` also refuses an administrator, a remote desktop, a laptop on its battery and one with less than 6 GB of free memory. Each account of Windows has its own clipboard and its own Win+V history, so those of the owner stay as they are.

It takes about 15 minutes to prepare and 80 minutes to run. Nobody can use the laptop in that time.

## 1. Prepare, in your own account

1. Plug the laptop in. Save all your work.
2. Save every virtual machine, so that it gives its memory back. It need not be shut down.
3. Download the artifact `bench-package` from a run of the `bench` workflow on `main`.
4. Open Windows PowerShell as an administrator and unpack it, together with PowerShell 7. That one is only unpacked, not installed.

   ```powershell
   $ErrorActionPreference = 'Stop'
   New-Item -ItemType Directory C:\clept-bench
   Expand-Archive "$HOME\Downloads\bench-package.zip" C:\clept-bench
   $zip = 'C:\clept-bench\pwsh.zip'
   Invoke-WebRequest -UseBasicParsing https://github.com/PowerShell/PowerShell/releases/download/v7.6.11/PowerShell-7.6.11-win-x64.zip -OutFile $zip
   if ((Get-FileHash $zip).Hash -ne '6be9b24d7675e053209e4c7a388f01524d95c8eb083523b45ee40523d91a463a') { throw 'Not the pinned file' }
   Expand-Archive $zip C:\clept-bench\pwsh
   Get-ChildItem C:\clept-bench -Recurse -File | Unblock-File
   ```

5. Make the account in the same window. It asks for a password, which you need once. The two groups are the normal users and those who may read how much memory a program uses.

   ```powershell
   New-LocalUser clept-bench -Password (Read-Host -AsSecureString 'New password') -Description 'Temporary, for the benchmark of Clept'
   Add-LocalGroupMember -SID S-1-5-32-545 -Member clept-bench
   Add-LocalGroupMember -SID S-1-5-32-558 -Member clept-bench
   ```

6. Sign out of your account, and out of every other one. Switching the user is not enough, as your programs would go on.

## 2. Measure, in the account clept-bench

1. Sign in as `clept-bench` at the laptop itself. Say no to all offers of Windows, and never sign in there with a Microsoft account: that could share the clipboard with other computers.
2. Turn on "Do not disturb" and wait 15 minutes, as Windows sets up a new account in the background.
3. Press Win+R and start `C:\clept-bench\pwsh\pwsh.exe -ExecutionPolicy Bypass`.
4. Paste this, and then do not touch the laptop, its mouse or its lid until it is done:

   ```powershell
   Set-Location C:\clept-bench
   foreach ($tool in 'clept', 'ditto', 'copyq', 'ecopaste', 'ropy', 'clipboardx') {
       $own = if ($tool -eq 'clept') { @{ Package = 'clept.zip'; Commit = Get-Content commit.txt } } else { @{} }
       .\measure.ps1 -Tool $tool -Count 500 -Timer . -Output "runs\$tool" @own
   }
   ```

5. Sign out.

It stops at the first mistake. If Windows asks for an administrator, say no: a tool that wants one cannot be measured here.

A tool cannot be measured twice in one account, as it would find its old history. After a mistake, clean up as below and make the account again. The finished runs are kept, so only the missing tools have to run.

## 3. Clean up, in your own account

Open Windows PowerShell as an administrator:

```powershell
powershell -ExecutionPolicy Bypass -File C:\clept-bench\laptop-remove.ps1
```

It copies the measurements to your Downloads. Then it removes the account with all of its files and settings, its scheduled tasks and firewall rules, its recycle bin and `C:\clept-bench`. If it says that something is still in use, restart the laptop and start it again.

Windows itself keeps a few traces of every account that it ever had, such as lines in its event log. They hold nothing that was copied.

Now start the virtual machines again.

## 4. Store the numbers

In the repository, with the folders of all six tools:

```bash
python3 bench/gate.py laptop <folder of the measurements>/*
```

This checks the evidence, prints the table and writes `bench/windows/laptop.json.gz`. Look at `open.bmp` and `search.bmp` of each tool before you commit it.
