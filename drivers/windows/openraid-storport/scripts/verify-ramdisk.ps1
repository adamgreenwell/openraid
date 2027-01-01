# Verifies the OpenRAID Storport test-signing spike disk from inside Windows.
# Run as Administrator in the x64 test VM.
#
# Expected disk: 16,777,216-byte read-only RAM disk whose contents follow
#   byte[offset] = (offset * 13 + 7) & 0xFF
# This script only reads the disk except for one deliberate write attempt that
# must be refused.

$ErrorActionPreference = 'Stop'
$expectedSize = 16777216

$disks = @(Get-Disk | Where-Object { $_.Size -eq $expectedSize -or $_.SerialNumber -eq 'OPENRAID-SPIKE-0001' })
if ($disks.Count -eq 0) {
    Write-Output 'FAIL: OpenRAID RAM disk not found. Disks:'
    Get-Disk | Select-Object Number,FriendlyName,SerialNumber,Size,BusType,IsReadOnly | Format-Table -AutoSize | Out-String | Write-Output
    exit 1
}
$disk = $disks[0]
Write-Output ("Disk: Number={0} FriendlyName='{1}' SerialNumber='{2}' Size={3} BusType={4} IsReadOnly={5}" -f `
    $disk.Number, $disk.FriendlyName, $disk.SerialNumber, $disk.Size, $disk.BusType, $disk.IsReadOnly)
if ($disk.Size -ne $expectedSize) {
    Write-Output ("FAIL: size {0} != {1}" -f $disk.Size, $expectedSize)
    exit 1
}

$path = "\\.\PhysicalDrive$($disk.Number)"

function Read-Sector([string]$devicePath, [long]$offset, [int]$count) {
    # Use an explicitly sized stream buffer. The default FileStream buffer is
    # 4 KiB, so a 512-byte read of the final sector would ask the device for
    # more sectors than the disk has, and Windows would turn that valid
    # over-read into ERROR_SECTOR_NOT_FOUND before returning any data.
    $stream = [System.IO.FileStream]::new($devicePath, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite, $count, [System.IO.FileOptions]::None)
    try {
        [void]$stream.Seek($offset, [System.IO.SeekOrigin]::Begin)
        $buffer = New-Object byte[] $count
        $read = 0
        while ($read -lt $count) {
            $n = $stream.Read($buffer, $read, $count - $read)
            if ($n -le 0) { break }
            $read += $n
        }
        if ($read -ne $count) { throw "short read: $read of $count at $offset" }
        return $buffer
    } finally {
        $stream.Dispose()
    }
}

function Test-Pattern([byte[]]$bytes, [long]$offset, [string]$label) {
    for ($i = 0; $i -lt $bytes.Length; $i++) {
        $expected = [byte]((($offset + $i) * 13 + 7) -band 0xFF)
        if ($bytes[$i] -ne $expected) {
            [Console]::Out.WriteLine(("FAIL: pattern mismatch in {0} at absolute offset {1}: got 0x{2:X2}, expected 0x{3:X2}" -f $label, ($offset + $i), $bytes[$i], $expected))
            return $false
        }
    }
    [Console]::Out.WriteLine(("PASS: {0} at offset {1} matches documented pattern" -f $label, $offset))
    return $true
}

$ok = $true
$offset0 = 0
$offsetLast = $expectedSize - 512
$offsetMid = 1234L * 512

# Keep each result in its own variable: PowerShell's boolean operators treat
# any non-empty pipeline output as true, so mixing messages and the return
# value would mask a mismatch.
$r = Test-Pattern (Read-Sector $path $offset0 512) $offset0 'sector 0'
$ok = $ok -and $r
$r = Test-Pattern (Read-Sector $path $offsetLast 512) $offsetLast 'last sector'
$ok = $ok -and $r
$r = Test-Pattern (Read-Sector $path $offsetMid 512) $offsetMid 'sector 1234'
$ok = $ok -and $r

# The disk must refuse writes. Opening for write may fail, or the write itself
# must fail; either outcome demonstrates read-only behavior.
$writeRefused = $false
try {
    $stream = [System.IO.File]::Open($path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::ReadWrite, [System.IO.FileShare]::ReadWrite)
    try {
        [void]$stream.Seek($offset0, [System.IO.SeekOrigin]::Begin)
        $probe = New-Object byte[] 512
        $stream.Write($probe, 0, $probe.Length)
        $stream.Flush()
    } finally {
        $stream.Dispose()
    }
    Write-Output 'FAIL: write to the RAM disk unexpectedly succeeded'
} catch [System.IO.IOException] {
    $writeRefused = $true
    Write-Output ("PASS: write refused with IOException: {0}" -f $_.Exception.Message)
} catch [System.UnauthorizedAccessException] {
    $writeRefused = $true
    Write-Output ("PASS: write refused with UnauthorizedAccessException: {0}" -f $_.Exception.Message)
}
if (-not $writeRefused) { $ok = $false }

# Confirm data is still the original pattern after the attempted write.
$r = Test-Pattern (Read-Sector $path $offset0 512) $offset0 'sector 0 after write attempt'
$ok = $ok -and $r

if ($ok) {
    Write-Output 'RESULT: PASS'
    exit 0
} else {
    Write-Output 'RESULT: FAIL'
    exit 1
}
