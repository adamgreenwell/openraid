# Windows driver signing, support, and uninstall policy

**Status:** policy draft with a Phase 0 test-signed spike. No production Windows driver, installer, or signed release binary exists yet. The support matrix and procedures below are the planned v1 contract; they are validated only after the x64 Storport driver passes the VM and physical lanes. This document is the reference for issues #15 and #71.

## 1. Scope

OpenRAID's Windows data plane is planned as an x64 Storport virtual miniport that presents OpenRAID arrays as virtual SCSI disks. This policy covers:

- development/test signing in the lab;
- production driver signing and certification through Microsoft;
- the planned Windows support matrix;
- release build and verification steps;
- clean uninstall and support boundaries.

It does not claim that any of these steps have been completed on real hardware. The Windows test-signing spike (#15) has been built and validated in a disposable x64 Windows 11 VM: a root-enumerated 16 MiB read-only RAM disk installs, serves a verified byte pattern, refuses writes, unloads and reinstalls, and runs clean under Driver Verifier. This is a Phase 0 vehicle, not a production data plane; the evidence is recorded in the [Storport spike README](../drivers/windows/openraid-storport/README.md).

## 2. Planned support matrix

| Target | Status | Notes |
| --- | --- | --- |
| Windows 11 x64, 24H2 and later | **Planned initial target** | Test plan uses a dedicated Windows 11 x64 VM on Hyper-V and a physical x64 machine. Exact builds are recorded during qualification. Microsoft's April 2026 kernel trust policy applies to Windows 11 24H2, 25H2, 26H1, and future Windows 11 releases |
| Windows 11 x64, earlier than 24H2 | Not targeted | No compatibility claim; may be evaluated only if the supported floor is extended |
| Windows 10 x64 | Not supported for v1 | Microsoft support ended October 14, 2025; no new product support is planned |
| Windows Server 2025 x64 | Same signing policy, not an initial target | May be evaluated after the Windows 11 lane passes |
| Windows ARM64 | Out of scope for the kernel driver | User-mode app/service/CLI/installer smoke tests may use an ARM64 VM; the x64 Storport driver cannot load there. A separately staffed ARM64 port would be a new project |
| Boot from an OpenRAID volume | Out of scope | The driver and service start after Windows boots |
| Other Windows editions/architectures | Not supported | No claim until tested and added to this matrix |

These rows are the published boundary, not a claim of current validation. Until the driver exists and passes the VM and physical lanes, Windows support is **planned**.

## 3. Development and lab signing

Development and lab machines may use test signing; end users must not.

On a dedicated x64 Windows test VM (Secure Boot off in the VM, snapshot before changes):

```powershell
bcdedit /set testsigning on
# Reboot the VM, then confirm the test-signing watermark/state.
bcdedit /enum {current}
```

Build the driver with the Windows Driver Kit (WDK) and the matching Visual Studio build tools for the selected Windows 11 target. Test signing uses a lab test certificate or Microsoft's test-signing mode; it must never be distributed and must not be described as production signing. The test VM is disposable and must not pass through host disks or personal data.

For verification:

- enable Driver Verifier on the test driver with the standard flags (for example `verifier /standard /driver openraid.sys`) and keep the VM recoverable;
- install/unload through the normal device and service mechanisms the driver will use;
- record install, unload, Driver Verifier results, Secure Boot/test-signing state, and the exact Windows build;
- run the physical x64 lane only with expendable disks after the VM gates pass.

## 4. Production signing route

Microsoft controls kernel-mode driver trust. Starting with Windows 10 version 1607, Windows does not load new kernel-mode drivers unless they are signed through the Microsoft Hardware Dev Center (also exposed through Partner Center). Cross-signed drivers are not a production path; Microsoft's April 2026 policy removes default trust for cross-signed kernel drivers on Windows 11 24H2, 25H2, 26H1, Windows Server 2025, and future releases.

### Certificates and accounts

- Register a **Windows Hardware Dev Center / Partner Center** account for the organization that will publish the driver.
- Establish the account with an **EV code-signing certificate** as required by Microsoft; a standard code-signing certificate or a certificate in a software key store is not sufficient for initial account verification. Expect identity verification and certificate procurement lead time, so start this before the driver is feature-complete.
- Associate the code-signing certificate(s) that will sign submissions with the dashboard account. Each submission CAB is signed with an associated certificate before upload.
- Keep signing keys in hardware/HSM-backed storage with least privilege and multi-person control. No signing key or certificate belongs in this repository, pull-request jobs, or the public release metadata.
- The project does not yet have a Windows Partner Center signing account or EV certificate. This is a maintainer/credential action tracked with #71.

### Attestation signing versus WHCP/HLK certification

There are two Microsoft routes, and the project must not blur them:

| Route | What it does | Use for OpenRAID |
| --- | --- | --- |
| **Attestation signing** | Microsoft signs the submitted driver package without running the full HLK suite; it does not make the driver Windows Certified | Development and pre-release testing only, per current Microsoft guidance. It is not the route for retail or Windows Update publication |
| **WHCP certification (HLK/WHQL)** | The driver package is tested with the Windows Hardware Lab Kit and certified under the Windows Hardware Compatibility Program; Microsoft signs the certified driver | Required production route for retail distribution and Windows Update. Microsoft has announced further tightening for retail drivers (reported for H2 2027); verify the current requirement with Microsoft before release |

Microsoft documentation currently describes attestation signing as a testing-only path and identifies WHCP certification as the production certification route. Signing requirements can change; confirm the current rules in the Microsoft documentation and Partner Center before building a release candidate.

### Release build steps

1. Build the x64 driver and package from the tagged, locked source tree with the pinned WDK/Visual Studio toolchain; no PR-supplied binaries.
2. Create the INF, catalog, version resources, and CAB package using the WDK tooling (`stampinf`, `inf2cat`, and the packaging steps required by the dashboard).
3. Sign the submission CAB with the associated EV code-signing certificate.
4. Submit to the Hardware Dev Center for the chosen route (attestation for pre-release testing, or WHCP/HLK for production). For WHCP, run the required HLK tests on the supported Windows 11 x64 target and submit the results with the package.
5. Download the Microsoft-signed driver package and verify it with `signtool verify /kp /pa /v <file>` as well as the project's checksum/SBOM procedure in [`release-process.md`](release-process.md).
6. Embed the signed driver package in the installer built by the protected release job. Release jobs run only from a protected, signed tag; pull-request jobs never receive signing credentials.
7. Record the Windows build numbers, driver version, signature verification output, HLK/WHCP result, SBOM, and SHA-256 checksums in the release record. Publish checksums alongside every package.

The release process is also governed by [`ci-release-gates.md`](ci-release-gates.md) and [`release-process.md`](release-process.md).

## 5. Installation and clean uninstall

The installer does not exist yet. The intended user-facing procedure is:

- Install the signed package through the signed installer. The installer copies the driver package into the Windows driver store and registers the OpenRAID service. No test-signed driver is ever offered to end users.
- Uninstall only after stopping array activity, unmounting/verifying no volume is in use, and taking a backup. The planned uninstall sequence is:
  1. stop the OpenRAID service and disable automatic start;
  2. remove the virtual device/driver package through the installer or `pnputil /delete-driver <oemNN.inf> /uninstall /force` (select the correct `oemNN.inf` from `pnputil /enum-drivers`; never remove unrelated drivers);
  3. remove the service with `sc.exe delete OpenRAID` if the installer did not remove it;
  4. remove the application and any remaining store package;
  5. reboot, then verify the driver package is absent (`pnputil /enum-drivers`) and the device/service is absent (`Get-PnpDevice`, `sc.exe query OpenRAID`).
- The installer's exact file names, service name, and rollback path will be frozen with the installer and tested on the VM and physical lanes before publication. On lab machines, also turn test signing back off (`bcdedit /set testsigning off`) and re-enable Secure Boot after the driver is removed.
- If an array is degraded or rebuilding, do not uninstall or reboot until the array state and recovery procedure have been reviewed. The recovery runbooks and support policy take precedence.

## 6. Known limitations and support boundaries

- No production x64 Storport driver, installer, signed release binary, or production Windows support-matrix validation exists yet. A test-signed root-enumerated read-only RAM-disk spike (#15) has been validated in the x64 VM; see the [spike README](../drivers/windows/openraid-storport/README.md). All Windows production targets are planned.
- x64 only. Windows ARM64 kernel drivers are out of scope; ARM64 VMs cover user-mode smoke tests only.
- No boot support; no Windows Update or inbox-driver integration; the service must be running for arrays to appear.
- Attestation signing is not production certification; do not distribute test-signed or attestation-only builds as supported releases.
- Cross-signed kernel drivers are not supported; no legacy signing workaround is offered.
- The exact Windows 11 builds, HLK tests, and any Windows Server support are confirmed only during qualification. The physical x64 lane and VM lane are prerequisites.
- Microsoft signing policy is changing (April 2026 kernel trust change, reported further tightening for retail drivers). Re-verify requirements before each release.
- The project has no Windows Partner Center account or EV certificate yet; obtaining them is a release prerequisite.

## 7. Checklist for closing the Windows signing work

- [ ] Windows Partner Center / Hardware Dev Center account established with an EV code-signing certificate.
- [ ] x64 driver builds in the protected release environment from the tagged source.
- [x] Test-signing and Driver Verifier results recorded from the x64 Windows 11 VM (#15); see the [spike README](../drivers/windows/openraid-storport/README.md).
- [ ] Physical x64 lane validation completed with expendable disks.
- [ ] WHCP/HLK certification completed for production; attestation-only builds marked pre-release.
- [ ] Signed package verified with `signtool verify /kp /pa /v`; checksums and SBOM published.
- [ ] Installer install/uninstall tested on clean VM and physical machine.
- [ ] Supported Windows builds and limitations published in the user manual and compatibility page.

## 8. References

- [Driver signing policy (Microsoft Learn)](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/kernel-mode-code-signing-policy--windows-vista-and-later-)
- [Driver code signing requirements](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-reqs)
- [Attestation signing](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-attestation)
- [Hardware certification submissions (WHCP/HLK)](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/hardware-certification-submissions)
- [Removing trust for the cross-signed driver program (Microsoft Tech Community, April 2026)](https://techcommunity.microsoft.com/blog/windows-itpro-blog/advancing-windows-driver-security-removing-trust-for-the-cross-signed-driver-pro/4504818)
- [The Testsigning boot configuration option](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/the-testsigning-boot-configuration-option)
- [Driver Verifier](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/driver-verifier)
- [PnPUtil command syntax](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax)
