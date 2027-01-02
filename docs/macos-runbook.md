# macOS signing, approval, and lifecycle runbook

**Status:** Phase 0 draft. This runbook records the signing, notarization, and system-extension workflow validated while building the DriverKit software SCSI controller spike. It will be updated once the distribution entitlement is granted and the real adapter replaces the RAM-backed spike.

> **Direction:** The macOS data plane is being evaluated as a DriverKit software SCSI controller on macOS 27.3+ rather than a kernel extension. See [ADR 0004](decisions/0004-macos-driverkit-data-plane.md) (Proposed) and the [spike README](../spikes/macos-software-scsi/README.md). The kext notes below are included because the original plan and existing project issues reference kexts, and because kext signing is the reason for the pivot.

## 1. Requirements

- macOS 27.3 or newer on Apple Silicon for the DriverKit software-controller path (DriverKit 27.3 added the `kIOPropertySoftwareIOKey` software-controller mode and `UserCopyDataBuffer`).
- v1 targets Apple Silicon M-series Macs only (macOS 27.3+); no x86_64 slices are needed. Build the DriverKit extension for `arm64e` and the host app for `arm64`. Apple's own dexts are `arm64e`; an `arm64`-only dext activated but did not launch. Verify the installed copy with `lipo -info`. To replace a stale installed copy without SIP off, bump the extension version and reactivate; `systemextensionsctl uninstall` requires SIP off.
- Set `SKIP_INSTALL: YES` on an embedded dext target so the archive contains only the app; otherwise `xcodebuild -exportArchive` rejects the archive (`developer-id` method error).
- Xcode 27.3 with the DriverKit 27.3 SDK and command-line tools selected (`xcode-select -p` must point at the Xcode app).
- Acceptance of the Xcode license and first-launch components on the build/signing host (`sudo xcodebuild -license accept`, `sudo xcodebuild -runFirstLaunch`).
- A paid Apple Developer Program team (the Account Holder must submit entitlement requests if the team has multiple people).
- An App Store Connect **Team** API key with the **Developer** role for automatic provisioning and notarization, or an Apple ID signed in to Xcode with the same role. Note the Issuer ID, Key ID, and `.p8` key file. Individual API keys are not the supported notarization path; use a Team key.
- A dedicated test Mac that can be rebuilt or wiped. Never test system extensions or disable boot security on a machine holding irreplaceable data.

## 2. Entitlements

The DriverKit path needs an entitlement group granted to the team by Apple:

| Code | Entitlement | Notes |
| --- | --- | --- |
| DEXT | `com.apple.developer.driverkit` | Base DriverKit entitlement |
| DEXT | `com.apple.developer.driverkit.family.scsicontroller` | Family entitlement for the software SCSI controller |
| APP | `com.apple.developer.system-extension.install` | Lets the host app activate the extension |
| HELPER | `com.apple.developer.driverkit.userclient-access` | Array of dext bundle IDs the client process may connect to; carried by `com.adamgreenwell.openraid.StorageHelper` with value `[com.adamgreenwell.openraid.VirtualDisk]` |

Request all of the product's entitlements in one group at [developer.apple.com/system-extensions](https://developer.apple.com/system-extensions/); the request form is at [developer.apple.com/contact/request/system-extension](https://developer.apple.com/contact/request/system-extension/). No hardware transport entitlement is needed for a software controller (do not request USB, PCI, Networking, HID, or Block Storage Device entitlements).

Apple's [Requesting Entitlements for DriverKit Development](https://developer.apple.com/documentation/driverkit/requesting-entitlements-for-driverkit-development) page describes the process. Development provisioning profiles may include the DriverKit family entitlement while the distribution request is pending; distribution provisioning profiles require the granted group.

**Kext note:** A kext requires a Developer ID Application certificate with the kernel-extension capability (OID `1.2.840.113635.100.6.1.18`). A standard Developer ID Application certificate is not sufficient for kext notarization, and individual developer accounts are generally not approved for kext signing. A kext also requires users to set Reduced Security and manage kernel extensions on Apple Silicon. This is why the project is evaluating DriverKit.

