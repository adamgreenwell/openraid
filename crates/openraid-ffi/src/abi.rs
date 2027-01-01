use core::ffi::{c_char, c_void};
use core::mem::{align_of, size_of};
use core::ptr;
use core::slice;

use openraid_core::{
    BLOCK_SIZE, CodeError, CopySetError, FormatError, Geometry, GeometryError, LbaMapping,
    MemberRole, RaidLevel, SUPERBLOCK_SIZE, Superblock, crc32c, parity_p, parity_q,
    select_superblock,
};

/// C ABI version major.
pub const OPENRAID_ABI_VERSION_MAJOR: u32 = 1;
/// C ABI version minor.
pub const OPENRAID_ABI_VERSION_MINOR: u32 = 0;

/// C storage size reserved for one geometry handle. Must match the header.
pub const OPENRAID_GEOMETRY_STORAGE_BYTES: usize = 16;
/// C storage alignment required for a geometry handle.
pub const OPENRAID_GEOMETRY_ALIGNMENT: usize = 8;
/// C storage size reserved for one superblock handle. Must match the header.
pub const OPENRAID_SUPERBLOCK_STORAGE_BYTES: usize = 128;
/// C storage alignment required for a superblock handle.
pub const OPENRAID_SUPERBLOCK_ALIGNMENT: usize = 8;

/// C error code returned by every fallible ABI function.
pub type OpenRaidStatus = i32;

pub const OPENRAID_OK: OpenRaidStatus = 0;
pub const OPENRAID_ERR_INVALID_ARGUMENT: OpenRaidStatus = 1;
pub const OPENRAID_ERR_INVALID_GEOMETRY: OpenRaidStatus = 2;
pub const OPENRAID_ERR_ARITHMETIC_OVERFLOW: OpenRaidStatus = 3;
pub const OPENRAID_ERR_OUT_OF_RANGE: OpenRaidStatus = 4;
pub const OPENRAID_ERR_BLOCK_LENGTH: OpenRaidStatus = 5;
pub const OPENRAID_ERR_TOO_MANY_ERASURES: OpenRaidStatus = 6;
pub const OPENRAID_ERR_INVALID_METADATA: OpenRaidStatus = 7;
pub const OPENRAID_ERR_BUFFER_TOO_SMALL: OpenRaidStatus = 8;
pub const OPENRAID_ERR_UNSUPPORTED: OpenRaidStatus = 9;
pub const OPENRAID_ERR_COUNT_MISMATCH: OpenRaidStatus = 10;
pub const OPENRAID_ERR_COPY_COUNT: OpenRaidStatus = 11;
pub const OPENRAID_ERR_MISSING_PARITY: OpenRaidStatus = 12;
pub const OPENRAID_ERR_OUTPUT_LENGTH: OpenRaidStatus = 13;
pub const OPENRAID_ERR_MISSING_OUTPUT: OpenRaidStatus = 14;
pub const OPENRAID_ERR_NO_VALID_COPIES: OpenRaidStatus = 15;
pub const OPENRAID_ERR_COPY_SET_CONFLICT: OpenRaidStatus = 16;
pub const OPENRAID_ERR_INTERNAL: OpenRaidStatus = 17;

/// Member role kinds returned by `openraid_geometry_member_role`.
pub const OPENRAID_ROLE_DATA: u8 = 0;
pub const OPENRAID_ROLE_PARITY_P: u8 = 1;
pub const OPENRAID_ROLE_PARITY_Q: u8 = 2;

/// Opaque geometry handle. Storage is supplied by the caller.
#[repr(C)]
pub struct OpenRaidGeometry {
    _private: [u8; 0],
}

/// Opaque superblock handle. Storage is supplied by the caller.
#[repr(C)]
pub struct OpenRaidSuperblock {
    _private: [u8; 0],
}

/// One logical block address mapped to a stripe and data slot.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenRaidMapping {
    pub stripe: u64,
    pub data_slot: u16,
    pub block_in_stripe: u32,
}

/// Parity member placement for one stripe.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenRaidParityPlacement {
    pub p_member: u16,
    pub q_member: u16,
    pub has_p: u8,
    pub has_q: u8,
}

