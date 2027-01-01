# OpenRAID Windows Storport test-signing spike

**Status:** Phase 0 feasibility vehicle for issue #15. It builds with the Windows Driver Kit and is test-signed for the dedicated x64 Windows 11 VM. It is **not** the production OpenRAID device or a supported release artifact.

The spike is a root-enumerated x64 Storport virtual miniport (`openraid.sys`) that exposes one fixed **16 MiB read-only RAM disk**. It proves that a minimal virtual miniport can be built, test-signed, installed, loaded, and read through the ordinary Windows storage stack without a real controller. It has no on-disk format, no RAID logic, no array management, and no connection to the OpenRAID service or ODF core.

For the production signing and support policy, see [`docs/windows-driver-signing.md`](../../../docs/windows-driver-signing.md). This README records the development test-signing route used for the spike.

## What it exposes

- One virtual adapter (`OpenRaidFindAdapter` sets `VirtualDevice = TRUE`), one bus, target 0, LUN 0.
- One 16 MiB, 512-byte-block, read-only direct-access disk.
- INQUIRY (standard and VPD pages 0x00, 0x80, 0x83), REPORT LUNS, TEST UNIT READY, READ CAPACITY(10/16), READ(10/16), MODE SENSE(6/10) with the caching page and write-protect bit, REQUEST SENSE, START STOP UNIT, SYNCHRONIZE CACHE, and VERIFY.
- WRITE(10/16) fails with CHECK CONDITION, DATA PROTECT / WRITE PROTECTED.
- Deterministic contents: for every byte offset, `byte[offset] = (offset * 13 + 7) & 0xFF`. The pattern is filled once in `HwInitialize`; normal I/O only reads it.
- No hardware interrupts, DMA, or real device access. `HwStartIo` completes every request synchronously with `StorPortNotification(RequestComplete, ...)`.

### Source layout

| File | Purpose |
| --- | --- |
| `src/openraid.h` | Constants, adapter extension, callback prototypes |
| `src/driver.c` | `DriverEntry`, `HwFindAdapter`, `HwInitialize`, `HwStartIo`, PnP and adapter-control callbacks, RAM-disk lifecycle |
| `src/scsi.c` | SCSI CDB validation and command handling |
| `openraid.inf` | Root-enumerated SCSIAdapter driver package |
| `openraid.vcxproj` | WDK MSBuild project (x64, `WindowsKernelModeDriver10.0`, WDM/Storport) |
| `scripts/verify-ramdisk.ps1` | Guest-side size/pattern/read-only verification |

## Build requirements

- Windows 11 x64 or Windows Server 2025 build host for building; the driver targets x64 only.
- Visual Studio 2022 Build Tools with the **Windows Driver Kit** individual component (`Component.Microsoft.Windows.DriverKit.BuildTools`) and WDK 10.0.26100.
- The build was exercised with VS 2022 Build Tools 17.14 and WDK 10.0.26100.

Build from an elevated prompt on the build host:

```powershell
& 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\MSBuild\Current\Bin\MSBuild.exe' `
    .\openraid.vcxproj /p:Configuration=Release /p:Platform=x64 /p:SignMode=Off /p:SpectreMitigation=false /t:Build /v:minimal
```

Outputs land in `build\x64\Release\` (`openraid.sys`, `openraid.pdb`).

**Spectre note:** this spike builds with `/p:SpectreMitigation=false` because the Spectre-mitigated MSVC libraries were not installed on the build host. A production driver must install the matching Spectre libraries and enable the mitigation. Do not ship a binary built with this workaround.

## Test signing (lab only)

Never use test signing on a personal or production machine. The following was performed on the dedicated lab VM.

On the build host, as Administrator:

```powershell
$cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=OpenRAID Test Driver' `
    -KeySpec Signature -KeyUsage DigitalSignature -KeyLength 2048 `
    -CertStoreLocation 'Cert:\LocalMachine\My' -NotAfter (Get-Date).AddYears(1) `
    -FriendlyName 'OpenRAID Test Driver'
Export-Certificate -Cert $cert -FilePath .\openraid-test.cer -Force

$signtool = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe'
$inf2cat  = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x86\Inf2Cat.exe'
$pkg = '.\build\x64\Release'
Copy-Item .\openraid.inf (Join-Path $pkg 'openraid.inf') -Force

