#include "openraid.h"

#define OPENRAID_SCSI_STATUS_GOOD 0x00
#define OPENRAID_SCSI_STATUS_CHECK_CONDITION 0x02

#define OPENRAID_SENSE_ILLEGAL_REQUEST 0x05
#define OPENRAID_SENSE_DATA_PROTECT 0x07

#define OPENRAID_ASC_INVALID_OPCODE 0x20
#define OPENRAID_ASC_LBA_OUT_OF_RANGE 0x21
#define OPENRAID_ASC_INVALID_FIELD_IN_CDB 0x24
#define OPENRAID_ASC_WRITE_PROTECTED 0x27

static ULONG OpenRaidReadBe32(_In_reads_(4) const UCHAR *bytes)
{
    return ((ULONG)bytes[0] << 24) |
           ((ULONG)bytes[1] << 16) |
           ((ULONG)bytes[2] << 8) |
           (ULONG)bytes[3];
}

static ULONGLONG OpenRaidReadBe64(_In_reads_(8) const UCHAR *bytes)
{
    return ((ULONGLONG)OpenRaidReadBe32(bytes) << 32) |
           (ULONGLONG)OpenRaidReadBe32(bytes + 4);
}

static VOID OpenRaidWriteBe32(_Out_writes_(4) UCHAR *bytes, ULONG value)
{
    bytes[0] = (UCHAR)(value >> 24);
    bytes[1] = (UCHAR)(value >> 16);
    bytes[2] = (UCHAR)(value >> 8);
    bytes[3] = (UCHAR)value;
}

static VOID OpenRaidWriteBe64(_Out_writes_(8) UCHAR *bytes, ULONGLONG value)
{
    OpenRaidWriteBe32(bytes, (ULONG)(value >> 32));
    OpenRaidWriteBe32(bytes + 4, (ULONG)value);
}

/*
 * Complete the request with CHECK CONDITION and a fixed-format sense buffer.
 * The caller must still return the returned status so HwStartIo completes the
 * SRB once.
 */
static UCHAR OpenRaidSenseError(
    _Inout_ PSCSI_REQUEST_BLOCK Srb,
    _In_ UCHAR senseKey,
    _In_ UCHAR additionalSenseCode,
    _In_ UCHAR additionalSenseCodeQualifier)
{
    UCHAR sense[18];

    RtlZeroMemory(sense, sizeof(sense));
    sense[0] = 0x70; /* Current error, fixed format. */
    sense[2] = (UCHAR)(senseKey & 0x0F);
    sense[7] = 10; /* Bytes following the additional sense length field. */
    sense[12] = additionalSenseCode;
    sense[13] = additionalSenseCodeQualifier;

    if (Srb->SenseInfoBuffer != NULL && Srb->SenseInfoBufferLength > 0) {
        ULONG length = (ULONG)Srb->SenseInfoBufferLength;
        if (length > sizeof(sense)) {
            length = sizeof(sense);
        }
        RtlCopyMemory(Srb->SenseInfoBuffer, sense, length);
    }

    Srb->ScsiStatus = OPENRAID_SCSI_STATUS_CHECK_CONDITION;
    Srb->SrbStatus = (UCHAR)(SRB_STATUS_ERROR | SRB_STATUS_AUTOSENSE_VALID);
    return Srb->SrbStatus;
}

static UCHAR OpenRaidCheckCdbLength(_Inout_ PSCSI_REQUEST_BLOCK Srb, _In_ UCHAR required)
{
    if (Srb->CdbLength < required) {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_FIELD_IN_CDB,
            0x00);
    }
    return SRB_STATUS_SUCCESS;
}