## 3. Certificates and keychains

- **Development:** `Apple Development: <name> (<team>)`. Used for local/development builds.
- **Distribution:** `Developer ID Application: <name> (<team>)`. Used for notarized distribution outside the Mac App Store.
- Check identities with `security find-identity -v -p codesigning`. A standard Developer ID certificate has extension `1.2.840.113635.100.6.1.13`; a kext-enabled one additionally has `1.2.840.113635.100.6.1.18`.
- Keep signing keys in a dedicated keychain on the signing host, not a shared personal login keychain. For non-interactive builds, unlock it in the build session and set its partition list so `codesign` can use the key without a GUI prompt:

  ```bash
  KC="$HOME/Library/Keychains/openraid-signing.keychain-db"
  KC_PASS="$(cat "$HOME/.openraid/signing-keychain.pass")"
  security unlock-keychain -p "$KC_PASS" "$KC"
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$KC_PASS" "$KC"
  security list-keychains -d user -s "$KC" "$HOME/Library/Keychains/login.keychain-db"
  ```

- Never commit private keys, `.p8` files, passwords, or exported PKCS12 files. Delete temporary exports after moving them between machines.

## 4. App IDs and provisioning profiles

Use explicit bundle identifiers:

- Host app: `com.adamgreenwell.openraid` (activation/status only)
- DriverKit extension: `com.adamgreenwell.openraid.VirtualDisk`
- Storage helper: `com.adamgreenwell.openraid.StorageHelper` (user-client process; `com.apple.developer.driverkit.userclient-access` = `[com.adamgreenwell.openraid.VirtualDisk]`)

The driver extension is embedded in the host app at `Contents/Library/SystemExtensions/<dext-bundle-id>.dext`.

Automatic provisioning can be driven from the command line with the Team API key. This registers the test Mac when needed and creates development profiles:

```bash
xcodebuild \
  -project OpenRAIDVirtualDiskSpike.xcodeproj \
  -scheme OpenRAIDHost \
  -configuration Debug \
  -derivedDataPath build \
  DEVELOPMENT_TEAM=<TEAM_ID> \
  -allowProvisioningUpdates \
  -allowProvisioningDeviceRegistration \
  -authenticationKeyPath "$HOME/.openraid/keys/AuthKey_<KEY_ID>.p8" \
  -authenticationKeyID <KEY_ID> \
  -authenticationKeyIssuerID <ISSUER_ID> \
  OTHER_CODE_SIGN_FLAGS="--keychain $KC" \
  build
```

Inspect the generated profiles with `security cms -D -i <profile> | plutil -p -` and confirm the expected `com.apple.developer.*` keys. The development profile for the dext should contain `com.apple.developer.driverkit` and `com.apple.developer.driverkit.family.scsicontroller`. A profile can select only one entitlement group.

For distribution, after Apple grants the group, create Developer ID provisioning profiles for both App IDs with that group. Keep the distribution profiles out of the development build path.

## 5. Notarization

Store notary credentials once on the signing host, in the dedicated keychain:

```bash
xcrun notarytool store-credentials openraid-notary \
  --key "$HOME/.openraid/keys/AuthKey_<KEY_ID>.p8" \
  --key-id <KEY_ID> \
  --issuer <ISSUER_ID> \
  --keychain "$USER_KEYCHAIN"
```

The default validates the credentials against Apple. Verify with:

```bash
xcrun notarytool history --keychain-profile openraid-notary --keychain "$USER_KEYCHAIN"
```

For distribution builds, sign the app and embedded dext with the Developer ID Application certificate, enable hardened runtime, archive/export, sign the outer archive, submit with `xcrun notarytool submit <artifact> --keychain-profile openraid-notary --wait`, then staple with `xcrun stapler staple <artifact>` and verify with `spctl`. Notarize the host app package that contains the dext; keep the exact export/stapling steps in the release process when the real packages exist.