/// Stable, value-typed view of a decoded ODF v1 superblock.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenRaidSuperblockInfo {
    pub generation: u64,
    pub flags: u64,
    pub copy_id: u16,
    pub level: u8,
    pub parity_members: u8,
    pub members: u16,
    pub data_members: u16,
    pub reserved0: u16,
    pub stripe_blocks: u32,
    pub member_blocks: u64,
    pub data_start_block: u64,
    pub data_end_block: u64,
    pub array_uuid: [u8; 16],
    pub member_uuid: [u8; 16],
    pub device_fingerprint: [u8; 32],
}

fn map_geometry_error(error: GeometryError) -> OpenRaidStatus {
    match error {
        GeometryError::ZeroStripeBlocks
        | GeometryError::StripeBlocksNotPowerOfTwo
        | GeometryError::InvalidMemberCount
        | GeometryError::NotEnoughMembers
        | GeometryError::Raid10RequiresEvenMembers
        | GeometryError::InvalidDataSlot
        | GeometryError::InvalidMember => OPENRAID_ERR_INVALID_GEOMETRY,
        GeometryError::CopyBufferTooSmall => OPENRAID_ERR_BUFFER_TOO_SMALL,
        GeometryError::ArithmeticOverflow => OPENRAID_ERR_ARITHMETIC_OVERFLOW,
        GeometryError::RangeOutOfCapacity => OPENRAID_ERR_OUT_OF_RANGE,
    }
}

fn map_code_error(error: CodeError) -> OpenRaidStatus {
    match error {
        CodeError::Geometry(inner) => map_geometry_error(inner),
        CodeError::NoDataBlocks => OPENRAID_ERR_INVALID_ARGUMENT,
        CodeError::DataBlockCountMismatch { .. } => OPENRAID_ERR_COUNT_MISMATCH,
        CodeError::BlockLengthMismatch { .. } => OPENRAID_ERR_BLOCK_LENGTH,
        CodeError::NotParityLevel | CodeError::NotMirrorLevel | CodeError::UnexpectedParity => {
            OPENRAID_ERR_UNSUPPORTED
        }
        CodeError::TooManyErasures => OPENRAID_ERR_TOO_MANY_ERASURES,
        CodeError::CopyCountMismatch { .. } => OPENRAID_ERR_COPY_COUNT,
        CodeError::MissingParity | CodeError::EmptyStripe => OPENRAID_ERR_MISSING_PARITY,
        CodeError::Singular => OPENRAID_ERR_INTERNAL,
        CodeError::TooManyDataBlocks => OPENRAID_ERR_INVALID_ARGUMENT,
        CodeError::OutputLengthMismatch { .. } => OPENRAID_ERR_OUTPUT_LENGTH,
        CodeError::OutputLengthOverflow => OPENRAID_ERR_ARITHMETIC_OVERFLOW,
        CodeError::MissingOutput => OPENRAID_ERR_MISSING_OUTPUT,
    }
}

fn map_format_error(error: FormatError) -> OpenRaidStatus {
    match error {
        FormatError::InvalidLength => OPENRAID_ERR_INVALID_ARGUMENT,
        _ => OPENRAID_ERR_INVALID_METADATA,
    }
}

fn map_copy_set_error(error: CopySetError) -> OpenRaidStatus {
    match error {
        CopySetError::NoValidCopies => OPENRAID_ERR_NO_VALID_COPIES,
        _ => OPENRAID_ERR_COPY_SET_CONFLICT,
    }
}

/// Storage required and alignment for an opaque geometry handle.
#[unsafe(no_mangle)]
pub extern "C" fn openraid_geometry_storage_size() -> usize {
    size_of::<Geometry>()
}

#[unsafe(no_mangle)]
pub extern "C" fn openraid_geometry_storage_alignment() -> usize {
    align_of::<Geometry>()
}

#[unsafe(no_mangle)]
pub extern "C" fn openraid_superblock_storage_size() -> usize {
    size_of::<Superblock>()
}

#[unsafe(no_mangle)]
pub extern "C" fn openraid_superblock_storage_alignment() -> usize {
    align_of::<Superblock>()
}

