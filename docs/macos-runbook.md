# macOS signing, approval, and lifecycle runbook

**Status:** Phase 0 draft. This runbook records the signing, notarization, and system-extension workflow validated while building the DriverKit software SCSI controller spike. It will be updated once the distribution entitlement is granted and the real adapter replaces the RAM-backed spike.

> **Direction:** The macOS data plane is being evaluated as a DriverKit software SCSI controller on macOS 27.3+ rather than a kernel extension. See [ADR 0004](decisions/0004-macos-driverkit-data-plane.md) (Proposed) and the [spike README](../spikes/macos-software-scsi/README.md). The kext notes below are included because the original plan and existing project issues reference kexts, and because kext signing is the reason for the pivot.

## 1. Requirements

- macOS 27.3 or newer on Apple Silicon for the DriverKit software-controller path (DriverKit 27.3 added the `kIOPropertySoftwareIOKey` software-controller mode and `UserCopyDataBuffer`).
- Build the DriverKit extension for `x86_64` + `arm64e` on Apple Silicon and the host app for `arm64` + `x86_64` so release archives have distribution-valid slices. Apple's own dexts are `arm64e`; an `arm64`-only build activated but did not launch. Verify the installed copy with `lipo -info`. To replace a stale installed copy without SIP off, bump the extension version and reactivate; `systemextensionsctl uninstall` requires SIP off.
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
| APP | `com.apple.developer.driverkit.userclient-access` | Array of dext bundle IDs the app may connect to; needed once the host app uses a user client |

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

- Host app: `com.<team>.openraid`
- DriverKit extension: `com.<team>.openraid.VirtualDisk`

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
- LUN discovery is validated; filesystem formatting and read/write are not. `diskutil eraseDisk APFS OpenRAIDTest disk4` creates a GPT and an `Apple_APFS` partition but does not mount; APFS marks the volume `Damaged`. Diagnostics on v0.1.5 show normal 16 KiB WRITE(10) tasks succeeding, then repeated zero-length WRITE(10) tasks (`req=0`, `blocks=0`, `dir=1`) at a small LBA (for example 47). The request is genuinely zero-length at the framework boundary. Version 0.1.6 releases the copied data buffer before the completion callback, logs CDB-vs-requested-length mismatches, and publishes `ZeroReads`/`ZeroWrites`. Version 0.1.7 raises the reported HBA limits from one segment / 64 KiB to 256 segments / 1 MiB so page-straddling origin buffers (the APFS superblock write) no longer hit the single-segment limit. v0.1.7 is built and installed; macOS leaves the old dext in `[terminating for upgrade via delegate]` and returned `OSSystemExtensionErrorDomain error 4` on a follow-up activation/deactivation, so a reboot is required to load it. After reboot, verify v0.1.7 is the running extension, repeat APFS format and 16 MiB write/unmount/remount/checksum verification on the virtual disk only, and check the TASK/ZEROWRITE/MISMATCH/ZeroWrites diagnostics if formatting still fails.
- Developer ID export currently fails with "Team ... does not have permission to create Developer ID provisioning profiles"; distribution profiles for both bundle IDs must be created in the developer portal after the entitlement grant.
- Open: APFS/read-write validation, clearing the stuck dext via reboot, distribution entitlement grant, notarized Developer ID packaging, Intel/older-macOS compatibility decision.
- Apple entitlement request: submitted for `com.apple.developer.driverkit`, `com.apple.developer.driverkit.family.scsicontroller`, `com.apple.developer.system-extension.install`, and `com.apple.developer.driverkit.userclient-access` (dext `com.adamgreenwell.openraid.VirtualDisk`, app `com.adamgreenwell.openraid`).
