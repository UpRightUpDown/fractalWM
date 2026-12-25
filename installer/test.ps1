# Installs fractalWM, starts it, installs over it, and removes it while it runs. It removes a real
# installation too, so it is meant for a machine that has none, such as the one GitHub runs it on.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'

$exe = "$env:LOCALAPPDATA\Programs\fractalWM\fractalwm.exe"
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if (Test-Path $exe) { throw "fractalWM is already installed here: $exe" }

function Assert($what, $isSo) {
    if (-not $isSo) { throw "Not so: $what" }
    "ok: $what"
}
function Install {
    $done = Start-Process $Setup '/VERYSILENT', '/SUPPRESSMSGBOXES' -Wait -PassThru
    Assert 'the installer succeeds' ($done.ExitCode -eq 0)
}
function Start-Installed {
    Start-Process $exe
    # The program, and the copy that waits to put windows back.
    for ($i = 0; $i -lt 50 -and @(Get-Process fractalwm -ErrorAction Ignore).Count -lt 2; $i++) {
        Start-Sleep -Milliseconds 100
    }
    Assert 'fractalWM and its safety copy run' (@(Get-Process fractalwm -ErrorAction Ignore).Count -eq 2)
    # Its hidden window has to exist before anything can ask it to quit.
    Start-Sleep -Seconds 2
}
function Assert-Quit { Assert 'it was asked to quit' (-not (Get-Process fractalwm -ErrorAction Ignore)) }

Install
Assert 'the program is in place' (Test-Path $exe)
Assert 'it is in the Start menu' (Test-Path "$env:APPDATA\Microsoft\Windows\Start Menu\Programs\fractalWM.lnk")
Start-Installed

Install
Assert-Quit
Start-Installed

# A new Windows account may not have this key yet.
if (-not (Test-Path $run)) { New-Item $run -Force | Out-Null }
New-ItemProperty $run -Name fractalWM -Value "`"$exe`"" -Force | Out-Null
Start-Process "$(Split-Path $exe)\unins000.exe" '/VERYSILENT', '/SUPPRESSMSGBOXES' -Wait
# The uninstaller hands over to a copy of itself, so its own end comes a little early.
for ($i = 0; $i -lt 100 -and (Test-Path (Split-Path $exe)); $i++) { Start-Sleep -Milliseconds 100 }
Assert-Quit
Assert 'the program is gone' (-not (Test-Path (Split-Path $exe)))
Assert 'its saved files are gone' (-not (Test-Path "$env:LOCALAPPDATA\fractalWM"))
Assert 'it does not start at sign-in' (-not (Get-ItemProperty $run).PSObject.Properties['fractalWM'])