& $signtool sign /v /fd SHA256 /sm /s My /n 'OpenRAID Test Driver' (Join-Path $pkg 'openraid.sys')
& $inf2cat /driver:$pkg /os:10_x64
& $signtool sign /v /fd SHA256 /sm /s My /n 'OpenRAID Test Driver' (Join-Path $pkg 'openraid.cat')
```

Copy `openraid.sys`, `openraid.inf`, `openraid.cat`, and `openraid-test.cer` into the test VM (for example `C:\openraid\`), together with `devcon.exe` from `C:\Program Files (x86)\Windows Kits\10\Tools\10.0.26100.0\x64\devcon.exe` and `scripts/verify-ramdisk.ps1`.

In the test VM, as Administrator:

```powershell
certutil -addstore -f Root C:\openraid\openraid-test.cer
certutil -addstore -f TrustedPublisher C:\openraid\openraid-test.cer
bcdedit /set testsigning on
Restart-Computer -Force
```

The VM must have **Secure Boot disabled** for test signing to take effect. If the VM was installed with vTPM and a Secure Boot template, shut it down and run `Set-VMFirmware -VMName <name> -EnableSecureBoot Off` on the Hyper-V host. The build host uses a self-signed test certificate; its private key stays on the build host and must not be copied to production or committed.

After reboot, confirm test signing is active before installing:

```powershell
bcdedit /enum '{current}' | Select-String -Pattern 'testsigning'
```

## Install and verify

In the test VM, as Administrator:

```powershell
C:\openraid\devcon.exe install C:\openraid\openraid.inf root\openraid
```

Then inspect and verify the disk:

```powershell
Get-Disk | Select-Object Number,FriendlyName,SerialNumber,Size,BusType,IsReadOnly | Format-Table -AutoSize
Get-PnpDevice -Class SCSIAdapter | Select-Object Status,FriendlyName,InstanceId | Format-Table -AutoSize
powershell -NoProfile -ExecutionPolicy Bypass -File C:\openraid\verify-ramdisk.ps1
```

The verification script finds the 16 MiB / serial `OPENRAID-SPIKE-0001` disk, reads sectors 0, 1234, and the last sector, checks the deterministic byte pattern, attempts a write and expects it to be refused, re-reads sector 0, and prints `RESULT: PASS`.

To exercise Driver Verifier, with the driver installed:

```powershell
verifier /standard /driver openraid.sys
Restart-Computer -Force
# after reboot: run verify-ramdisk.ps1 again
verifier /query
```

Then disable verification and reboot:

```powershell
verifier /reset
Restart-Computer -Force
```

## Validation results (Phase 0)

Validated on 2027-01-01 in a disposable Hyper-V Gen2 VM running **Windows 11 Pro x64 build 26300.9457** (4 vCPUs, 8 GiB RAM), with Secure Boot off, test signing enabled, and only the lab test certificate trusted. The VM had no host disks passed through.

- **Build and signing:** `openraid.sys` built with WDK 10.0.26100 / VS 2022 Build Tools 17.14; `Inf2Cat` passed for `10_x64`; `openraid.sys` and `openraid.cat` were signed with the lab test certificate, and the guest loaded the package after trusting that certificate in its Root and TrustedPublisher stores.
- **Install and enumeration:** `devcon install` reported `Drivers installed successfully`. `Get-PnpDevice -Class SCSIAdapter` showed `OpenRAID Read-Only RAM Disk (Test Spike)` with status `OK`, and `Get-Disk` reported disk 1 as `OPENRAID RO RAMDISK`, serial `OPENRAID-SPIKE-0001`, 16,777,216 bytes, bus type `Fibre Channel`, read-only `True`, online, RAW. The VM's system disk remained disk 0 and was not claimed by the driver.
- **Read-only data path:** `verify-ramdisk.ps1` reported `PASS` for sector 0, sector 1234, the last sector at offset 16776704, and sector 0 after a write attempt; the write was refused with `IOException: The request could not be performed because of an I/O device error`, and the final result was `RESULT: PASS`. The script uses an exact 512-byte stream buffer so .NET does not read past the end of the disk on the last sector.
- **Driver Verifier:** with `verifier /standard /driver openraid.sys` enabled, after a graceful restart `verifier /query` listed `MODULE: openraid.sys (load: 1 / unload: 0)` with special-pool statistics (one nonpaged allocation, 16,781,312 bytes) and the complete verification script passed again. `verifier /reset` followed by a graceful restart cleared the settings.
- **Unload and reinstall:** `devcon remove root\openraid` removed the device node, the virtual disk disappeared, and the `openraid` service stopped. Reinstalling with `devcon install` recreated the disk and the verification script passed again.

A hard VM reset immediately after enabling Driver Verifier can lose the verifier registry setting; use a graceful restart from inside the guest (`Restart-Computer` or `shutdown /r`) after changing verifier configuration.

## Uninstall

In the test VM, as Administrator:

```powershell
C:\openraid\devcon.exe remove root\openraid
Get-Disk | Select-Object Number,FriendlyName,Size | Format-Table -AutoSize
pnputil /enum-drivers
# Remove the published OpenRAID package (use the oemNN.inf name reported above):
# pnputil /delete-driver oemNN.inf /uninstall /force
certutil -delstore Root 'OpenRAID Test Driver'
certutil -delstore TrustedPublisher 'OpenRAID Test Driver'
bcdedit /set testsigning off
Restart-Computer -Force
```

After removing the test driver, re-enable Secure Boot on the Hyper-V VM if desired. Test signing and test certificates should not remain enabled outside lab use.

## Constraints and next steps

- Fixed-size, read-only, single-LUN, RAM-backed spike. No persistence, no ODF, no RAID, no array lifecycle, no control API service glue, no installer, no production signing.
- This proves the Storport virtual-miniport path only. It does not qualify a real controller, Storport hardware, power-loss behavior, or the physical x64 Windows lane.
- The production driver (#64 and related work) will replace the RAM disk with the shared OpenRAID core and will require the production signing route (Windows Hardware Dev Center/WHCP/HLK as applicable). See [`docs/windows-driver-signing.md`](../../../docs/windows-driver-signing.md).
