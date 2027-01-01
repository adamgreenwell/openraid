//! Durable file-backed checkpoint store.

use alloc::format;
use alloc::vec::Vec;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::{CheckpointStore, JobCheckpoint};

/// Stores one checksummed checkpoint file per job in a directory.
///
/// Saves write a temporary file, synchronize it, and rename it into place so
/// a crash does not leave a partially written `.chk` file. Loading validates
/// every checkpoint with `JobCheckpoint::decode`.
#[derive(Debug, Clone)]
pub struct FileCheckpointStore {
    directory: PathBuf,
}

impl FileCheckpointStore {
    /// Open or create the checkpoint directory.
    pub fn open(directory: impl AsRef<Path>) -> io::Result<Self> {
        let directory = directory.as_ref().to_path_buf();
        fs::create_dir_all(&directory)?;
        Ok(Self { directory })
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    fn checkpoint_path(&self, job_id: u64) -> PathBuf {
        self.directory.join(format!("job-{job_id:016x}.chk"))
    }

    fn temp_path(&self, job_id: u64) -> PathBuf {
        self.directory.join(format!("job-{job_id:016x}.tmp"))
    }
}

impl CheckpointStore for FileCheckpointStore {
    type Error = io::Error;

    fn save(&mut self, checkpoint: &JobCheckpoint) -> Result<(), Self::Error> {
        let bytes = checkpoint.encode();
        let temp = self.temp_path(checkpoint.job_id.0);
        let target = self.checkpoint_path(checkpoint.job_id.0);
        {
            let mut file = fs::File::create(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        if let Err(error) = fs::rename(&temp, &target) {
            // Windows does not rename over an existing file; remove the old
            // file after the replacement is durable and retry. A crash between
            // remove and rename leaves the checkpoint missing, which restore
            // treats as a clean absence.
            if target.exists() {
                fs::remove_file(&target)?;
                fs::rename(&temp, &target)?;
            } else {
                return Err(error);
            }
        }
        Ok(())
    }

    fn load_all(&mut self) -> Result<Vec<JobCheckpoint>, Self::Error> {
        let mut checkpoints = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("chk") {
                continue;
            }
            let bytes = fs::read(&path)?;
            let checkpoint = JobCheckpoint::decode(&bytes).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("corrupt checkpoint {}", path.display()),
                )
            })?;
            checkpoints.push(checkpoint);
        }
        Ok(checkpoints)
    }
}