/// ABI version encoded as `(major << 16) | minor`.
#[unsafe(no_mangle)]
pub extern "C" fn openraid_abi_version() -> u32 {
    (OPENRAID_ABI_VERSION_MAJOR << 16) | OPENRAID_ABI_VERSION_MINOR
}

/// Static human-readable name for an error code, or `"unknown"`.
#[unsafe(no_mangle)]
pub extern "C" fn openraid_status_name(status: OpenRaidStatus) -> *const c_char {
    let name: &'static [u8] = match status {
        OPENRAID_OK => b"ok\0",
        OPENRAID_ERR_INVALID_ARGUMENT => b"invalid_argument\0",
        OPENRAID_ERR_INVALID_GEOMETRY => b"invalid_geometry\0",
        OPENRAID_ERR_ARITHMETIC_OVERFLOW => b"arithmetic_overflow\0",
        OPENRAID_ERR_OUT_OF_RANGE => b"out_of_range\0",
        OPENRAID_ERR_BLOCK_LENGTH => b"block_length\0",
        OPENRAID_ERR_TOO_MANY_ERASURES => b"too_many_erasures\0",
        OPENRAID_ERR_INVALID_METADATA => b"invalid_metadata\0",
        OPENRAID_ERR_BUFFER_TOO_SMALL => b"buffer_too_small\0",
        OPENRAID_ERR_UNSUPPORTED => b"unsupported\0",
        OPENRAID_ERR_COUNT_MISMATCH => b"count_mismatch\0",
        OPENRAID_ERR_COPY_COUNT => b"copy_count\0",
        OPENRAID_ERR_MISSING_PARITY => b"missing_parity\0",
        OPENRAID_ERR_OUTPUT_LENGTH => b"output_length\0",
        OPENRAID_ERR_MISSING_OUTPUT => b"missing_output\0",
        OPENRAID_ERR_NO_VALID_COPIES => b"no_valid_copies\0",
        OPENRAID_ERR_COPY_SET_CONFLICT => b"copy_set_conflict\0",
        OPENRAID_ERR_INTERNAL => b"internal\0",
        _ => b"unknown\0",
    };
    name.as_ptr().cast::<c_char>()
}

unsafe fn storage_ok<T>(storage: *mut c_void, storage_size: usize) -> bool {
    !storage.is_null()
        && storage_size >= size_of::<T>()
        && (storage as usize).is_multiple_of(align_of::<T>())
}

unsafe fn geometry_ref<'a>(geometry: *const OpenRaidGeometry) -> Option<&'a Geometry> {
    if geometry.is_null() || !(geometry as usize).is_multiple_of(align_of::<Geometry>()) {
        return None;
    }
    Some(unsafe { &*geometry.cast::<Geometry>() })
}

unsafe fn superblock_ref<'a>(superblock: *const OpenRaidSuperblock) -> Option<&'a Superblock> {
    if superblock.is_null() || !(superblock as usize).is_multiple_of(align_of::<Superblock>()) {
        return None;
    }
    Some(unsafe { &*superblock.cast::<Superblock>() })
}

unsafe fn write_out<T>(out: *mut T, value: T) -> OpenRaidStatus {
    if out.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    unsafe { ptr::write(out, value) };
    OPENRAID_OK
}

unsafe fn input_bytes<'a>(data: *const u8, length: usize) -> Option<&'a [u8]> {
    if length == 0 {
        Some(&[])
    } else if data.is_null() {
        None
    } else {
        Some(unsafe { slice::from_raw_parts(data, length) })
    }
}

unsafe fn output_bytes_mut<'a>(data: *mut u8, length: usize) -> Option<&'a mut [u8]> {
    if length == 0 {
        Some(&mut [])
    } else if data.is_null() {
        None
    } else {
        Some(unsafe { slice::from_raw_parts_mut(data, length) })
    }
}

unsafe fn input_optional_block<'a>(data: *const u8, length: usize) -> Option<&'a [u8]> {
    if data.is_null() {
        None
    } else if length == 0 {
        Some(&[])
    } else {
        Some(unsafe { slice::from_raw_parts(data, length) })
    }
}

