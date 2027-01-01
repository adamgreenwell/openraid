use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use openraid_core::{FormatError, Geometry, RaidLevel, Superblock};
use openraid_sim::{CacheMode, CrashOptions, Fault, FaultRates, SimDisk, SimError};

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

fn temp_path(label: &str) -> PathBuf {
    let id = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("openraid-sim-{}-{id}-{label}", std::process::id()))
}

#[test]
fn write_back_reads_through_cache_and_loses_unflushed_data_on_crash() {
    let mut disk = SimDisk::new_memory(2, 4096).expect("disk");
    assert_eq!(disk.cache_mode(), CacheMode::WriteBack);
    let written = disk.write(0, &[0xAA; 4096]).expect("write");
    assert_eq!(written, 4096);
    assert_eq!(disk.pending_write_count(), 1);
    assert_eq!(disk.read(0, 4).expect("read"), vec![0xAA; 4]);

    disk.crash(CrashOptions::drop_cache()).expect("crash");
    assert!(!disk.is_present());
    assert_eq!(disk.read(0, 4), Err(SimError::Disappeared));
    disk.power_on();
    assert_eq!(disk.read(0, 4).expect("read after reboot"), vec![0; 4]);
}

#[test]
fn flush_commits_the_cache_before_a_crash() {
    let mut disk = SimDisk::new_memory(2, 4096).expect("disk");
    disk.write(4096, &[0x5A; 32]).expect("write");
    disk.flush().expect("flush");
    assert_eq!(disk.pending_write_count(), 0);
    disk.crash(CrashOptions::drop_cache()).expect("crash");
    disk.power_on();
    assert_eq!(disk.read(4096, 32).expect("read"), vec![0x5A; 32]);
}

#[test]
fn torn_write_commits_only_a_prefix_of_the_last_pending_write() {
    let mut disk = SimDisk::new_memory(2, 4096).expect("disk");
    disk.write(16, &[0xCC; 32]).expect("write");
    disk.crash(CrashOptions::torn_write(12)).expect("crash");
    disk.power_on();
    let block = disk.read(0, 64).expect("read");
    assert_eq!(&block[16..28], &[0xCC; 12]);
    assert_eq!(&block[28..48], &[0; 20]);
    assert_eq!(&block[..16], &[0; 16]);
}

#[test]
fn write_through_survives_a_crash_without_flush() {
    let mut disk = SimDisk::new_memory(2, 4096).expect("disk");
    disk.set_cache_mode(CacheMode::WriteThrough);
    disk.write(0, &[0x77; 16]).expect("write");
    assert_eq!(disk.pending_write_count(), 0);
    disk.crash(CrashOptions::drop_cache()).expect("crash");
    disk.power_on();
    assert_eq!(disk.read(0, 16).expect("read"), vec![0x77; 16]);
}

#[test]
fn short_write_returns_a_smaller_count_and_changes_only_that_prefix() {
    let mut disk = SimDisk::new_memory(1, 4096).expect("disk");
    disk.schedule_write_fault(Fault::ShortWrite(4));
    let written = disk.write(0, &[0x11; 10]).expect("short write");
    assert_eq!(written, 4);
    assert_eq!(disk.injected_fault_count(), 1);
    let bytes = disk.read(0, 10).expect("read");
    assert_eq!(&bytes[..4], &[0x11; 4]);
    assert_eq!(&bytes[4..], &[0; 6]);
}

#[test]
fn read_write_timeout_and_disappearance_faults_are_distinct() {
    let mut disk = SimDisk::new_memory(2, 4096).expect("disk");
    disk.schedule_read_fault(Fault::Error);
    assert_eq!(disk.read(0, 1), Err(SimError::ReadError));
    disk.schedule_write_fault(Fault::Timeout);
    assert_eq!(disk.write(0, &[1]), Err(SimError::Timeout));

    disk.write(0, &[0xAB; 4]).expect("pending write");
    disk.schedule_write_fault(Fault::Disappear);
    assert_eq!(disk.write(4, &[0xCD; 4]), Err(SimError::Disappeared));
    assert!(!disk.is_present());
    assert_eq!(disk.read(0, 1), Err(SimError::Disappeared));
    disk.power_on();
    assert_eq!(disk.read(0, 8).expect("read"), vec![0; 8]);
}

