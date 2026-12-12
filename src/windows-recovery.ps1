# SteamOS Toolbox. Run locally in Windows PowerShell as administrator.
# Default: identify the data volume only. -Scan and -Repair are separate.
[CmdletBinding(DefaultParameterSetName='Identify')]
param(
    [Parameter(ParameterSetName='Scan')][switch]$Scan,
    [Parameter(ParameterSetName='Repair')][switch]$Repair
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$expectedPartition = [guid]'__GPT__'
$expectedSerial = '__NTFS__'

function Resolve-ToolboxDataVolume {
    $matchesById = @(Get-Partition | Where-Object {
        $_.Guid -and ([guid]$_.Guid -eq $expectedPartition)
    })
    if ($matchesById.Count -ne 1) { throw 'No unique matching GPT partition. Stop.' }
    $part = $matchesById[0]
    if ($part.IsBoot -or $part.IsSystem -or $part.IsHidden -or $part.IsOffline -or $part.IsReadOnly -or
        ([guid]$part.GptType -ne [guid]'ebd0a0a2-b9e5-4433-87c0-68b6b72699c7') -or
        ([string]$part.DriveLetter -notmatch '^[A-Z]$')) {
        throw 'Only an online non-system Microsoft Basic Data partition with a drive letter is supported.'
    }
    $volumes = @(Get-Volume -Partition $part)
    if ($volumes.Count -ne 1) { throw 'Ambiguous volume.' }
    $volume = $volumes[0]
    if ($volume.FileSystem -ne 'NTFS' -or $volume.DriveLetter -ne $part.DriveLetter -or
        -not $volume.UniqueId -or "$($volume.DriveLetter):" -eq $env:SystemDrive) {
        throw 'Unexpected file system, drive letter or system volume.'
    }
    $info = & "$env:SystemRoot\System32\fsutil.exe" fsinfo ntfsinfo "$($volume.DriveLetter):"
    # The serial precedes cluster counts and other hex fields in ntfsinfo.
    # Ignore localized label text. Never match a different numeric field later.
    $first = @($info | Where-Object { $_ -match '0x[0-9a-f]+\s*$' } | Select-Object -First 1)
    if ($LASTEXITCODE -ne 0 -or $first.Count -ne 1 -or
        $first[0] -notmatch ("0x" + $expectedSerial + "\s*$")) {
        throw 'Cannot confirm the 64-bit NTFS serial number.'
    }
    return $volume
}

$target = Resolve-ToolboxDataVolume
Write-Host "GPT $expectedPartition  NTFS $expectedSerial  Drive $($target.DriveLetter):  Bytes $($target.Size)"
if ($Repair) {
    Write-Warning 'This takes the selected volume offline and repairs it. Back up data and close all applications using it before continuing.'
    if ((Read-Host 'Type the entire NTFS serial number to continue') -cne $expectedSerial) {
        throw 'Cancelled. No repair requested.'
    }
}
if ($Scan -or $Repair) {
    $now = Resolve-ToolboxDataVolume
    if ($now.UniqueId -ne $target.UniqueId -or $now.DriveLetter -ne $target.DriveLetter -or $now.Size -ne $target.Size) {
        throw 'Volume changed. Stop.'
    }
    if ($Repair) {
        Repair-Volume -InputObject $now -OfflineScanAndFix -Confirm
    } else {
        Repair-Volume -InputObject $now -Scan
    }
}
Write-Host 'Review the result. Save your work and fully shut down Windows before returning to SteamOS.'
