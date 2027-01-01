#include "openraid.h"

/*
 * Deterministic read-only contents: byte[offset] = (offset * 13 + 7) & 0xFF.
 * The pattern is documented so test scripts can verify reads without writing
 * any data to the disk.
 */
static VOID OpenRaidFillDisk(_Out_writes_bytes_(Size) PUCHAR Buffer, _In_ ULONG Size)
{
    ULONG index;

    for (index = 0; index < Size; index++) {
        Buffer[index] = (UCHAR)((index * 13u + 7u) & 0xFFu);
    }
}

NTSTATUS DriverEntry(
    _In_ PDRIVER_OBJECT DriverObject,
    _In_ PUNICODE_STRING RegistryPath)
{
    VIRTUAL_HW_INITIALIZATION_DATA initData;
    ULONG status;

    RtlZeroMemory(&initData, sizeof(initData));
    initData.HwInitializationDataSize = sizeof(VIRTUAL_HW_INITIALIZATION_DATA);
    initData.HwFindAdapter = OpenRaidFindAdapter;
    initData.HwInitialize = OpenRaidInitialize;
    initData.HwStartIo = OpenRaidStartIo;
    initData.HwAdapterControl = OpenRaidAdapterControl;
    initData.HwResetBus = OpenRaidResetBus;
    initData.HwFreeAdapterResources = OpenRaidFreeAdapterResources;
    initData.HwBuildIo = NULL;
    initData.AdapterInterfaceType = Internal;
    initData.DeviceExtensionSize = sizeof(OPENRAID_ADAPTER_EXTENSION);
    initData.SpecificLuExtensionSize = 0;
    initData.SrbExtensionSize = 0;

    status = StorPortInitialize(
        DriverObject,
        RegistryPath,
        (PHW_INITIALIZATION_DATA)&initData,
        NULL);

    return (NTSTATUS)status;
}

ULONG OpenRaidFindAdapter(
    _In_ PVOID DeviceExtension,
    _In_ PVOID HwContext,
    _In_ PVOID BusInformation,
    _In_ PVOID LowerDevice,
    _In_ PCHAR ArgumentString,
    _Inout_ PPORT_CONFIGURATION_INFORMATION ConfigInfo,
    _Out_ PBOOLEAN Again)
{
    UNREFERENCED_PARAMETER(DeviceExtension);
    UNREFERENCED_PARAMETER(HwContext);
    UNREFERENCED_PARAMETER(BusInformation);
    UNREFERENCED_PARAMETER(LowerDevice);
    UNREFERENCED_PARAMETER(ArgumentString);

    ConfigInfo->VirtualDevice = TRUE;
    ConfigInfo->WmiDataProvider = FALSE;
    ConfigInfo->NumberOfBuses = 1;
    ConfigInfo->MaximumNumberOfTargets = 1;
    ConfigInfo->MaximumTransferLength = SP_UNINITIALIZED_VALUE;
    ConfigInfo->AlignmentMask = 0x3;
    ConfigInfo->CachesData = FALSE;
    ConfigInfo->SynchronizationModel = StorSynchronizeFullDuplex;
    ConfigInfo->ScatterGather = TRUE;

    *Again = FALSE;
    return SP_RETURN_FOUND;
}

BOOLEAN OpenRaidInitialize(_In_ PVOID DeviceExtension)
{
    POPENRAID_ADAPTER_EXTENSION adapter = (POPENRAID_ADAPTER_EXTENSION)DeviceExtension;

    RtlZeroMemory(adapter, sizeof(*adapter));
    adapter->DiskSizeBytes = OPENRAID_DISK_SIZE;
    adapter->BlockSize = OPENRAID_BLOCK_SIZE;
    adapter->BlockCount = OPENRAID_BLOCK_COUNT;
    adapter->DiskBuffer = (PUCHAR)ExAllocatePool2(
        POOL_FLAG_NON_PAGED,
        OPENRAID_DISK_SIZE,
        OPENRAID_POOL_TAG);
    if (adapter->DiskBuffer == NULL) {
        return FALSE;
    }

    OpenRaidFillDisk(adapter->DiskBuffer, OPENRAID_DISK_SIZE);
    adapter->Signature = OPENRAID_EXTENSION_SIGNATURE;
    return TRUE;
}

