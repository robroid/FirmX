<#
.SYNOPSIS
    Fixes common Windows USB disconnect / freeze issues on the Ajazz AJ139 Pro 4K
    receiver (VID_3554: PID_F567 4K, PID_F566 wired, PID_F511 1K) and all active
    USB Root Hubs / External USB Hubs by disabling USB power-off and USB Selective Suspend.
.NOTES
    Run this script from an elevated (Administrator) PowerShell window:
      powershell -ExecutionPolicy Bypass -File D:\Coding\FirmX\fix_usb_disconnects.ps1
#>

$isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator
)
if (-not $isAdmin) {
    Write-Warning "Please run this script in an Administrator PowerShell window."
    exit 1
}

function Get-AjazzAndHubPowerEntries {
    $hubIds = @(
        Get-PnpDevice -Class USB -Status OK -ErrorAction SilentlyContinue |
            Where-Object { $_.FriendlyName -match 'Hub' } |
            ForEach-Object { $_.InstanceId }
    )
    Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -ErrorAction SilentlyContinue |
        Where-Object {
            $name = $_.InstanceName
            ($name -match 'VID_3554|ROOT_HUB') -or
                ($hubIds | Where-Object { $name.StartsWith($_, [System.StringComparison]::OrdinalIgnoreCase) })
        }
}

Write-Host "1. Disabling 'Allow the computer to turn off this device to save power' on USB hubs & AJAZZ interfaces..." -ForegroundColor Cyan
$targets = @(Get-AjazzAndHubPowerEntries)

foreach ($t in $targets) {
    if ($t.Enable -eq $true) {
        $t | Set-CimInstance -Property @{ Enable = $false }
        Write-Host "   [FIXED] $($t.InstanceName) -> Enable = False" -ForegroundColor Green
    } else {
        Write-Host "   [OK]    $($t.InstanceName) already False"
    }
}

Write-Host "`n2. Disabling USB Selective Suspend (AC & DC) on the active power plan..." -ForegroundColor Cyan
powercfg /setacvalueindex SCHEME_CURRENT 2a737441-1930-4402-8d77-b2bebba308a3 48e6b7a6-50f5-4782-a5d4-53bb8f07e226 0
powercfg /setdcvalueindex SCHEME_CURRENT 2a737441-1930-4402-8d77-b2bebba308a3 48e6b7a6-50f5-4782-a5d4-53bb8f07e226 0
powercfg /setactive SCHEME_CURRENT
Write-Host "   [OK] USB Selective Suspend disabled for AC and DC." -ForegroundColor Green

Write-Host "`n3. Verification:" -ForegroundColor Cyan
Get-AjazzAndHubPowerEntries |
    Select-Object InstanceName, Enable | Format-Table -AutoSize

Write-Host "Done! Returning to FirmX..." -ForegroundColor Green
Start-Sleep -Milliseconds 2500