unsafe fn read_uuid<const N: usize>(data: *const u8) -> Option<[u8; N]> {
    if data.is_null() {
        return None;
    }
    let mut value = [0u8; N];
    unsafe { ptr::copy_nonoverlapping(data, value.as_mut_ptr(), N) };
    Some(value)
}

/// Create a geometry handle in caller-owned storage.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_init(
    storage: *mut c_void,
    storage_size: usize,
    level_code: u8,
    members: u16,
    stripe_blocks: u32,
    out_geometry: *mut *mut OpenRaidGeometry,
) -> OpenRaidStatus {
    if !unsafe { storage_ok::<Geometry>(storage, storage_size) } || out_geometry.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let Some(level) = RaidLevel::from_code(level_code) else {
        return OPENRAID_ERR_INVALID_GEOMETRY;
    };
    let geometry = match Geometry::new(level, members, stripe_blocks) {
        Ok(value) => value,
        Err(error) => return map_geometry_error(error),
    };
    unsafe {
        ptr::write(storage.cast::<Geometry>(), geometry);
        *out_geometry = storage.cast::<OpenRaidGeometry>();
    }
    OPENRAID_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_level(
    geometry: *const OpenRaidGeometry,
    out_level_code: *mut u8,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    if out_level_code.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    unsafe { *out_level_code = geometry.level().code() };
    OPENRAID_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_members(
    geometry: *const OpenRaidGeometry,
    out_members: *mut u16,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    unsafe { write_out(out_members, geometry.members()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_stripe_blocks(
    geometry: *const OpenRaidGeometry,
    out_stripe_blocks: *mut u32,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    unsafe { write_out(out_stripe_blocks, geometry.stripe_blocks()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_data_members(
    geometry: *const OpenRaidGeometry,
    out_data_members: *mut u16,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    unsafe { write_out(out_data_members, geometry.data_members()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_parity_members(
    geometry: *const OpenRaidGeometry,
    out_parity_members: *mut u8,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    unsafe { write_out(out_parity_members, geometry.parity_members()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_copies_per_data_block(
    geometry: *const OpenRaidGeometry,
    out_copies: *mut u16,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    unsafe { write_out(out_copies, geometry.copies_per_data_block()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_payload_blocks(
    geometry: *const OpenRaidGeometry,
    out_blocks: *mut u64,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    unsafe { write_out(out_blocks, geometry.payload_blocks_per_stripe()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_stripe_bytes(
    geometry: *const OpenRaidGeometry,
    out_bytes: *mut u64,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    unsafe { write_out(out_bytes, geometry.stripe_bytes()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_usable_blocks(
    geometry: *const OpenRaidGeometry,
    member_blocks: u64,
    out_usable_blocks: *mut u64,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    match geometry.usable_blocks(member_blocks) {
        Ok(value) => unsafe { write_out(out_usable_blocks, value) },
        Err(error) => map_geometry_error(error),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_map_lba(
    geometry: *const OpenRaidGeometry,
    lba: u64,
    out_mapping: *mut OpenRaidMapping,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    match geometry.map_lba(lba) {
        Ok(mapping) => unsafe {
            write_out(
                out_mapping,
                OpenRaidMapping {
                    stripe: mapping.stripe,
                    data_slot: mapping.data_slot,
                    block_in_stripe: mapping.block_in_stripe,
                },
            )
        },
        Err(error) => map_geometry_error(error),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_member_block(
    geometry: *const OpenRaidGeometry,
    mapping: *const OpenRaidMapping,
    out_member_block: *mut u64,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    if mapping.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let input = unsafe { *mapping };
    let lba_mapping = LbaMapping {
        stripe: input.stripe,
        data_slot: input.data_slot,
        block_in_stripe: input.block_in_stripe,
    };
    match geometry.member_block(&lba_mapping) {
        Ok(value) => unsafe { write_out(out_member_block, value) },
        Err(error) => map_geometry_error(error),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_data_copies(
    geometry: *const OpenRaidGeometry,
    stripe: u64,
    data_slot: u16,
    out_members: *mut u16,
    out_capacity: usize,
    out_count: *mut usize,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    if out_count.is_null() || (out_capacity > 0 && out_members.is_null()) {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let output = if out_capacity == 0 {
        &mut []
    } else {
        unsafe { slice::from_raw_parts_mut(out_members, out_capacity) }
    };
    match geometry.data_copies(stripe, data_slot, output) {
        Ok(count) => {
            unsafe { *out_count = count };
            OPENRAID_OK
        }
        Err(error) => map_geometry_error(error),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_parity_placement(
    geometry: *const OpenRaidGeometry,
    stripe: u64,
    out_placement: *mut OpenRaidParityPlacement,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let placement = geometry.parity_placement(stripe);
    let value = OpenRaidParityPlacement {
        p_member: placement.p.unwrap_or(0),
        q_member: placement.q.unwrap_or(0),
        has_p: u8::from(placement.p.is_some()),
        has_q: u8::from(placement.q.is_some()),
    };
    unsafe { write_out(out_placement, value) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_geometry_member_role(
    geometry: *const OpenRaidGeometry,
    stripe: u64,
    member: u16,
    out_kind: *mut u8,
    out_data_slot: *mut u16,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    if out_kind.is_null() || out_data_slot.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    match geometry.member_role(stripe, member) {
        Ok(role) => {
            let (kind, slot) = match role {
                MemberRole::Data(slot) => (0u8, slot),
                MemberRole::ParityP => (1u8, 0),
                MemberRole::ParityQ => (2u8, 0),
            };
            unsafe {
                *out_kind = kind;
                *out_data_slot = slot;
            }
            OPENRAID_OK
        }
        Err(error) => map_geometry_error(error),
    }
}

unsafe fn parity_generate(
    data_blocks: *const *const u8,
    data_count: usize,
    block_len: usize,
    out: *mut u8,
    weighted: bool,
) -> OpenRaidStatus {
    if data_count == 0 || data_count > 255 || data_blocks.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let Some(output) = (unsafe { output_bytes_mut(out, block_len) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let mut references: [&[u8]; 255] = [&[]; 255];
    for (index, reference) in references.iter_mut().take(data_count).enumerate() {
        let pointer = unsafe { *data_blocks.add(index) };
        let Some(block) = (unsafe { input_bytes(pointer, block_len) }) else {
            return OPENRAID_ERR_INVALID_ARGUMENT;
        };
        *reference = block;
    }
    let refs = &references[..data_count];
    let result = if weighted {
        parity_q(refs, output)
    } else {
        parity_p(refs, output)
    };
    match result {
        Ok(()) => OPENRAID_OK,
        Err(error) => map_code_error(error),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_parity_p(
    data_blocks: *const *const u8,
    data_count: usize,
    block_len: usize,
    out: *mut u8,
) -> OpenRaidStatus {
    unsafe { parity_generate(data_blocks, data_count, block_len, out, false) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_parity_q(
    data_blocks: *const *const u8,
    data_count: usize,
    block_len: usize,
    out: *mut u8,
) -> OpenRaidStatus {
    unsafe { parity_generate(data_blocks, data_count, block_len, out, true) }
}

unsafe fn read_data_blocks<'a>(
    geometry: &Geometry,
    data_blocks: *const *const u8,
    block_len: usize,
) -> Result<[Option<&'a [u8]>; 255], OpenRaidStatus> {
    if data_blocks.is_null() {
        return Err(OPENRAID_ERR_INVALID_ARGUMENT);
    }
    let data_count = usize::from(geometry.data_members());
    let mut slots: [Option<&'a [u8]>; 255] = [None; 255];
    for (slot, entry) in slots.iter_mut().take(data_count).enumerate() {
        let pointer = unsafe { *data_blocks.add(slot) };
        *entry = unsafe { input_optional_block(pointer, block_len) };
    }
    Ok(slots)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_recover_mirror_block(
    geometry: *const OpenRaidGeometry,
    copies: *const *const u8,
    block_len: usize,
    out: *mut u8,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    if copies.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let copy_count = usize::from(geometry.copies_per_data_block());
    let mut slots: [Option<&[u8]>; 255] = [None; 255];
    for (index, slot) in slots.iter_mut().take(copy_count).enumerate() {
        let pointer = unsafe { *copies.add(index) };
        *slot = unsafe { input_optional_block(pointer, block_len) };
    }
    let Some(output) = (unsafe { output_bytes_mut(out, block_len) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    match geometry.recover_mirror_block_into(&slots[..copy_count], output) {
        Ok(_) => OPENRAID_OK,
        Err(error) => map_code_error(error),
    }
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn openraid_recover_parity_stripe(
    geometry: *const OpenRaidGeometry,
    data_blocks: *const *const u8,
    p: *const u8,
    q: *const u8,
    block_len: usize,
    data_out: *mut u8,
    p_out: *mut u8,
    q_out: *mut u8,
) -> OpenRaidStatus {
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let data_count = usize::from(geometry.data_members());
    let Some(total) = data_count.checked_mul(block_len) else {
        return OPENRAID_ERR_ARITHMETIC_OVERFLOW;
    };
    let slots = match unsafe { read_data_blocks(geometry, data_blocks, block_len) } {
        Ok(slots) => slots,
        Err(status) => return status,
    };
    let p_input = unsafe { input_optional_block(p, block_len) };
    let q_input = unsafe { input_optional_block(q, block_len) };
    let Some(data_output) = (unsafe { output_bytes_mut(data_out, total) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let Some(p_output) = (unsafe { output_bytes_mut(p_out, block_len) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let q_output: Option<&mut [u8]> = if geometry.parity_members() == 2 {
        if q_out.is_null() {
            return OPENRAID_ERR_MISSING_OUTPUT;
        }
        match unsafe { output_bytes_mut(q_out, block_len) } {
            Some(output) => Some(output),
            None => return OPENRAID_ERR_INVALID_ARGUMENT,
        }
    } else {
        if !q_out.is_null() {
            return OPENRAID_ERR_UNSUPPORTED;
        }
        None
    };
    let result = geometry.recover_parity_stripe_into(
        &slots[..data_count],
        p_input,
        q_input,
        block_len,
        data_output,
        p_output,
        q_output,
    );
    match result {
        Ok(()) => OPENRAID_OK,
        Err(error) => map_code_error(error),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_crc32c(
    data: *const u8,
    length: usize,
    out_crc: *mut u32,
) -> OpenRaidStatus {
    if out_crc.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let Some(input) = (unsafe { input_bytes(data, length) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    unsafe { *out_crc = crc32c(input) };
    OPENRAID_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_superblock_init(
    storage: *mut c_void,
    storage_size: usize,
    geometry: *const OpenRaidGeometry,
    array_uuid: *const u8,
    member_uuid: *const u8,
    device_fingerprint: *const u8,
    member_blocks: u64,
    generation: u64,
    copy_id: u16,
    out_superblock: *mut *mut OpenRaidSuperblock,
) -> OpenRaidStatus {
    if !unsafe { storage_ok::<Superblock>(storage, storage_size) } || out_superblock.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let Some(geometry) = (unsafe { geometry_ref(geometry) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let Some(array_uuid) = (unsafe { read_uuid::<16>(array_uuid) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let Some(member_uuid) = (unsafe { read_uuid::<16>(member_uuid) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let Some(device_fingerprint) = (unsafe { read_uuid::<32>(device_fingerprint) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let value = match Superblock::new(
        *geometry,
        array_uuid,
        member_uuid,
        device_fingerprint,
        member_blocks,
        generation,
        copy_id,
    ) {
        Ok(value) => value,
        Err(error) => return map_format_error(error),
    };
    unsafe {
        ptr::write(storage.cast::<Superblock>(), value);
        *out_superblock = storage.cast::<OpenRaidSuperblock>();
    }
    OPENRAID_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_superblock_decode(
    storage: *mut c_void,
    storage_size: usize,
    block: *const u8,
    block_len: usize,
    out_superblock: *mut *mut OpenRaidSuperblock,
) -> OpenRaidStatus {
    if !unsafe { storage_ok::<Superblock>(storage, storage_size) } || out_superblock.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    if block_len != SUPERBLOCK_SIZE {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let Some(bytes) = (unsafe { input_bytes(block, block_len) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let value = match Superblock::decode(bytes) {
        Ok(value) => value,
        Err(error) => return map_format_error(error),
    };
    unsafe {
        ptr::write(storage.cast::<Superblock>(), value);
        *out_superblock = storage.cast::<OpenRaidSuperblock>();
    }
    OPENRAID_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_superblock_encode(
    superblock: *const OpenRaidSuperblock,
    out_block: *mut u8,
    out_block_len: usize,
) -> OpenRaidStatus {
    let Some(superblock) = (unsafe { superblock_ref(superblock) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    if out_block_len != SUPERBLOCK_SIZE || out_block.is_null() {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let encoded = match superblock.encode() {
        Ok(encoded) => encoded,
        Err(error) => return map_format_error(error),
    };
    unsafe { ptr::copy_nonoverlapping(encoded.as_ptr(), out_block, SUPERBLOCK_SIZE) };
    OPENRAID_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_superblock_get_info(
    superblock: *const OpenRaidSuperblock,
    out_info: *mut OpenRaidSuperblockInfo,
) -> OpenRaidStatus {
    let Some(superblock) = (unsafe { superblock_ref(superblock) }) else {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    };
    let geometry = superblock.geometry;
    let info = OpenRaidSuperblockInfo {
        generation: superblock.generation,
        flags: superblock.flags,
        copy_id: superblock.copy_id,
        level: geometry.level().code(),
        parity_members: geometry.parity_members(),
        members: geometry.members(),
        data_members: geometry.data_members(),
        reserved0: 0,
        stripe_blocks: geometry.stripe_blocks(),
        member_blocks: superblock.member_blocks,
        data_start_block: superblock.data_start_block,
        data_end_block: superblock.data_end_block,
        array_uuid: superblock.array_uuid,
        member_uuid: superblock.member_uuid,
        device_fingerprint: superblock.device_fingerprint,
    };
    unsafe { write_out(out_info, info) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openraid_select_superblock(
    head_a: *const u8,
    head_b: *const u8,
    tail_a: *const u8,
    tail_b: *const u8,
    out_block: *mut u8,
    out_block_len: usize,
    out_valid_mask: *mut u8,
) -> OpenRaidStatus {
    if out_block_len != SUPERBLOCK_SIZE
        || out_block.is_null()
        || out_valid_mask.is_null()
        || head_a.is_null()
        || head_b.is_null()
        || tail_a.is_null()
        || tail_b.is_null()
    {
        return OPENRAID_ERR_INVALID_ARGUMENT;
    }
    let slices = unsafe {
        [
            slice::from_raw_parts(head_a, SUPERBLOCK_SIZE),
            slice::from_raw_parts(head_b, SUPERBLOCK_SIZE),
            slice::from_raw_parts(tail_a, SUPERBLOCK_SIZE),
            slice::from_raw_parts(tail_b, SUPERBLOCK_SIZE),
        ]
    };
    let selected = match select_superblock(slices) {
        Ok(selected) => selected,
        Err(error) => return map_copy_set_error(error),
    };
    let encoded = match selected.superblock.encode() {
        Ok(encoded) => encoded,
        Err(error) => return map_format_error(error),
    };
    unsafe {
        ptr::copy_nonoverlapping(encoded.as_ptr(), out_block, SUPERBLOCK_SIZE);
        *out_valid_mask = selected.valid_copy_mask;
    }
    OPENRAID_OK
}

const _: () = {
    assert!(size_of::<Geometry>() <= OPENRAID_GEOMETRY_STORAGE_BYTES);
    assert!(align_of::<Geometry>() <= OPENRAID_GEOMETRY_ALIGNMENT);
    assert!(size_of::<Superblock>() <= OPENRAID_SUPERBLOCK_STORAGE_BYTES);
    assert!(align_of::<Superblock>() <= OPENRAID_SUPERBLOCK_ALIGNMENT);
    assert!(BLOCK_SIZE == 4096);
    assert!(SUPERBLOCK_SIZE == 4096);
};