static UCHAR OpenRaidCompleteBuffer(
    _Inout_ PSCSI_REQUEST_BLOCK Srb,
    _In_reads_bytes_(sourceLength) const UCHAR *source,
    _In_ ULONG sourceLength,
    _In_ ULONG allocationLength)
{
    ULONG transferLength = Srb->DataTransferLength;

    if (allocationLength < transferLength) {
        transferLength = allocationLength;
    }
    if (transferLength > sourceLength) {
        transferLength = sourceLength;
    }
    if (Srb->DataBuffer == NULL || transferLength == 0) {
        Srb->DataTransferLength = 0;
        return SRB_STATUS_SUCCESS;
    }

    RtlCopyMemory(Srb->DataBuffer, source, transferLength);
    Srb->DataTransferLength = transferLength;
    return SRB_STATUS_SUCCESS;
}

static UCHAR OpenRaidReportLuns(
    _Inout_ PSCSI_REQUEST_BLOCK Srb)
{
    UCHAR response[16];
    UCHAR status;
    ULONG allocationLength;

    status = OpenRaidCheckCdbLength(Srb, 12);
    if (status != SRB_STATUS_SUCCESS) {
        return status;
    }
    allocationLength = OpenRaidReadBe32(Srb->Cdb + 6);
    RtlZeroMemory(response, sizeof(response));
    response[3] = 8; /* LUN list length: one 8-byte LUN. */
    /* response[8..15] is LUN 0, already zero. */
    return OpenRaidCompleteBuffer(Srb, response, sizeof(response), allocationLength);
}

static UCHAR OpenRaidRequestSense(_Inout_ PSCSI_REQUEST_BLOCK Srb)
{
    UCHAR response[18];
    UCHAR status;
    ULONG allocationLength;

    status = OpenRaidCheckCdbLength(Srb, 6);
    if (status != SRB_STATUS_SUCCESS) {
        return status;
    }
    allocationLength = Srb->Cdb[4];
    RtlZeroMemory(response, sizeof(response));
    response[0] = 0x70;
    response[7] = 10;
    return OpenRaidCompleteBuffer(Srb, response, sizeof(response), allocationLength);
}

static UCHAR OpenRaidInquiry(_Inout_ PSCSI_REQUEST_BLOCK Srb)
{
    UCHAR response[64];
    UCHAR status;
    BOOLEAN evpd;
    UCHAR pageCode;
    ULONG allocationLength;
    ULONG responseLength;

    status = OpenRaidCheckCdbLength(Srb, 6);
    if (status != SRB_STATUS_SUCCESS) {
        return status;
    }

    evpd = (Srb->Cdb[1] & 0x01) != 0;
    pageCode = Srb->Cdb[2];
    allocationLength = ((ULONG)Srb->Cdb[3] << 8) | (ULONG)Srb->Cdb[4];
    RtlZeroMemory(response, sizeof(response));

    if (!evpd) {
        if (pageCode != 0) {
            return OpenRaidSenseError(
                Srb,
                OPENRAID_SENSE_ILLEGAL_REQUEST,
                OPENRAID_ASC_INVALID_FIELD_IN_CDB,
                0x00);
        }
        /* Standard INQUIRY, direct-access device, non-removable. */
        response[0] = 0x00;
        response[1] = 0x00;
        response[2] = 0x06; /* SPC version. */
        response[3] = 0x02; /* Response data format. */
        response[4] = 31;   /* Additional length: 36 - 5. */
        RtlCopyMemory(response + 8, OPENRAID_INQUIRY_NAME, 8);
        RtlCopyMemory(response + 16, OPENRAID_PRODUCT_ID, 16);
        RtlCopyMemory(response + 32, OPENRAID_PRODUCT_REVISION, 4);
        responseLength = 36;
    } else if (pageCode == 0x00) {
        /* Supported VPD pages: 0x00, 0x80, 0x83. */
        response[0] = 0x00;
        response[1] = 0x00;
        response[2] = 0x00;
        response[3] = 0x03;
        response[4] = 0x00;
        response[5] = 0x80;
        response[6] = 0x83;
        responseLength = 7;
    } else if (pageCode == 0x80) {
        const ULONG serialLength = (ULONG)(sizeof(OPENRAID_SERIAL_NUMBER) - 1);
        response[0] = 0x00;
        response[1] = 0x80;
        response[2] = 0x00;
        response[3] = (UCHAR)serialLength;
        RtlCopyMemory(response + 4, OPENRAID_SERIAL_NUMBER, serialLength);
        responseLength = 4 + serialLength;
    } else if (pageCode == 0x83) {
        const ULONG identifierLength = (ULONG)(sizeof(OPENRAID_SERIAL_NUMBER) - 1);
        /*
         * One ASCII SCSI-name identifier descriptor (code set 2, type 8,
         * association 0). The page length covers the descriptor.
         */
        response[0] = 0x00;
        response[1] = 0x83;
        response[2] = 0x00;
        response[3] = (UCHAR)(4 + identifierLength);
        response[4] = 0x82;
        response[5] = 0x00;
        response[6] = 0x00;
        response[7] = (UCHAR)identifierLength;
        RtlCopyMemory(response + 8, OPENRAID_SERIAL_NUMBER, identifierLength);
        responseLength = 8 + identifierLength;
    } else {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_FIELD_IN_CDB,
            0x00);
    }

    return OpenRaidCompleteBuffer(Srb, response, responseLength, allocationLength);
}

