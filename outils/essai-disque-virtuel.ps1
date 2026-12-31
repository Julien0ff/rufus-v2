#Requires -RunAsAdministrator
# Essaie Rufus v2 sur un disque virtuel de 20 Go : aucune vraie clé n'est nécessaire.
$ErrorActionPreference = 'Stop'
$exe = 'Rufus-v2.exe', 'Rufus v2.exe', '..\Rufus-v2.exe' | ForEach-Object { Join-Path $PSScriptRoot $_ } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) { throw 'Placez Rufus-v2.exe dans le même dossier que ce script.' }
$vhd = Join-Path $env:TEMP 'rufus-v2-essai.vhdx'
if (Test-Path $vhd) { throw "$vhd existe déjà. Détachez-le puis supprimez-le avant de relancer." }

"create vdisk file=`"$vhd`" maximum=20480 type=expandable`nattach vdisk" | diskpart | Out-Null
try {
    $env:RUFUS_V2_VHD = '1'
    Write-Host 'Choisissez le disque virtuel de 21 Go dans Rufus v2, lancez, puis fermez la fenêtre.'
    Start-Process $exe -Wait
    $n = (Get-DiskImage $vhd).Number
    Get-Disk $n | Format-Table Number, PartitionStyle, Size
    Get-Partition -DiskNumber $n -ErrorAction SilentlyContinue | Get-Volume | Format-Table DriveLetter, FileSystemLabel, FileSystem, HealthStatus, Size
    Read-Host 'Entrée pour supprimer le disque virtuel'
} finally {
    "select vdisk file=`"$vhd`"`ndetach vdisk" | diskpart | Out-Null
    Remove-Item $vhd -ErrorAction SilentlyContinue
}
