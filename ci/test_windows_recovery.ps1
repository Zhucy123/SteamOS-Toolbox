param([string]$ScriptPath)
$ErrorActionPreference = 'Stop'
if (-not $IsLinux) { throw 'Linux-only mock test.' }
$global:fixture_response = $env:TEST_SERIAL = '0123456789ABCDEF'
$global:fixture_seen = ''
$global:fixture_mode = 'OK'
$global:fixture_count = 0
function Get-Partition {
    $p = [pscustomobject]@{
        Guid='12345678-1234-1234-1234-123456789abc'
        GptType='ebd0a0a2-b9e5-4433-87c0-68b6b72699c7'
        IsBoot=($global:fixture_mode -eq 'boot')
        IsSystem=($global:fixture_mode -eq 'system')
        IsReadOnly=$false
        IsHidden=$false
        IsOffline=$false
        DriveLetter='E'
    }
    if ($global:fixture_mode -eq 'duplicate') { $p }
    $p
}
function Get-Volume {
    param($Partition)
    $global:fixture_count++
    $id = if ($global:fixture_mode -eq 'changed' -and $global:fixture_count -gt 1) { 'other' } else { 'verified' }
    [pscustomobject]@{FileSystem='NTFS'; DriveLetter=$Partition.DriveLetter; UniqueId=$id; Size=100000}
}
function Repair-Volume {
    param($InputObject,[switch]$Scan,[switch]$OfflineScanAndFix,[switch]$Confirm)
    if ($InputObject.UniqueId -ne 'verified') {throw 'Unexpected target'}
    $global:fixture_seen = "$Scan/$OfflineScanAndFix/$Confirm"
}
function Read-Host { return $global:fixture_response }
& $ScriptPath
if ($global:fixture_seen) {throw 'Default must only identify the volume'}
& $ScriptPath -Scan
if ($global:fixture_seen -ne 'True/False/False') {throw 'Wrong scan'}
& $ScriptPath -Repair
if ($global:fixture_seen -ne 'False/True/True') {throw 'Missing confirmation'}
foreach ($case in 'boot','system','duplicate','serial','changed','decline') {
    $global:fixture_mode = $case
    $global:fixture_seen = ''
    $global:fixture_count = 0
    $global:fixture_response = $env:TEST_SERIAL = '0123456789ABCDEF'
    if ($case -eq 'serial') { $env:TEST_SERIAL = '1111111111111111' }
    if ($case -eq 'decline') { $global:fixture_response = '' }
    $refused = $false
    try { & $ScriptPath -Repair } catch { $refused = $true }
    if (-not $refused -or $global:fixture_seen) { throw "Should refuse $case" }
}
Write-Output 'Windows recovery mock checks passed. No actual volume operation.'
