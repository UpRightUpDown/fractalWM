# Installs fractalWM, starts it, installs over it twice, and removes it while it runs. It removes a
# real installation too, so it is meant for a machine that has none, such as the one GitHub runs it on.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'

$exe = "$env:LOCALAPPDATA\Programs\fractalWM\fractalwm.exe"
$saved = "$env:LOCALAPPDATA\fractalWM"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if (Test-Path $exe) { throw "fractalWM is already installed here: $exe" }

function Assert($what, $isSo) {
    if (-not $isSo) { throw "Not so: $what" }
    "ok: $what"
}
function Install($how) {
    $done = Start-Process $Setup $how -PassThru
    # Not with -Wait, because that waits for the fractalWM that the installer starts too.
    $null = $done.Handle
    Assert 'the installer ends by itself' ($done.WaitForExit(60000))
    Assert 'the installer succeeds' ($done.ExitCode -eq 0)
}
$silent = '/VERYSILENT', '/SUPPRESSMSGBOXES'
function Assert-Runs {
    # The program, and the copy that waits to put windows back.
    for ($i = 0; $i -lt 50 -and @(Get-Process fractalwm -ErrorAction Ignore).Count -lt 2; $i++) {
        Start-Sleep -Milliseconds 100
    }
    Assert 'fractalWM and its safety copy run' (@(Get-Process fractalwm -ErrorAction Ignore).Count -eq 2)
    # Its hidden window has to exist before anything can ask it to quit.
    Start-Sleep -Seconds 2
}
function Assert-Stopped {
    Assert 'it does not run' (-not (Get-Process fractalwm -ErrorAction Ignore))
}

Install $silent
Assert-Stopped
Assert 'the program is in place' (Test-Path $exe)
Assert 'it is in the Start menu' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\fractalWM.lnk")

# A layout of a monitor that is not here. It has to be there still after an update.
$day = [int][Math]::Floor(([DateTime]::UtcNow - [DateTime]'1970-01-01').TotalDays)
$layout = 'fractalWM layouts 1', "board`tsome desktop`tsome monitor`t0", "row`t1`t2", "desktop`t0.5",
    "stack`t0.5`t1`t0", "window`thidden`t1`t1`t1`t$day`tprogram`tclass`tkept title"
New-Item $saved -ItemType Directory -Force | Out-Null
[IO.File]::WriteAllText("$saved\layouts.txt", ($layout -join "`n") + "`n")
Start-Process $exe
Assert-Runs
$old = Get-Process fractalwm
Install $silent
Assert 'the old one is gone' (-not ($old | Where-Object { -not $_.HasExited }))
Assert-Runs
# The way a person does it: open the file, and touch nothing.
$old = Get-Process fractalwm
Install '/NORESTART'
Assert 'the old one is gone' (-not ($old | Where-Object { -not $_.HasExited }))
Assert-Runs
Assert 'the saved layout is kept' ([IO.File]::ReadAllText("$saved\layouts.txt").Contains('kept title'))

# The menu item "Dock administrator windows" does this, after Windows asked for permission.
$helper = "$env:ProgramFiles\fractalWM"
$user = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$done = Start-Process "$(Split-Path $exe)\fractalwm-helper.exe" '--install', $user -Wait -PassThru
Assert 'the helper is in place' ($done.ExitCode -eq 0 -and (Test-Path "$helper\fractalwm-helper.exe"))
Get-Process fractalwm | Stop-Process -Force
Start-Process $exe
Assert-Runs
Assert 'the helper runs, from its own folder' ((Get-Process fractalwm-helper).Path -eq "$helper\fractalwm-helper.exe")

# A new Windows account may not have this key yet.
if (-not (Test-Path $run)) { New-Item $run -Force | Out-Null }
New-ItemProperty $run -Name fractalWM -Value "`"$exe`"" -Force | Out-Null
$done = Start-Process "$(Split-Path $exe)\unins000.exe" '/VERYSILENT', '/SUPPRESSMSGBOXES' -Wait -PassThru
Assert 'the uninstaller succeeds' ($done.ExitCode -eq 0)
# The uninstaller hands over to a copy of itself, so its own end comes a little early.
for ($i = 0; $i -lt 100 -and (Test-Path (Split-Path $exe)); $i++) { Start-Sleep -Milliseconds 100 }
Assert-Stopped
Assert 'the program is gone' (-not (Test-Path (Split-Path $exe)))
Assert 'the helper is gone' (-not (Get-Process fractalwm-helper -ErrorAction Ignore) -and -not (Test-Path $helper))
Assert 'its task is gone' (-not (Get-ScheduledTask -TaskPath '\fractalWM\' -ErrorAction Ignore))
Assert 'its saved files are gone' (-not (Test-Path $saved))
Assert 'it does not start at sign-in' (-not (Get-ItemProperty $run).PSObject.Properties['fractalWM'])
