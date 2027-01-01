//! Deterministic array recovery and degraded-write state machine.

use alloc::vec;
use alloc::vec::Vec;

use crate::types::{Geometry, RaidLevel};

/// Phase of an array from first observation through repair or failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayPhase {
    Importing,
    Clean,
    Degraded,
    Rebuilding,
    Failed,
}

/// State of one logical member slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberState {
    InSync,
    Rebuilding,
    Missing,
    Quarantined,
    Stale,
}

/// Whether the array currently permits logical writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteAccess {
    ReadOnly,
    ReadWrite,
}

/// Recorded state-machine event. Hosts can forward this to their audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayEvent {
    Observed { member: u16, state: MemberState },
    ImportCompleted { phase: ArrayPhase },
    PhaseChanged(ArrayPhase),
    MemberFailed { member: u16 },
    MemberDeparted { member: u16 },
    MemberReturnedStale { member: u16 },
    MemberReturnedInSync { member: u16 },
    RebuildStarted { member: u16 },
    RebuildCompleted { member: u16 },
    RebuildAborted { member: u16 },
    DegradedWritesEnabled,
    DegradedWritesDisabled,
}

/// Errors returned by state-machine transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateError {
    AlreadyCompleted,
    ImportInProgress,
    InvalidMember,
    DuplicateMember,
    IncompleteObservation,
    InvalidObservation,
    InvalidMemberState,
    RebuildInProgress,
    NoRebuildInProgress,
    NotDegraded,
    ArrayFailed,
}

fn available(geometry: &Geometry, members: &[MemberState]) -> bool {
    let in_sync = members
        .iter()
        .filter(|state| **state == MemberState::InSync)
        .count();
    match geometry.level() {
        RaidLevel::NonRaid | RaidLevel::Raid0 => in_sync == usize::from(geometry.members()),
        RaidLevel::Raid1 => in_sync >= 1,
        RaidLevel::Raid4 | RaidLevel::Raid5 => in_sync >= usize::from(geometry.members() - 1),
        RaidLevel::Raid6 | RaidLevel::Raid6Plus => in_sync >= usize::from(geometry.members() - 2),
        RaidLevel::Raid10 => {
            let half = usize::from(geometry.members() / 2);
            (0..half).all(|slot| {
                members[slot] == MemberState::InSync || members[slot + half] == MemberState::InSync
            })
        }
    }
}

/// Evidence supplied by the import layer for one present member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportEvidence {
    pub member_index: u16,
    pub generation: u64,
    pub array_uuid: [u8; 16],
}

/// Problems that stop an import before a writable state machine is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportProblem {
    NoEvidence,
    InvalidMember,
    DuplicateMember,
    InvalidEvidence,
    SplitBrain,
}

/// Deterministic result of evaluating the present member evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportVerdict {
    pub generation: u64,
    pub phase: ArrayPhase,
}

/// Choose the highest generation and compute the resulting import phase.
///
/// Members at the highest generation are in sync. Lower-generation members of
/// the same array are stale. Duplicate member indexes, mixed array UUIDs, and
/// zero generations fail closed before any state is created.
pub fn evaluate_import(
    geometry: &Geometry,
    evidence: &[ImportEvidence],
) -> Result<ImportVerdict, ImportProblem> {
    if evidence.is_empty() {
        return Err(ImportProblem::NoEvidence);
    }
    let mut seen = vec![false; usize::from(geometry.members())];
    let array_uuid = evidence[0].array_uuid;
    for item in evidence {
        if usize::from(item.member_index) >= usize::from(geometry.members()) {
            return Err(ImportProblem::InvalidMember);
        }
        if item.generation == 0 || item.array_uuid.iter().all(|byte| *byte == 0) {
            return Err(ImportProblem::InvalidEvidence);
        }
        if item.array_uuid != array_uuid {
            return Err(ImportProblem::SplitBrain);
        }
        let index = usize::from(item.member_index);
        if seen[index] {
            return Err(ImportProblem::DuplicateMember);
        }
        seen[index] = true;
    }

    let generation = evidence
        .iter()
        .map(|item| item.generation)
        .max()
        .expect("evidence is non-empty");
    let mut states = vec![MemberState::Missing; usize::from(geometry.members())];
    for item in evidence {
        states[usize::from(item.member_index)] = if item.generation == generation {
            MemberState::InSync
        } else {
            MemberState::Stale
        };
    }
    let phase = if !available(geometry, &states) {
        ArrayPhase::Failed
    } else if states.iter().all(|state| *state == MemberState::InSync) {
        ArrayPhase::Clean
    } else {
        ArrayPhase::Degraded
    };
    Ok(ImportVerdict { generation, phase })
}