## 6. Development testing before distribution approval

Apple allows local development while an entitlement request is pending. On a **dedicated test Mac only**:

1. Enable developer mode so the system does not require the app to be in `/Applications`:

   ```bash
   sudo systemextensionsctl developer on
   ```

2. If the development profile still cannot satisfy the restricted entitlement check, temporarily disable SIP from Recovery (`csrutil disable`) — on Apple Silicon this is the Permissive Security state and requires console access in Recovery. Re-enable SIP after testing.
3. Build with the Apple Development identity and the development provisioning profile.
4. Install the app and approve the extension as described below.

SIP-off development testing proves the code can load; it does **not** prove the distribution flow. Re-enable SIP and retest with a notarized Developer ID build before release.

## 7. Install, approval, update, and removal

1. Copy the host app to `/Applications` and launch it. The app submits an `OSSystemExtensionRequest.activationRequest` for the dext bundle ID.
2. The system may request user approval. Approve the extension in **System Settings → General → Login Items & Extensions → Extensions → Driver Extensions** (click the info button next to Driver Extensions if the list is collapsed). The pane is under General, not Privacy & Security. `systemextensionsctl list` shows `[activated waiting for user]` until approved and an active state afterwards.
3. Verify the extension is active with `systemextensionsctl list`; check Console logs and `ioreg` for dext diagnostics.
4. **Update:** replace the app with a newer version using the same bundle IDs. The activation delegate returns `.replace` for a replacing extension. macOS may require user approval and, for some updates, a reboot.
5. **Remove:** use the host app's deactivation request (`OSSystemExtensionRequest.deactivationRequest`) or `systemextensionsctl uninstall <TEAM_ID> <BUNDLE_ID>`. `systemextensionsctl list` should no longer show the extension. `systemextensionsctl reset` removes all system extension state and is a last-resort test-machine recovery step.
6. **Failed load recovery:** check `systemextensionsctl list`, inspect `log show`/Console for the extension and `sysextd`, remove the extension, reboot the test Mac, and retry with a fresh development build. If the host app or dext was replaced while active, deactivate and reactivate it.

### Storage helper service

The storage helper is a separate LaunchDaemon, not part of system-extension approval. Build and stage the package, then install it with administrator authorization:

```bash
cd macos/OpenRAIDStorageHelper
sh scripts/package-helper.sh build/package
sudo sh scripts/install-helper-service.sh build/package
```

The installer verifies the package signature and writes:

- `/Library/Application Support/OpenRAID/OpenRAIDStorageHelper.app` (root:wheel; executable `Contents/MacOS/openraid-storage-helper`);
- `/Library/LaunchDaemons/com.adamgreenwell.openraid.StorageHelper.plist` (root:wheel; runs `openraid-storage-helper serve` as root, `RunAtLoad`, `KeepAlive` only on unsuccessful exit, `ThrottleInterval` 10s);
- logs under `/Library/Logs/OpenRAID/storage-helper.{out,err}.log`.

Check the service with `launchctl print system/com.adamgreenwell.openraid.StorageHelper` and `tail -f /Library/Logs/OpenRAID/storage-helper.out.log`. Remove it with:

```bash
sudo sh scripts/uninstall-helper-service.sh
```

Removal stops and removes the helper service and bundle, leaves logs in place, and does not unload the dext; remove the dext separately with the host app's Remove Driver flow. The packaged helper is ad-hoc signed for the dedicated test Mac; on a Mac with SIP enabled, AMFI can kill an ad-hoc binary carrying the restricted user-client entitlement until the distribution entitlement profile is granted. Package assembly, signing, and plist/entitlement verification are checked by `scripts/verify-package.sh` locally and in CI. Validated live on the M1: the install script returned 0, `launchctl print system/com.adamgreenwell.openraid.StorageHelper` showed `state = running`, the stdout log showed `serve: connected: version=1 capacityBytes=67108864 blockSize=512 readOnly=true` with an empty stderr log, and the process ran from the installed bundle. The uninstall script returned 0; afterwards the service was gone, the bundle directory was removed, no helper process remained, and the dext PID stayed stable. Logs were left under `/Library/Logs/OpenRAID`.