static UCHAR OpenRaidReadCapacity10(_Inout_ PSCSI_REQUEST_BLOCK Srb)
{
    UCHAR response[8];
    UCHAR status;

    status = OpenRaidCheckCdbLength(Srb, 10);
    if (status != SRB_STATUS_SUCCESS) {
        return status;
    }
    if (Srb->DataTransferLength < sizeof(response)) {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_FIELD_IN_CDB,
            0x00);
    }
    if (Srb->DataBuffer == NULL) {
        Srb->DataTransferLength = 0;
        return SRB_STATUS_SUCCESS;
    }
    OpenRaidWriteBe32(response, OPENRAID_BLOCK_COUNT - 1);
    OpenRaidWriteBe32(response + 4, OPENRAID_BLOCK_SIZE);
    RtlCopyMemory(Srb->DataBuffer, response, sizeof(response));
    Srb->DataTransferLength = sizeof(response);
    return SRB_STATUS_SUCCESS;
}

static UCHAR OpenRaidReadCapacity16(_Inout_ PSCSI_REQUEST_BLOCK Srb)
{
    UCHAR response[32];
    UCHAR status;

    status = OpenRaidCheckCdbLength(Srb, 16);
    if (status != SRB_STATUS_SUCCESS) {
        return status;
    }
    if ((Srb->Cdb[1] & 0x1F) != 0x10) {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_FIELD_IN_CDB,
            0x00);
    }
    if (Srb->DataTransferLength < sizeof(response)) {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_FIELD_IN_CDB,
            0x00);
    }
    if (Srb->DataBuffer == NULL) {
        Srb->DataTransferLength = 0;
        return SRB_STATUS_SUCCESS;
    }
    RtlZeroMemory(response, sizeof(response));
    OpenRaidWriteBe64(response, (ULONGLONG)(OPENRAID_BLOCK_COUNT - 1));
    OpenRaidWriteBe32(response + 8, OPENRAID_BLOCK_SIZE);
    RtlCopyMemory(Srb->DataBuffer, response, sizeof(response));
    Srb->DataTransferLength = sizeof(response);
    return SRB_STATUS_SUCCESS;
}