/// Mutable state machine for one array once its evidence has been selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrayMachine {
    geometry: Geometry,
    phase: ArrayPhase,
    members: Vec<MemberState>,
    observed: Vec<bool>,
    degraded_writes_override: bool,
    history: Vec<ArrayEvent>,
}

impl ArrayMachine {
    /// Create a machine in the explicit `Importing` phase with no observed members.
    pub fn new(geometry: Geometry) -> Self {
        let count = usize::from(geometry.members());
        Self {
            geometry,
            phase: ArrayPhase::Importing,
            members: vec![MemberState::Missing; count],
            observed: vec![false; count],
            degraded_writes_override: false,
            history: Vec::new(),
        }
    }

    pub const fn geometry(&self) -> Geometry {
        self.geometry
    }

    pub const fn phase(&self) -> ArrayPhase {
        self.phase
    }

    pub fn member_state(&self, member: u16) -> Option<MemberState> {
        self.members.get(usize::from(member)).copied()
    }

    pub const fn degraded_writes_enabled(&self) -> bool {
        self.degraded_writes_override
    }

    pub fn history(&self) -> &[ArrayEvent] {
        &self.history
    }

    pub const fn write_access(&self) -> WriteAccess {
        match self.phase {
            ArrayPhase::Clean => WriteAccess::ReadWrite,
            ArrayPhase::Degraded | ArrayPhase::Rebuilding if self.degraded_writes_override => {
                WriteAccess::ReadWrite
            }
            _ => WriteAccess::ReadOnly,
        }
    }

    fn index(&self, member: u16) -> Result<usize, StateError> {
        let index = usize::from(member);
        if index >= self.members.len() {
            Err(StateError::InvalidMember)
        } else {
            Ok(index)
        }
    }

    /// Record one observed member during import.
    pub fn observe_member(&mut self, member: u16, state: MemberState) -> Result<(), StateError> {
        if self.phase != ArrayPhase::Importing {
            return Err(StateError::AlreadyCompleted);
        }
        let index = self.index(member)?;
        if state == MemberState::Rebuilding {
            return Err(StateError::InvalidObservation);
        }
        if self.observed[index] {
            return Err(StateError::DuplicateMember);
        }
        self.observed[index] = true;
        self.members[index] = state;
        self.history.push(ArrayEvent::Observed { member, state });
        Ok(())
    }

    /// Finish evidence collection and compute the starting phase.
    pub fn complete_import(&mut self) -> Result<ArrayPhase, StateError> {
        if self.phase != ArrayPhase::Importing {
            return Err(StateError::AlreadyCompleted);
        }
        if self.observed.iter().any(|observed| !observed) {
            return Err(StateError::IncompleteObservation);
        }
        self.phase = self.compute_phase();
        self.history
            .push(ArrayEvent::ImportCompleted { phase: self.phase });
        Ok(self.phase)
    }

    fn compute_phase(&self) -> ArrayPhase {
        if !available(&self.geometry, &self.members) {
            return ArrayPhase::Failed;
        }
        if self.members.contains(&MemberState::Rebuilding) {
            return ArrayPhase::Rebuilding;
        }
        if self
            .members
            .iter()
            .all(|state| *state == MemberState::InSync)
        {
            return ArrayPhase::Clean;
        }
        ArrayPhase::Degraded
    }

    fn refresh_phase(&mut self) {
        let next = self.compute_phase();
        if next != self.phase {
            self.phase = next;
            self.history.push(ArrayEvent::PhaseChanged(next));
            if matches!(next, ArrayPhase::Clean | ArrayPhase::Failed)
                && self.degraded_writes_override
            {
                self.degraded_writes_override = false;
                self.history.push(ArrayEvent::DegradedWritesDisabled);
            }
        }
    }

    fn require_runtime(&self) -> Result<(), StateError> {
        match self.phase {
            ArrayPhase::Importing => Err(StateError::ImportInProgress),
            ArrayPhase::Failed => Err(StateError::ArrayFailed),
            _ => Ok(()),
        }
    }

    /// Mark an in-sync or rebuilding member as failed and quarantined.
    pub fn member_failed(&mut self, member: u16) -> Result<(), StateError> {
        self.require_runtime()?;
        let index = self.index(member)?;
        if !matches!(
            self.members[index],
            MemberState::InSync | MemberState::Rebuilding
        ) {
            return Err(StateError::InvalidMemberState);
        }
        self.members[index] = MemberState::Quarantined;
        self.history.push(ArrayEvent::MemberFailed { member });
        self.refresh_phase();
        Ok(())
    }

    /// Mark an in-sync or rebuilding member as physically missing.
    pub fn member_departed(&mut self, member: u16) -> Result<(), StateError> {
        self.require_runtime()?;
        let index = self.index(member)?;
        if !matches!(
            self.members[index],
            MemberState::InSync | MemberState::Rebuilding
        ) {
            return Err(StateError::InvalidMemberState);
        }
        self.members[index] = MemberState::Missing;
        self.history.push(ArrayEvent::MemberDeparted { member });
        self.refresh_phase();
        Ok(())
    }

