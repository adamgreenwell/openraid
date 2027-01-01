# Disposable-device register template

This public file is a **template and procedure**. Actual serial numbers, WWNs, hostnames, addresses, and locations must be kept in the owner-only private register and must not be committed here.

## Rules

- A device is added to the private register before its first destructive use.
- The physical label and the register entry must match: label, serial/WWN, capacity, class, lane, and location.
- Verify the label and identity against the register before every destructive session.
- Primary system and data disks are never entered in this register and never used for destructive tests.
- A device is retired or quarantined after unexpected errors, power-loss anomalies, or suspected hardware faults. Re-admission requires an explicit decision.
- At least four known disposable devices are needed for RAID 6/6+ and RAID 10 topologies; five or six allow hot-spare and wider-array tests.

## Template

Use public-safe aliases in shared notes and map the alias to the real serial in the private register.

| Label (public alias) | Lane | Class | Capacity | Serial/WWN in private register | Location | State | Last verified | Notes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `DEV-LIN-01` | Linux hardware | SAS | *(record privately)* | Yes | Bay 1 | Available | *(date)* | Example placeholder |
| `DEV-LIN-02` | Linux hardware | SAS | *(record privately)* | Yes | Bay 2 | Available | *(date)* | Example placeholder |
| `DEV-LIN-03` | Linux hardware | SAS | *(record privately)* | Yes | Bay 3 | Available | *(date)* | Example placeholder |
| `DEV-LIN-04` | Linux hardware | SAS | *(record privately)* | Yes | Bay 4 | Available | *(date)* | Example placeholder |
| `DEV-MAC-01` | macOS test machine | Virtual disk image | *(record privately)* | N/A (image) | Test volume path in private register | Available | *(date)* | Image-backed only until write gates |
| `DEV-WIN-01` | Windows x64 physical | SATA/SAS | *(record privately)* | Yes | Bay 1 | Available | *(date)* | Example placeholder |
| `DEV-VM-LIN-01` | Linux ARM64 VM | Virtual disk | *(record privately)* | N/A (image) | VM disk path in private register | Available | *(date)* | Virtual disk only |
| `DEV-VM-WIN-01` | Windows x64 VM | VHDX | *(record privately)* | N/A (image) | VM disk path in private register | Available | *(date)* | Virtual disk only |

State values: `Available`, `In use`, `Quarantined`, `Retired`.

## Private register fields

The owner-only register should additionally hold:

- full serial number, WWN, and model;
- host/lane identity, controller port, and bay;
- purchase or acquisition date and warranty/support status;
- full session history, including crashes, errors, and re-certification notes;
- the current baseline snapshot or image identifier for virtual disks.

## Before each destructive session

- [ ] Confirm the session plan names only devices in this register.
- [ ] Confirm the physical label matches the private serial/WWN and capacity.
- [ ] Confirm the device state is `Available`, or explicitly authorized as `In use` for this session.
- [ ] Confirm no primary or personal disk is included.
- [ ] After the session, update the state and verification date, or quarantine the device with a reason.