## 8. Security posture users must understand

- The DriverKit path requires user approval of a system extension. It does **not** require Reduced Security or a kext, which is the main advantage over the original kext proposal.
- The host app should run unprivileged; the dext receives only the entitlements needed for the SCSI controller family and user client.
- System extension activation is a privileged action; the host app must validate inputs from the dext and the dext must validate SCSI CDBs, LBA ranges, transfer lengths, and buffer sizes.
- A software controller performs no DMA mappings; use `UserCopyDataBuffer` and follow its ownership/release rules.
- Booting from an OpenRAID volume remains out of scope. The macOS adapter is loaded after the OS is running.

## 9. Troubleshooting

| Symptom | Likely cause | Action |
| --- | --- | --- |
| `[activated waiting for user]` | Approval not yet granted | Toggle the extension on in System Settings → General → Login Items & Extensions → Driver Extensions |
| `No profiles for ... were found` | Automatic signing not allowed to provision | Add `-allowProvisioningUpdates` and API-key authentication arguments |
| `Device ... isn't registered` | Test Mac not in the team's device list | Add `-allowProvisioningDeviceRegistration` with `-allowProvisioningUpdates` |
| `errSecInternalComponent` during `codesign` | Signing keychain is locked or not in the partition list | Unlock the keychain in the build session and run `security set-key-partition-list`; pass `OTHER_CODE_SIGN_FLAGS="--keychain $KC"` |
| Entitlement not permitted / profile mismatch | Distribution entitlement not granted or wrong profile selected | Confirm Apple granted the DriverKit group; rebuild profiles for the granted group |
| Extension fails to activate | Notarization/code-signing checks in development | Use a development build on a dedicated test Mac with developer mode (and, if needed, SIP off); inspect Console logs |
| Extension shows `[activated enabled]` but no dext process or LUN appears | Stale/`arm64` installed dext; or `kernelmanagerd` matches the dext but development code-signing checks block spawning (`Error Domain=NSPOSIXErrorDomain Code=8 "Exec format error"`, launchd `error=163: Security policy issue`) | Verify the installed dext is `arm64e`; bump the version to replace a stale copy; inspect `kernelmanagerd` logs. Development-signed system extensions require disabling SIP on the dedicated test Mac (from Recovery) and `sudo systemextensionsctl developer on`; `systemextensionsctl developer` itself reports that it cannot be used while SIP is enabled |
| Extension was active but disappears | Update or removal in progress; reboot pending | Check `systemextensionsctl list`, finish approval, or reactivate |

## 10. Current status and open items

