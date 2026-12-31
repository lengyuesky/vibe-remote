[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)]
    [ValidateSet('server', 'client')]
    [string] $Role,
    [string] $Directory = (Join-Path $env:LOCALAPPDATA 'VibeRemote\bin'),
    [switch] $Remove
)

$ErrorActionPreference = 'Stop'
$identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
$taskName = "VibeRemote-$Role-$($identity.User.Value)"
$binary = [System.IO.Path]::GetFullPath((Join-Path $Directory "vibe-$Role.exe"))
$existing = Get-ScheduledTask -TaskName $taskName -TaskPath '\' -ErrorAction SilentlyContinue

if ($Remove) {
    if (-not $existing) { return }
    if ($existing.Actions.Count -ne 1 -or $existing.Actions[0].Execute -ne $binary) {
        throw 'The existing task points at a different program. Check the directory.'
    }
    if ($PSCmdlet.ShouldProcess($taskName, 'Stop and unregister this login task')) {
        if ($existing.State -eq 'Running') { Stop-ScheduledTask -InputObject $existing }
        Unregister-ScheduledTask -InputObject $existing -Confirm:$false
    }
    return
}

if ($existing) { throw 'A task already exists. Check it before installing again.' }
if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw "Missing program $binary" }
if ($Role -eq 'client') {
    & $binary status
    if ($LASTEXITCODE -ne 0) { throw 'Pair the client in a terminal first.' }
}
$action = New-ScheduledTaskAction -Execute $binary -WorkingDirectory $Directory
$who = New-ScheduledTaskPrincipal -UserId $identity.Name -LogonType Interactive -RunLevel Limited
$when = New-ScheduledTaskTrigger -AtLogOn -User $identity.Name
$settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -RestartCount 5 -RestartInterval (New-TimeSpan -Minutes 1)
if ($PSCmdlet.ShouldProcess($taskName, 'Register and start this login task')) {
    Register-ScheduledTask -TaskName $taskName -Action $action -Trigger $when -Principal $who -Settings $settings
    Start-ScheduledTask -TaskName $taskName
}