static UCHAR OpenRaidHandlePnP(
    _Inout_ PSCSI_PNP_REQUEST_BLOCK PnpSrb)
{
    switch (PnpSrb->PnPAction) {
    case StorQueryCapabilities:
        if (PnpSrb->DataBuffer != NULL &&
            PnpSrb->DataTransferLength >= sizeof(STOR_DEVICE_CAPABILITIES)) {
            PSTOR_DEVICE_CAPABILITIES capabilities =
                (PSTOR_DEVICE_CAPABILITIES)PnpSrb->DataBuffer;
            RtlZeroMemory(capabilities, sizeof(*capabilities));
            capabilities->Removable = FALSE;
            capabilities->SurpriseRemovalOK = FALSE;
            PnpSrb->DataTransferLength = sizeof(*capabilities);
        }
        return SRB_STATUS_SUCCESS;
    default:
        return SRB_STATUS_SUCCESS;
    }
}

BOOLEAN OpenRaidStartIo(
    _In_ PVOID DeviceExtension,
    _Inout_ PSCSI_REQUEST_BLOCK Srb)
{
    POPENRAID_ADAPTER_EXTENSION adapter = (POPENRAID_ADAPTER_EXTENSION)DeviceExtension;
    UCHAR srbStatus = SRB_STATUS_INVALID_REQUEST;

    if (Srb == NULL) {
        return TRUE;
    }

    InterlockedIncrement(&adapter->RequestsSeen);

    switch (Srb->Function) {
    case SRB_FUNCTION_EXECUTE_SCSI:
        srbStatus = OpenRaidExecuteScsi(adapter, Srb);
        break;
    case SRB_FUNCTION_PNP:
        srbStatus = OpenRaidHandlePnP((PSCSI_PNP_REQUEST_BLOCK)Srb);
        break;
    case SRB_FUNCTION_POWER:
    case SRB_FUNCTION_SHUTDOWN:
    case SRB_FUNCTION_RESET_DEVICE:
    case SRB_FUNCTION_RESET_LOGICAL_UNIT:
        srbStatus = SRB_STATUS_SUCCESS;
        break;
    default:
        srbStatus = SRB_STATUS_INVALID_REQUEST;
        break;
    }

    Srb->SrbStatus = srbStatus;
    StorPortNotification(RequestComplete, adapter, Srb);
    return TRUE;
}

SCSI_ADAPTER_CONTROL_STATUS OpenRaidAdapterControl(
    _In_ PVOID DeviceExtension,
    _In_ SCSI_ADAPTER_CONTROL_TYPE ControlType,
    _In_ PVOID Parameters)
{
    UNREFERENCED_PARAMETER(DeviceExtension);

    if (ControlType == ScsiQuerySupportedControlTypes) {
        PSCSI_SUPPORTED_CONTROL_TYPE_LIST list =
            (PSCSI_SUPPORTED_CONTROL_TYPE_LIST)Parameters;
        ULONG index;

        for (index = 0; index < list->MaxControlType; index++) {
            if (index == ScsiQuerySupportedControlTypes ||
                index == ScsiStopAdapter ||
                index == ScsiRestartAdapter ||
                index == ScsiSetBootConfig ||
                index == ScsiSetRunningConfig) {
                list->SupportedTypeList[index] = TRUE;
            }
        }
    }

    return ScsiAdapterControlSuccess;
}

BOOLEAN OpenRaidResetBus(
    _In_ PVOID DeviceExtension,
    _In_ ULONG BusId)
{
    UNREFERENCED_PARAMETER(DeviceExtension);
    UNREFERENCED_PARAMETER(BusId);
    return TRUE;
}

VOID OpenRaidFreeAdapterResources(_In_ PVOID DeviceExtension)
{
    POPENRAID_ADAPTER_EXTENSION adapter = (POPENRAID_ADAPTER_EXTENSION)DeviceExtension;

    if (adapter == NULL) {
        return;
    }
    if (adapter->DiskBuffer != NULL) {
        ExFreePoolWithTag(adapter->DiskBuffer, OPENRAID_POOL_TAG);
        adapter->DiskBuffer = NULL;
    }
    adapter->Signature = 0;
}