#[test]
fn geometry_and_bounds_are_checked() {
    assert_eq!(
        SimDisk::new_memory(0, 4096).unwrap_err(),
        SimError::InvalidGeometry
    );
    assert_eq!(
        SimDisk::new_memory(1, 0).unwrap_err(),
        SimError::InvalidGeometry
    );
    let mut disk = SimDisk::new_memory(1, 4096).expect("disk");
    assert_eq!(disk.read(4096, 1), Err(SimError::OutOfBounds));
    assert_eq!(disk.write(4095, &[0; 2]), Err(SimError::OutOfBounds));
    assert_eq!(disk.read(0, 0).expect("zero-length read"), Vec::<u8>::new());
    assert_eq!(disk.write(0, &[]).expect("zero-length write"), 0);
}

#[test]
fn seeded_faults_are_reproducible() {
    fn run(seed: u64) -> (Vec<String>, usize) {
        let mut disk = SimDisk::new_memory(4, 4096).expect("disk");
        disk.set_fault_rates(FaultRates {
            seed,
            error_permille: 250,
            timeout_permille: 200,
            disappear_permille: 0,
            short_write_permille: 150,
        });
        let mut trace = Vec::new();
        for index in 0..12u8 {
            let read = disk.read((usize::from(index) * 32) % 4096, 16);
            trace.push(format!("r{read:?}"));
            let write = disk.write((usize::from(index) * 64) % 4000, &[index; 8]);
            trace.push(format!("w{write:?}"));
            if index % 4 == 0 {
                trace.push(format!("f{:?}", disk.flush()));
            }
        }
        (trace, disk.injected_fault_count())
    }

    let (first_trace, first_faults) = run(7);
    let (second_trace, second_faults) = run(7);
    assert_eq!(first_trace, second_trace);
    assert_eq!(first_faults, second_faults);
    assert!(
        first_faults > 0,
        "seed should produce at least one injected fault"
    );
}

#[test]
fn file_backed_disk_survives_flush_and_reopen_but_not_unflushed_crash() {
    let path = temp_path("disk.bin");
    {
        let mut disk = SimDisk::new_file(&path, 2, 4096).expect("new file disk");
        disk.write(0, &[0xA5; 16]).expect("write");
        disk.flush().expect("flush");
        disk.write(32, &[0xFF; 16]).expect("unflushed write");
        disk.crash(CrashOptions::drop_cache()).expect("crash");
    }
    {
        let mut reopened = SimDisk::open_file(&path, 4096).expect("reopen");
        assert_eq!(reopened.read(0, 16).expect("read"), vec![0xA5; 16]);
        assert_eq!(reopened.read(32, 16).expect("read"), vec![0; 16]);
        assert_eq!(reopened.block_count(), 2);
    }
    fs::remove_file(&path).expect("cleanup temp file");
}

#[test]
fn torn_write_of_an_odf_superblock_fails_checksum_validation() {
    let geometry = Geometry::new(RaidLevel::Raid5, 4, 16).expect("valid geometry");
    let superblock = Superblock::new(geometry, [1u8; 16], [2u8; 16], [3u8; 32], 1_000, 1, 0)
        .expect("valid superblock");
    let block = superblock.encode().expect("encode");

    let mut disk = SimDisk::new_memory(2, 4096).expect("disk");
    disk.write(0, &block).expect("write superblock");
    disk.crash(CrashOptions::torn_write(2048))
        .expect("torn crash");
    disk.power_on();
    let torn = disk.read(0, 4096).expect("read torn superblock");
    assert_eq!(
        Superblock::decode(&torn),
        Err(FormatError::ChecksumMismatch)
    );
}