static UCHAR OpenRaidRead(
    _In_ POPENRAID_ADAPTER_EXTENSION Adapter,
    _Inout_ PSCSI_REQUEST_BLOCK Srb,
    _In_ BOOLEAN is16)
{
    ULONGLONG lba;
    ULONG blocks;
    ULONGLONG byteOffset;
    ULONG byteCount;
    UCHAR status;
    UCHAR cdbLength = is16 ? 16 : 10;

    status = OpenRaidCheckCdbLength(Srb, cdbLength);
    if (status != SRB_STATUS_SUCCESS) {
        return status;
    }
    if (is16) {
        lba = OpenRaidReadBe64(Srb->Cdb + 2);
        blocks = OpenRaidReadBe32(Srb->Cdb + 10);
    } else {
        lba = (ULONGLONG)OpenRaidReadBe32(Srb->Cdb + 2);
        blocks = ((ULONG)Srb->Cdb[7] << 8) | (ULONG)Srb->Cdb[8];
    }

    if (blocks == 0) {
        Srb->DataTransferLength = 0;
        return SRB_STATUS_SUCCESS;
    }
    if (Adapter->DiskBuffer == NULL) {
        Srb->SrbStatus = SRB_STATUS_NO_DEVICE;
        return SRB_STATUS_NO_DEVICE;
    }
    if (lba >= (ULONGLONG)Adapter->BlockCount ||
        (ULONGLONG)blocks > (ULONGLONG)Adapter->BlockCount - lba) {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_LBA_OUT_OF_RANGE,
            0x00);
    }

    byteOffset = lba * (ULONGLONG)Adapter->BlockSize;
    byteCount = blocks * Adapter->BlockSize;
    if ((ULONGLONG)byteCount > (ULONGLONG)Srb->DataTransferLength ||
        Srb->DataBuffer == NULL) {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_FIELD_IN_CDB,
            0x00);
    }

    RtlCopyMemory(
        Srb->DataBuffer,
        Adapter->DiskBuffer + (SIZE_T)byteOffset,
        byteCount);
    Srb->DataTransferLength = byteCount;
    return SRB_STATUS_SUCCESS;
}

static UCHAR OpenRaidWriteRejected(_Inout_ PSCSI_REQUEST_BLOCK Srb, _In_ UCHAR cdbLength)
{
    UCHAR status = OpenRaidCheckCdbLength(Srb, cdbLength);
    if (status != SRB_STATUS_SUCCESS) {
        return status;
    }
    /* The RAM disk is read-only: fail writes with DATA PROTECT / WRITE PROTECTED. */
    return OpenRaidSenseError(
        Srb,
        OPENRAID_SENSE_DATA_PROTECT,
        OPENRAID_ASC_WRITE_PROTECTED,
        0x00);
}

static UCHAR OpenRaidModeSense(
    _Inout_ PSCSI_REQUEST_BLOCK Srb,
    _In_ BOOLEAN is10)
{
    UCHAR response[8 + 20];
    UCHAR status;
    UCHAR pageCode;
    ULONG allocationLength;
    ULONG headerLength = is10 ? 8 : 4;
    ULONG pageLength = 0;
    ULONG totalLength;
    ULONG transferLength;

    status = OpenRaidCheckCdbLength(Srb, is10 ? 10 : 6);
    if (status != SRB_STATUS_SUCCESS) {
        return status;
    }
    pageCode = (UCHAR)(Srb->Cdb[2] & 0x3F);
    allocationLength = is10
        ? (((ULONG)Srb->Cdb[7] << 8) | (ULONG)Srb->Cdb[8])
        : (ULONG)Srb->Cdb[4];

    if (pageCode != 0x08 && pageCode != 0x3F) {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_FIELD_IN_CDB,
            0x00);
    }

    RtlZeroMemory(response, sizeof(response));
    if (pageCode == 0x08 || pageCode == 0x3F) {
        /* Caching mode page (0x08): no write cache, no read cache. */
        UCHAR *page = response + headerLength;
        page[0] = 0x08;
        page[1] = 0x12;
        pageLength = 20;
    }
    totalLength = headerLength + pageLength;

    if (is10) {
        response[2] = 0x00; /* Direct-access block device. */
        response[3] = 0x80; /* Write protected. */
        /* Block descriptor length is zero. */
    } else {
        response[1] = 0x00;
        response[2] = 0x80; /* Write protected. */
        /* Block descriptor length is zero. */
    }

    transferLength = Srb->DataTransferLength;
    if (allocationLength < transferLength) {
        transferLength = allocationLength;
    }
    if (totalLength < transferLength) {
        transferLength = totalLength;
    }
    if (Srb->DataBuffer == NULL || transferLength == 0) {
        Srb->DataTransferLength = 0;
        return SRB_STATUS_SUCCESS;
    }

    if (is10) {
        ULONG modeLength = transferLength >= 2 ? transferLength - 2 : 0;
        response[0] = (UCHAR)(modeLength >> 8);
        response[1] = (UCHAR)modeLength;
    } else {
        response[0] = (UCHAR)(transferLength > 1 ? transferLength - 1 : 0);
    }

    RtlCopyMemory(Srb->DataBuffer, response, transferLength);
    Srb->DataTransferLength = transferLength;
    return SRB_STATUS_SUCCESS;
}

