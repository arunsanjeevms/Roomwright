//! Drives inside this PC, as Windows numbers them.

use std::{
    ffi::c_void, fs::File, io, os::windows::fs::OpenOptionsExt, os::windows::io::AsRawHandle,
};

use rw_proto::{Part, PartKind};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BusTypeFileBackedVirtual, BusTypeNvme, BusTypeSd, BusTypeUsb, BusTypeVirtual,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
    System::{
        IO::DeviceIoControl,
        Ioctl::{
            DISK_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_QUERY_PROPERTY,
            NVMeDataTypeIdentify, ProtocolTypeNvme, STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_ID,
            StorageAdapterProtocolSpecificProperty, StorageDeviceProperty,
        },
    },
};

use super::{part, real_serial, tidy};

pub(super) const WAY: &str = "drive";
/// There may be gaps between the numbers.
const HIGHEST: u32 = 32;
/// The answer of an NVMe drive when it is asked who it is.
const IDENTITY: usize = 4096;

/// `None` if there is a drive that can't be asked.
pub(super) fn read() -> Option<Vec<Part>> {
    let mut drives = Vec::new();
    for number in 0..HIGHEST {
        // Without any rights, which is enough for asking who it is.
        let drive = File::options()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .open(format!(r"\\.\PhysicalDrive{number}"));
        match drive {
            Ok(drive) => drives.extend(ask(&drive)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::debug!(%error, number, "a drive can't be opened");
                return None;
            }
        }
    }
    Some(drives)
}

/// Nothing if it isn't inside the PC, or isn't a real drive at all.
fn ask(drive: &File) -> Option<Option<Part>> {
    let answer = query(drive, StorageDeviceProperty, &[], 1024)?;
    if answer.len() < size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        return None;
    }
    // SAFETY: the buffer is long enough, and any bytes make a valid description.
    let about = unsafe { answer.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>().read_unaligned() };
    let bus = about.BusType;
    if [BusTypeUsb, BusTypeSd, BusTypeVirtual, BusTypeFileBackedVirtual].contains(&bus) {
        return Some(None);
    }
    let text = |offset: u32| {
        let bytes = answer.get(offset as usize..).filter(|_| offset != 0)?;
        let text = bytes.split(|byte| *byte == 0).next()?;
        tidy(&String::from_utf8_lossy(text))
    };
    let maker = text(about.VendorIdOffset).filter(|maker| !is_only_a_bus(maker));
    let name = match (maker, text(about.ProductIdOffset)) {
        (Some(maker), Some(model)) => format!("{maker} {model}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => "Drive".to_owned(),
    };
    let mut found = part(PartKind::Drive, WAY, &name, text(about.SerialNumberOffset));
    found.size = size(drive);
    // Windows shows another number for these than the one on the label.
    if bus == BusTypeNvme
        && let Some(label) = label_of_nvme(drive)
    {
        found.serial = Some(label);
    }
    Some(Some(found))
}

fn is_only_a_bus(maker: &str) -> bool {
    ["NVMe", "ATA", "SATA", "SCSI", "(Standard disk drives)"].contains(&maker)
}

fn size(drive: &File) -> Option<u64> {
    let answer = control(drive, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256)?;
    let at = std::mem::offset_of!(DISK_GEOMETRY_EX, DiskSize);
    let size = answer.get(at..at + 8)?.try_into().ok()?;
    Some(u64::from_le_bytes(size)).filter(|size| *size > 0)
}

fn label_of_nvme(drive: &File) -> Option<String> {
    const REQUEST: usize = 40;
    let numbers = [
        ProtocolTypeNvme.0 as u32,
        NVMeDataTypeIdentify.0 as u32,
        // The drive as a whole, and not one of its parts.
        1,
        0,
        REQUEST as u32,
        IDENTITY as u32,
        0,
        0,
        0,
        0,
    ];
    let request: Vec<u8> = numbers.iter().flat_map(|number: &u32| number.to_le_bytes()).collect();
    let room = 8 + REQUEST + IDENTITY;
    let answer = query(drive, StorageAdapterProtocolSpecificProperty, &request, room)?;
    // The answer begins with its version and size, and then repeats the question.
    let number = |at: usize| {
        let bytes = answer.get(at..at + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes) as usize)
    };
    let (offset, length) = (number(8 + 16)?, number(8 + 20)?);
    let identity = answer.get(8 + offset..).filter(|_| length >= 24)?;
    real_serial(&String::from_utf8_lossy(identity.get(4..24)?))
}

fn query(drive: &File, what: STORAGE_PROPERTY_ID, more: &[u8], room: usize) -> Option<Vec<u8>> {
    let mut question = Vec::new();
    question.extend(what.0.to_le_bytes());
    // The usual kind of question.
    question.extend(0u32.to_le_bytes());
    question.extend(if more.is_empty() { &[0; 4] } else { more });
    // Windows wants the same size for both when a drive is asked directly.
    if !more.is_empty() {
        question.resize(room, 0);
    }
    control(drive, IOCTL_STORAGE_QUERY_PROPERTY, &question, room)
}

fn control(device: &File, code: u32, question: &[u8], room: usize) -> Option<Vec<u8>> {
    let mut answer = vec![0u8; room];
    let mut length = 0;
    // SAFETY: both buffers have the sizes that are given, and the device stays open.
    let result = unsafe {
        DeviceIoControl(
            HANDLE(device.as_raw_handle()),
            code,
            Some(question.as_ptr().cast::<c_void>()),
            question.len() as u32,
            Some(answer.as_mut_ptr().cast()),
            answer.len() as u32,
            Some(&mut length),
            None,
        )
    };
    result.inspect_err(|error| tracing::debug!(%error, code, "a device doesn't answer")).ok()?;
    answer.truncate(length as usize);
    Some(answer)
}
