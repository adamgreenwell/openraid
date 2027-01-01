use openraid_core::{
    DataAreaReader, Geometry, ParityKind, RaidLevel, ScrubIssue, parity_p, parity_q, scrub_volume,
};
use openraid_sim::{CacheMode, Fault, SimDisk, SimError};

struct SimArray<'a> {
    disks: &'a mut [SimDisk],
}

impl DataAreaReader for SimArray<'_> {
    type Error = SimError;

    fn read_blocks(
        &mut self,
        member: u16,
        start_block: u64,
        out: &mut [u8],
    ) -> Result<(), Self::Error> {
        let disk = self
            .disks
            .get_mut(usize::from(member))
            .ok_or(SimError::OutOfBounds)?;
        let start = usize::try_from(start_block)
            .ok()
            .and_then(|block| block.checked_mul(4096))
            .ok_or(SimError::OutOfBounds)?;
        let data = disk.read(start, out.len())?;
        if data.len() != out.len() {
            return Err(SimError::OutOfBounds);
        }
        out.copy_from_slice(&data);
        Ok(())
    }
}

fn make_disks(geometry: Geometry, stripes: u64) -> Result<Vec<SimDisk>, SimError> {
    let per_member_blocks = usize::try_from(stripes * u64::from(geometry.stripe_blocks()))
        .map_err(|_| SimError::InvalidGeometry)?;
    let mut disks = Vec::new();
    for _ in 0..geometry.members() {
        let mut disk = SimDisk::new_memory(per_member_blocks, 4096)?;
        disk.set_cache_mode(CacheMode::WriteThrough);
        disks.push(disk);
    }
    Ok(disks)
}

fn write_unit(
    disks: &mut [SimDisk],
    member: u16,
    stripe: u64,
    bytes: &[u8],
) -> Result<(), SimError> {
    let offset = usize::try_from(stripe * 2 * 4096).map_err(|_| SimError::OutOfBounds)?;
    disks
        .get_mut(usize::from(member))
        .ok_or(SimError::OutOfBounds)?
        .write(offset, bytes)?;
    Ok(())
}

fn build_raid5(geometry: Geometry, stripes: u64) -> Result<Vec<SimDisk>, SimError> {
    let mut disks = make_disks(geometry, stripes)?;
    let stripe_bytes = usize::try_from(geometry.stripe_bytes()).expect("stripe bytes");
    for stripe in 0..stripes {
        let mut data: Vec<Vec<u8>> = Vec::new();
        for slot in 0..geometry.data_members() {
            let unit: Vec<u8> = (0..stripe_bytes)
                .map(|index| {
                    ((usize::from(slot) * 37 + index * 11 + stripe as usize * 5) & 0xFF) as u8
                })
                .collect();
            let mut copies = [0u16; 255];
            let count = geometry
                .data_copies(stripe, slot, &mut copies)
                .expect("copies");
            for &member in &copies[..count] {
                write_unit(&mut disks, member, stripe, &unit)?;
            }
            data.push(unit);
        }
        if geometry.parity_members() > 0 {
            let refs: Vec<&[u8]> = data.iter().map(|unit| unit.as_slice()).collect();
            let mut p = vec![0u8; stripe_bytes];
            parity_p(&refs, &mut p).expect("P");
            let placement = geometry.parity_placement(stripe);
            if let Some(member) = placement.p {
                write_unit(&mut disks, member, stripe, &p)?;
            }
            if geometry.parity_members() == 2 {
                let mut q = vec![0u8; stripe_bytes];
                parity_q(&refs, &mut q).expect("Q");
                if let Some(member) = placement.q {
                    write_unit(&mut disks, member, stripe, &q)?;
                }
            }
        }
    }
    Ok(disks)
}

#[test]
fn scrub_reads_parity_and_data_from_simulated_members() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry");
    let stripes = 3;
    let mut disks = build_raid5(geometry, stripes).expect("array");
    let mut array = SimArray { disks: &mut disks };
    let report = scrub_volume(&geometry, stripes * 2, &mut array).expect("scrub");
    assert!(report.is_clean(), "{:?}", report.issues);
    assert_eq!(report.stripes_scanned, 3);
    assert_eq!(report.clean_stripes, 3);

    // Corrupt one data byte in stripe 1 on member 2 (data slot 0 for RAID 5).
    array.disks[2].write(2 * 4096 + 17, &[0xFF]).expect("write");
    let report = scrub_volume(&geometry, stripes * 2, &mut array).expect("scrub");
    assert_eq!(
        report.issues,
        vec![ScrubIssue::ParityMismatch {
            stripe: 1,
            parity: ParityKind::P,
            member: 1,
        }]
    );
    assert_eq!(report.mismatched_stripes, 1);
}

#[test]
fn scrub_reports_simulated_read_faults_without_writing() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 2).expect("geometry");
    let stripes = 2;
    let mut disks = build_raid5(geometry, stripes).expect("array");
    let mut array = SimArray { disks: &mut disks };
    array.disks[2].schedule_read_fault(Fault::Disappear);
    let report = scrub_volume(&geometry, stripes * 2, &mut array).expect("scrub");
    assert!(!report.has_mismatch());
    assert!(report.is_incomplete());
    assert_eq!(report.incomplete_stripes, 2);
    assert!(
        report
            .issues
            .iter()
            .any(|issue| matches!(issue, ScrubIssue::ReadFailed { member: 2, .. }))
    );
}