- DriverKit software SCSI controller spike: builds and signs on the M1 (macOS 27.3.1, Xcode 27.3). The development provisioning profile now includes the M1's provisioning UDID (after clearing the stale Xcode profile cache and rebuilding with `-allowProvisioningUpdates -allowProvisioningDeviceRegistration`) and the SCSI controller family entitlement. With SIP disabled and developer mode enabled on the dedicated M1, the extension activates to `[activated enabled]`, the dext spawns, and `/dev/disk4` appears as a 64 MiB fixed SCSI disk with 512-byte logical blocks.
- LUN discovery and end-to-end filesystem I/O are validated on v0.1.7 with the dedicated M1. `diskutil eraseDisk APFS OpenRAIDTest disk4` partitions and mounts the 64 MiB RAM disk; a 16 MiB random write survives unmount and `diskutil mountDisk disk4` with a matching SHA-256; `diskutil verifyVolume` exits 0. Counters after the validation run: Tasks=823, Reads=481, Writes=254, ZeroReads=0, ZeroWrites=0, with no ZEROWRITE or MISMATCH diagnostics. The reproducible `spikes/macos-software-scsi/scripts/validate-disk.sh disk4 OpenRAIDTest` rerun also returned `RESULT: PASS` (Tasks=1571, Reads=846, Writes=555, zero zero-length transfers). The earlier v0.1.5 zero-length WRITE loop was caused by the single-segment HBA limit; v0.1.7 raises it to 256 segments / 1 MiB and releases the copied data buffer before completion. Extension removal via `OSSystemExtensionRequest.deactivationRequest` returns error 13 (authorization required) over SSH; use the host app's GUI **Remove Driver** path with interactive administrator authorization for a supervised removal.
- Developer ID export currently fails with "Team ... does not have permission to create Developer ID provisioning profiles"; distribution profiles for both bundle IDs must be created in the developer portal after the entitlement grant.
- Open: supervised GUI removal verification, distribution entitlement grant, notarized Developer ID packaging. v1 targets Apple Silicon M-series Macs only (decided 2027-01-02); Intel Macs and older macOS are out of scope.
- Storage helper/user client (v0.1.13): `macos/OpenRAIDStorageHelper` is a read-only Swift scaffold. On the M1 it discovers `OpenRAIDVirtualDisk`, opens the entitlement-gated `OpenRAIDUserClient`, validates status (`version=1`, 64 MiB, 512-byte blocks, read-only), target/LUN discovery (`1 target(s), 1 LUN(s); target=0 lun=0`), sector reads (sector 0, last sector, 8-sector/4096-byte read), and rejects invalid/out-of-range/unknown selectors. Unsigned helpers are denied (`IOServiceOpen` error `0xe00002e2`). Attach/detach smoke test passes 5/5 cycles. The async pair `ReadSectorsAsync` (selector 3) / `CancelRequest` (selector 4) is live at v0.1.13: normal completion (88-byte payload validated against the sector pattern), cancellation, helper-side timeout then cancel, busy rejection of a second in-flight request, and exactly-once delivery all pass across 3 consecutive probe runs with the dext PID stable and no new crash reports. The helper Swift package has 14 tests in CI (status/target-config/read bounds, async completion word layout, reconnect policy, and the bounded request table). Teardown must release `IOTimerDispatchSource` from the `Cancel` handler, not `free`; the 96-byte payload constant in the first async revision overran the 16-word completion array and was fixed to 88. Production helper service, multi-request queue depth, and member I/O remain open. Helper v0.2.0 also provides service packaging: `scripts/package-helper.sh` builds and verifies an ad-hoc-signed `OpenRAIDStorageHelper.app` plus the `Service/com.adamgreenwell.openraid.StorageHelper.plist` LaunchDaemon, and `scripts/install-helper-service.sh` / `scripts/uninstall-helper-service.sh` manage the fixed root-owned paths. The packaged bundle and probe passed on the M1 with a stable dext PID; package verification runs in CI. Live sudo install/uninstall on the M1 passed: the LaunchDaemon reported `state = running`, `serve` logged the connected read-only dext status, and uninstall removed the service and bundle cleanly while the dext PID stayed stable. Helper v0.2.0 adds the supervised `serve` loop: it connects and validates the user client, polls status every second, exits 0 cleanly on SIGINT/SIGTERM, and retries with 0.25s/0.5s/1s/2s/4s/5s backoff when the dext service is missing; the probe regression and attach/detach 5/5 still pass with a stable dext PID.
- Apple entitlement request: submitted for `com.apple.developer.driverkit` and `com.apple.developer.driverkit.family.scsicontroller` (dext `com.adamgreenwell.openraid.VirtualDisk`), `com.apple.developer.system-extension.install` (app `com.adamgreenwell.openraid`), and `com.apple.developer.driverkit.userclient-access` on the storage helper `com.adamgreenwell.openraid.StorageHelper` naming the dext. Include the helper bundle ID in the request/profile.
