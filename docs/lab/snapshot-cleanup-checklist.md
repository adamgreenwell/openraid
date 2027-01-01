# Snapshot and cleanup checklist

Use this checklist for every VM session and every physical-lane session. Copy it into the session record and keep real serials, hostnames, and addresses in the owner-only register, not in this repository.

## Before the session

- [ ] Confirm the lane is reserved and no other destructive session is using it.
- [ ] Confirm every device is expendable and matches a current entry in the private device register.
- [ ] Verify the external **OPENRAID DESTRUCTIVE** label and match the recorded serial/WWN, capacity, and location.
- [ ] Confirm no primary system or data disk is in the test set; remove or disconnect any not intended for the session.
- [ ] Create a VM snapshot or physical baseline/restore point. Record its name, timestamp, and restore procedure outside the repository.
- [ ] Confirm test data is synthetic or backed up with an external checksum. A snapshot is not a backup of irreplaceable data.
- [ ] Record OS/kernel/build, controller mode, and (physical lanes) idle temperatures and ambient conditions.
- [ ] Prepare a network-isolated environment if external software will be run for comparison.

## Session rules

- [ ] Stop immediately if a drive reports errors, exceeds its temperature limit, or the enclosure behaves unsafely.
- [ ] Do not leave the heat-limited Linux hardware lane powered and unattended.
- [ ] Keep signing and other production credentials out of the test environment.
- [ ] Do not add private hostnames, serials, addresses, or raw logs to public Git history; redact before sharing.

## After the session

- [ ] Collect logs and results; remove secrets, serial numbers, and personal data from anything that will be shared.
- [ ] Shut down the test machine or guest.
- [ ] Revert to the clean VM snapshot, or restore the physical baseline/restore point.
- [ ] Verify the primary system and data disks are untouched and the host is on its expected baseline.
- [ ] Remove temporary test files, installed test kernels/drivers, and generated images unless they are recorded evidence.
- [ ] Update the private device register: state, last verified time, and any quarantine or retirement.
- [ ] File findings and follow-up issues without private identifiers.

## Evidence to retain

- session date and lane identifier (public-safe label only);
- commit, OS/kernel, controller mode, and test matrix;
- pass/fail summary and links to public artifacts;
- whether a device was quarantined or retired, with the reason;
- any deviation from the plan, and who approved it.

## Emergency cleanup

If the session is interrupted or a test machine is left in an unknown state:

1. Stop test I/O and power down the affected devices where safe.
2. Do not boot or mount the affected array from another host.
3. Label and quarantine any device that may have been written unexpectedly.
4. Record the state, then restore the snapshot/baseline before the next session.
5. If a primary disk may have been touched, stop and treat it as a data-loss incident; do not continue testing.