UCHAR OpenRaidExecuteScsi(
    _In_ POPENRAID_ADAPTER_EXTENSION Adapter,
    _Inout_ PSCSI_REQUEST_BLOCK Srb)
{
    UCHAR opcode;
    UCHAR status;

    if (Adapter == NULL || Adapter->Signature != OPENRAID_EXTENSION_SIGNATURE) {
        Srb->SrbStatus = SRB_STATUS_NO_DEVICE;
        return SRB_STATUS_NO_DEVICE;
    }
    if (Srb->CdbLength == 0) {
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_FIELD_IN_CDB,
            0x00);
    }
    if (Srb->PathId != 0 || Srb->TargetId != 0) {
        Srb->SrbStatus = SRB_STATUS_NO_DEVICE;
        return SRB_STATUS_NO_DEVICE;
    }
    if (Srb->Lun != 0) {
        Srb->SrbStatus = SRB_STATUS_INVALID_LUN;
        return SRB_STATUS_INVALID_LUN;
    }

    opcode = Srb->Cdb[0];
    switch (opcode) {
    case 0x00: /* TEST UNIT READY */
    case 0x1B: /* START STOP UNIT */
        return SRB_STATUS_SUCCESS;

    case 0x1A: /* MODE SENSE(6) */
        return OpenRaidModeSense(Srb, FALSE);

    case 0x5A: /* MODE SENSE(10) */
        return OpenRaidModeSense(Srb, TRUE);

    case 0x03: /* REQUEST SENSE */
        return OpenRaidRequestSense(Srb);

    case 0x12: /* INQUIRY */
        return OpenRaidInquiry(Srb);

    case 0x25: /* READ CAPACITY(10) */
        return OpenRaidReadCapacity10(Srb);

    case 0x9E: /* READ CAPACITY(16) / SERVICE ACTION IN(16) */
        return OpenRaidReadCapacity16(Srb);

    case 0x28: /* READ(10) */
        return OpenRaidRead(Adapter, Srb, FALSE);

    case 0x88: /* READ(16) */
        return OpenRaidRead(Adapter, Srb, TRUE);

    case 0x2A: /* WRITE(10) */
        return OpenRaidWriteRejected(Srb, 10);

    case 0x8A: /* WRITE(16) */
        return OpenRaidWriteRejected(Srb, 16);

    case 0x35: /* SYNCHRONIZE CACHE(10) */
    case 0x2F: /* VERIFY(10) */
        status = OpenRaidCheckCdbLength(Srb, 10);
        if (status != SRB_STATUS_SUCCESS) {
            return status;
        }
        return SRB_STATUS_SUCCESS;

    case 0x91: /* SYNCHRONIZE CACHE(16) */
    case 0x8F: /* VERIFY(16) */
        status = OpenRaidCheckCdbLength(Srb, 16);
        if (status != SRB_STATUS_SUCCESS) {
            return status;
        }
        return SRB_STATUS_SUCCESS;

    case 0xA0: /* REPORT LUNS */
        return OpenRaidReportLuns(Srb);

    default:
        return OpenRaidSenseError(
            Srb,
            OPENRAID_SENSE_ILLEGAL_REQUEST,
            OPENRAID_ASC_INVALID_OPCODE,
            0x00);
    }
}