    /// Record a returned member whose generation or contents are not trusted.
    ///
    /// A member must be absent or quarantined before it can return. A second
    /// present member for the same slot is always a duplicate.
    pub fn member_returned_stale(&mut self, member: u16) -> Result<(), StateError> {
        self.require_runtime()?;
        let index = self.index(member)?;
        match self.members[index] {
            MemberState::Missing | MemberState::Quarantined => {}
            _ => return Err(StateError::DuplicateMember),
        }
        self.members[index] = MemberState::Stale;
        self.history
            .push(ArrayEvent::MemberReturnedStale { member });
        self.refresh_phase();
        Ok(())
    }

    /// Record a returned member whose identity, generation, and data were
    /// independently verified.
    pub fn member_returned_in_sync(&mut self, member: u16) -> Result<(), StateError> {
        self.require_runtime()?;
        let index = self.index(member)?;
        match self.members[index] {
            MemberState::Missing | MemberState::Quarantined | MemberState::Stale => {}
            _ => return Err(StateError::DuplicateMember),
        }
        self.members[index] = MemberState::InSync;
        self.history
            .push(ArrayEvent::MemberReturnedInSync { member });
        self.refresh_phase();
        Ok(())
    }

    /// Start rebuilding an absent, quarantined, or stale member.
    pub fn begin_rebuild(&mut self, member: u16) -> Result<(), StateError> {
        if self.phase == ArrayPhase::Importing {
            return Err(StateError::ImportInProgress);
        }
        if self.phase == ArrayPhase::Failed {
            return Err(StateError::ArrayFailed);
        }
        if self.phase == ArrayPhase::Rebuilding {
            return Err(StateError::RebuildInProgress);
        }
        if self.phase != ArrayPhase::Degraded {
            return Err(StateError::NotDegraded);
        }
        let index = self.index(member)?;
        if !matches!(
            self.members[index],
            MemberState::Missing | MemberState::Quarantined | MemberState::Stale
        ) {
            return Err(StateError::InvalidMemberState);
        }
        self.members[index] = MemberState::Rebuilding;
        self.history.push(ArrayEvent::RebuildStarted { member });
        self.refresh_phase();
        Ok(())
    }

    /// Complete a rebuild and mark the member in sync.
    pub fn finish_rebuild(&mut self, member: u16) -> Result<(), StateError> {
        if self.phase == ArrayPhase::Importing {
            return Err(StateError::ImportInProgress);
        }
        if self.phase == ArrayPhase::Failed {
            return Err(StateError::ArrayFailed);
        }
        if self.phase != ArrayPhase::Rebuilding {
            return Err(StateError::NoRebuildInProgress);
        }
        let index = self.index(member)?;
        if self.members[index] != MemberState::Rebuilding {
            return Err(StateError::NoRebuildInProgress);
        }
        self.members[index] = MemberState::InSync;
        self.history.push(ArrayEvent::RebuildCompleted { member });
        self.refresh_phase();
        Ok(())
    }

    /// Abort a rebuild and quarantine the incomplete member.
    pub fn abort_rebuild(&mut self, member: u16) -> Result<(), StateError> {
        if self.phase == ArrayPhase::Importing {
            return Err(StateError::ImportInProgress);
        }
        if self.phase == ArrayPhase::Failed {
            return Err(StateError::ArrayFailed);
        }
        if self.phase != ArrayPhase::Rebuilding {
            return Err(StateError::NoRebuildInProgress);
        }
        let index = self.index(member)?;
        if self.members[index] != MemberState::Rebuilding {
            return Err(StateError::NoRebuildInProgress);
        }
        self.members[index] = MemberState::Quarantined;
        self.history.push(ArrayEvent::RebuildAborted { member });
        self.refresh_phase();
        Ok(())
    }

    /// Explicitly permit writes while degraded or rebuilding.
    pub fn enable_degraded_writes(&mut self) -> Result<(), StateError> {
        if self.phase == ArrayPhase::Importing {
            return Err(StateError::ImportInProgress);
        }
        if self.phase == ArrayPhase::Failed {
            return Err(StateError::ArrayFailed);
        }
        if !matches!(self.phase, ArrayPhase::Degraded | ArrayPhase::Rebuilding) {
            return Err(StateError::NotDegraded);
        }
        if !self.degraded_writes_override {
            self.degraded_writes_override = true;
            self.history.push(ArrayEvent::DegradedWritesEnabled);
        }
        Ok(())
    }

    /// Revoke the degraded-write override.
    pub fn disable_degraded_writes(&mut self) {
        if self.degraded_writes_override {
            self.degraded_writes_override = false;
            self.history.push(ArrayEvent::DegradedWritesDisabled);
        }
    }
}
