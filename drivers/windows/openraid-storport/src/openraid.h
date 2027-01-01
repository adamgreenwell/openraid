/*
 * OpenRAID Windows Storport test-signing spike.
 *
 * Minimal virtual miniport that exposes one read-only 16 MiB RAM disk. This is
 * a Phase 0 feasibility vehicle, not the production OpenRAID data path.
 */

#ifndef OPENRAID_STORPORT_H
#define OPENRAID_STORPORT_H

#include <ntddk.h>
#include <ntdef.h>
#include <storport.h>
#include <ntddscsi.h>

#define OPENRAID_INQUIRY_NAME        "OPENRAID"
#define OPENRAID_PRODUCT_ID       "RO RAMDISK      "
#define OPENRAID_PRODUCT_REVISION "1.0 "
#define OPENRAID_SERIAL_NUMBER    "OPENRAID-SPIKE-0001"

#define OPENRAID_BLOCK_SIZE 512u
#define OPENRAID_DISK_SIZE  (16u * 1024u * 1024u)
#define OPENRAID_BLOCK_COUNT (OPENRAID_DISK_SIZE / OPENRAID_BLOCK_SIZE)
#define OPENRAID_POOL_TAG 'AARO' /* "ORAA" in little-endian text */

#define OPENRAID_EXTENSION_SIGNATURE 0x4F415252u /* 'OARR' */

typedef struct _OPENRAID_ADAPTER_EXTENSION {
    ULONG Signature;
    PUCHAR DiskBuffer;
    ULONG DiskSizeBytes;
    ULONG BlockSize;
    ULONG BlockCount;
    volatile LONG RequestsSeen;
} OPENRAID_ADAPTER_EXTENSION, *POPENRAID_ADAPTER_EXTENSION;

/* Driver entry and Storport callbacks (driver.c). */
DRIVER_INITIALIZE DriverEntry;

ULONG OpenRaidFindAdapter(
    _In_ PVOID DeviceExtension,
    _In_ PVOID HwContext,
    _In_ PVOID BusInformation,
    _In_ PVOID LowerDevice,
    _In_ PCHAR ArgumentString,
    _Inout_ PPORT_CONFIGURATION_INFORMATION ConfigInfo,
    _Out_ PBOOLEAN Again);

BOOLEAN OpenRaidInitialize(_In_ PVOID DeviceExtension);

BOOLEAN OpenRaidStartIo(
    _In_ PVOID DeviceExtension,
    _Inout_ PSCSI_REQUEST_BLOCK Srb);

SCSI_ADAPTER_CONTROL_STATUS OpenRaidAdapterControl(
    _In_ PVOID DeviceExtension,
    _In_ SCSI_ADAPTER_CONTROL_TYPE ControlType,
    _In_ PVOID Parameters);

BOOLEAN OpenRaidResetBus(
    _In_ PVOID DeviceExtension,
    _In_ ULONG BusId);

VOID OpenRaidFreeAdapterResources(_In_ PVOID DeviceExtension);

/* SCSI command handling (scsi.c). */
UCHAR OpenRaidExecuteScsi(
    _In_ POPENRAID_ADAPTER_EXTENSION Adapter,
    _Inout_ PSCSI_REQUEST_BLOCK Srb);

#endif /* OPENRAID_STORPORT_H */
