//! Devices that Windows knows of and that are there right now.

use rw_proto::{Part, PartKind};
use windows::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::{
                CM_GETIDLIST_FILTER_CLASS, CM_GETIDLIST_FILTER_ENUMERATOR,
                CM_GETIDLIST_FILTER_PRESENT, CM_Get_Child, CM_Get_DevNode_PropertyW,
                CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW, CM_Get_Sibling,
                CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_BUFFER_SMALL, CR_SUCCESS,
                GUID_DEVCLASS_BATTERY, GUID_DEVCLASS_BLUETOOTH, GUID_DEVCLASS_CAMERA,
                GUID_DEVCLASS_CDROM, GUID_DEVCLASS_DISKDRIVE, GUID_DEVCLASS_DISPLAY,
                GUID_DEVCLASS_IMAGE, GUID_DEVCLASS_KEYBOARD, GUID_DEVCLASS_MEDIA,
                GUID_DEVCLASS_MONITOR, GUID_DEVCLASS_MOUSE, GUID_DEVCLASS_NET,
                GUID_DEVCLASS_PRINTER, GUID_DEVCLASS_WPD,
            },
            Properties::{
                DEVPKEY_Device_BusReportedDeviceDesc, DEVPKEY_Device_ClassGuid,
                DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_FriendlyName,
                DEVPKEY_Device_InLocalMachineContainer, DEVPKEY_Device_Service, DEVPROPTYPE,
            },
        },
        Foundation::DEVPROPKEY,
        System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
    },
    core::{GUID, PCWSTR},
};

use super::{part, screens, tidy};
use crate::{
    registry::{Key, Root, Value},
    wide,
};

pub(super) const USB: &str = "usb";
pub(super) const CARD: &str = "card";
pub(super) const DISC: &str = "disc";
pub(super) const BATTERY: &str = "battery";

/// How many devices may sit behind one plug. More than this means a loop.
const MOST_BEHIND: usize = 200;

/// Something that Windows knows.
#[derive(Clone, Copy)]
struct Device(u32);

enum Filter {
    /// How it is connected, such as "USB".
    Bus(&'static str),
    Class(GUID),
}

/// The names of devices that are there, such as `USB\VID_046D&PID_C077\6&1A2B&0&3`.
fn present(filter: &Filter) -> Option<Vec<String>> {
    let (text, flag) = match filter {
        Filter::Bus(bus) => ((*bus).to_owned(), CM_GETIDLIST_FILTER_ENUMERATOR),
        Filter::Class(class) => (format!("{{{class:?}}}"), CM_GETIDLIST_FILTER_CLASS),
    };
    let (text, flags) = (wide(text), flag | CM_GETIDLIST_FILTER_PRESENT);
    let filter = PCWSTR(text.as_ptr());
    for _ in 0..5 {
        let mut length = 0;
        // SAFETY: the filter ends in a zero.
        let sized = unsafe { CM_Get_Device_ID_List_SizeW(&mut length, filter, flags) };
        if sized != CR_SUCCESS {
            break;
        }
        let mut names = vec![0u16; length as usize + 1];
        // SAFETY: as above, and the buffer knows its own size.
        match unsafe { CM_Get_Device_ID_ListW(filter, &mut names, flags) } {
            CR_SUCCESS => {
                let names = names.split(|unit| *unit == 0).filter(|name| !name.is_empty());
                return Some(names.map(String::from_utf16_lossy).collect());
            }
            // Something was plugged in meanwhile.
            CR_BUFFER_SMALL => {}
            _ => break,
        }
    }
    tracing::debug!("Windows doesn't list its devices");
    None
}

impl Device {
    /// `None` if it has just gone.
    fn find(name: &str) -> Option<Self> {
        let (name, mut device) = (wide(name), 0);
        // SAFETY: the name ends in a zero.
        let found = unsafe {
            CM_Locate_DevNodeW(&mut device, PCWSTR(name.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
        };
        (found == CR_SUCCESS).then_some(Self(device))
    }

    fn property<const SIZE: usize>(self, key: &DEVPROPKEY) -> Option<([u8; SIZE], usize)> {
        let mut bytes = [0; SIZE];
        let (mut kind, mut length) = (DEVPROPTYPE::default(), SIZE as u32);
        // SAFETY: `length` says how much room there is.
        let result = unsafe {
            CM_Get_DevNode_PropertyW(
                self.0,
                key,
                &mut kind,
                Some(bytes.as_mut_ptr()),
                &mut length,
                0,
            )
        };
        (result == CR_SUCCESS).then_some((bytes, length as usize))
    }

    fn text(self, key: &DEVPROPKEY) -> Option<String> {
        let (bytes, length) = self.property::<1024>(key)?;
        let (units, _) = bytes[..length].as_chunks::<2>();
        let units: Vec<u16> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
        tidy(&String::from_utf16_lossy(&units))
    }

    fn name(self) -> Option<String> {
        self.text(&DEVPKEY_Device_FriendlyName).or_else(|| self.text(&DEVPKEY_Device_DeviceDesc))
    }

    fn class(self) -> Option<GUID> {
        let (bytes, _) = self.property::<16>(&DEVPKEY_Device_ClassGuid)?;
        let [a, b, c, d, e, f, g, h, rest @ ..] = bytes;
        Some(GUID {
            data1: u32::from_le_bytes([a, b, c, d]),
            data2: u16::from_le_bytes([e, f]),
            data3: u16::from_le_bytes([g, h]),
            data4: rest,
        })
    }

    /// Whether it is a part of the PC itself that nobody can unplug.
    fn is_built_in(self) -> bool {
        let known = self.property::<1>(&DEVPKEY_Device_InLocalMachineContainer);
        known.is_some_and(|([is_built_in], _)| is_built_in != 0)
    }

    /// What kinds of devices it consists of.
    fn classes(self) -> Vec<GUID> {
        let mut classes: Vec<_> = self.class().into_iter().collect();
        let mut open = vec![self];
        let mut seen = 0;
        while let Some(device) = open.pop() {
            let mut next = 0;
            // SAFETY: these only write the number of a device.
            let mut found = unsafe { CM_Get_Child(&mut next, device.0, 0) };
            while found == CR_SUCCESS && seen < MOST_BEHIND {
                seen += 1;
                let child = Self(next);
                classes.extend(child.class());
                open.push(child);
                // SAFETY: as above.
                found = unsafe { CM_Get_Sibling(&mut next, child.0, 0) };
            }
        }
        classes
    }
}

/// Everything in a USB port, without hubs and without what is built in.
pub(super) fn plugged_in() -> Option<Vec<Part>> {
    let names = present(&Filter::Bus("USB"))?;
    let mut parts = Vec::new();
    for name in &names {
        let Some(id) = UsbId::read(name) else { continue };
        let Some(device) = Device::find(name) else { continue };
        let service = device.text(&DEVPKEY_Device_Service).unwrap_or_default();
        if service.to_lowercase().starts_with("usbhub") || device.is_built_in() {
            continue;
        }
        let own_name = device.text(&DEVPKEY_Device_BusReportedDeviceDesc);
        let classes = device.classes();
        let Some(kind) = usb_kind(&classes, own_name.as_deref().unwrap_or_default()) else {
            continue;
        };
        parts.push(id.described(kind, own_name));
    }
    Some(parts)
}

/// Who made a USB device, which model it is, and which one of them.
#[derive(Debug, PartialEq, Eq)]
struct UsbId {
    maker: u16,
    model: u16,
    serial: Option<String>,
}

impl UsbId {
    /// `None` if this isn't a device of its own but a part of one.
    fn read(name: &str) -> Option<Self> {
        let mut pieces = name.split('\\').skip(1);
        let (what, which) = (pieces.next()?, pieces.next()?);
        let digits = what.strip_prefix("VID_")?;
        let (maker, model) = digits.split_once("&PID_")?;
        let number = |digits: &str| u16::from_str_radix(digits, 16).ok();
        // Windows makes up a name with "&" for whatever has no serial number.
        let serial = (!which.contains('&')).then(|| super::real_serial(which)).flatten();
        Some(Self { maker: number(maker)?, model: number(model)?, serial })
    }

    fn described(self, kind: PartKind, own_name: Option<String>) -> Part {
        let Self { maker, model, serial } = self;
        let name = match (usb_maker(maker), own_name) {
            (Some(maker), Some(name)) if name.to_lowercase().contains(&maker.to_lowercase()) => {
                name
            }
            (Some(maker), Some(name)) => format!("{maker} {name}"),
            (None, Some(name)) => name,
            (Some(maker), None) => format!("{maker} {}", kind.label()),
            (None, None) => {
                let label = kind.label();
                let first = label.chars().next().into_iter().flat_map(char::to_uppercase);
                format!("{}{} {maker:04X}:{model:04X}", first.collect::<String>(), &label[1..])
            }
        };
        let mut found = part(kind, USB, &name, serial);
        let number = found.serial.as_deref().unwrap_or_default();
        found.id = format!("{USB}:{maker:04X}:{model:04X}:{number}");
        found
    }
}

/// What people would call it. `None` for radios, which come and go with a key.
fn usb_kind(classes: &[GUID], name: &str) -> Option<PartKind> {
    let has = |class: GUID| classes.contains(&class);
    let name = name.to_lowercase();
    let kind = if has(GUID_DEVCLASS_BLUETOOTH) {
        return None;
    } else if has(GUID_DEVCLASS_DISKDRIVE) {
        PartKind::Stick
    } else if has(GUID_DEVCLASS_WPD) {
        PartKind::Phone
    } else if has(GUID_DEVCLASS_PRINTER) {
        PartKind::Printer
    } else if has(GUID_DEVCLASS_CDROM) {
        PartKind::Optical
    } else if has(GUID_DEVCLASS_CAMERA) || has(GUID_DEVCLASS_IMAGE) {
        PartKind::Camera
    } else if has(GUID_DEVCLASS_NET) {
        PartKind::Network
    } else if has(GUID_DEVCLASS_MEDIA) {
        PartKind::Sound
    } else {
        // Many a mouse can also press keys, and many a keyboard can move the pointer.
        match (has(GUID_DEVCLASS_KEYBOARD), has(GUID_DEVCLASS_MOUSE)) {
            (true, true) if name.contains("mouse") => PartKind::Mouse,
            (true, true) if name.contains("keyboard") => PartKind::Keyboard,
            (true, true) => PartKind::Receiver,
            (true, false) => PartKind::Keyboard,
            (false, true) => PartKind::Mouse,
            (false, false) => PartKind::Other,
        }
    };
    Some(kind)
}

/// Makers that are common in schools. The USB Implementers Forum gave them these numbers.
fn usb_maker(number: u16) -> Option<&'static str> {
    Some(match number {
        0x03F0 => "HP",
        0x041E => "Creative",
        0x0458 => "Genius",
        0x045E => "Microsoft",
        0x0461 => "Primax",
        0x046A => "Cherry",
        0x046D => "Logitech",
        0x047D => "Kensington",
        0x047F => "Plantronics",
        0x04A9 => "Canon",
        0x04B8 => "Epson",
        0x04CA => "Lite-On",
        0x04E8 => "Samsung",
        0x04F2 => "Chicony",
        0x04F9 => "Brother",
        0x056A => "Wacom",
        0x05AC => "Apple",
        0x0781 => "SanDisk",
        0x0951 => "Kingston",
        0x09DA => "A4Tech",
        0x0B05 => "ASUS",
        0x0B0E => "Jabra",
        0x0BDA => "Realtek",
        0x1038 => "SteelSeries",
        0x1532 => "Razer",
        0x17EF => "Lenovo",
        0x413C => "Dell",
        _ => return None,
    })
}

/// Graphics, network and sound cards.
pub(super) fn cards() -> Option<Vec<Part>> {
    let names = present(&Filter::Bus("PCI"))?;
    let mut parts = Vec::new();
    for name in &names {
        let Some(device) = Device::find(name) else { continue };
        let kind = match device.class() {
            Some(GUID_DEVCLASS_DISPLAY) => PartKind::Graphics,
            Some(GUID_DEVCLASS_NET) => PartKind::Network,
            Some(GUID_DEVCLASS_MEDIA) => PartKind::Sound,
            _ => continue,
        };
        let shown = device.name().unwrap_or_else(|| kind.label().to_owned());
        let mut found = part(kind, CARD, &shown, None);
        // The maker, the model and the version, as in `PCI\VEN_10DE&DEV_2504&...\...`.
        found.id = format!("{CARD}:{}", name.split('\\').nth(1).unwrap_or_default());
        parts.push(found);
    }
    Some(parts)
}

/// Drives for discs inside the PC.
pub(super) fn disc_drives() -> Option<Vec<Part>> {
    let names = present(&Filter::Class(GUID_DEVCLASS_CDROM))?;
    let mut parts = Vec::new();
    for name in names.iter().map(|name| name.to_uppercase()) {
        // An image file that somebody has opened looks like a drive as well, and those
        // with a USB plug are listed with the others.
        if name.contains("VIRTUAL") || name.starts_with("USB") {
            continue;
        }
        let Some(device) = Device::find(&name) else { continue };
        let shown = device.name().unwrap_or_else(|| "Disc drive".to_owned());
        parts.push(part(PartKind::Optical, DISC, &shown, None));
    }
    Some(parts)
}

/// Batteries of laptops, but not of a power supply that is plugged in.
pub(super) fn batteries() -> Option<Vec<Part>> {
    /// Windows says so when there is none.
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: it only fills in `status`.
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    match status.BatteryFlag {
        UNKNOWN => return None,
        flag if flag & NO_BATTERY != 0 => return Some(Vec::new()),
        _ => {}
    }
    // The slot is always there, so this says no more than that it isn't empty.
    present(&Filter::Class(GUID_DEVCLASS_BATTERY))?;
    Some(vec![part(PartKind::Battery, BATTERY, "Battery", None)])
}

/// Screens with a plug. The one of a laptop goes away when it is closed.
pub(super) fn screens() -> Option<Vec<Part>> {
    let names = present(&Filter::Class(GUID_DEVCLASS_MONITOR))?;
    let mut parts = Vec::new();
    for name in &names {
        let Some(device) = Device::find(name) else { continue };
        if device.is_built_in() {
            continue;
        }
        let path = format!(r"SYSTEM\CurrentControlSet\Enum\{name}\Device Parameters");
        let value = Key::open(Root::Machine, &path).ok()?.and_then(|key| key.get("EDID").ok()?);
        let described = match value {
            Some(Value::Other { bytes, .. }) => screens::described(&bytes),
            _ => None,
        };
        // Screens of remote sessions and of capture programs don't say who they are.
        parts.extend(described);
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usb_device_is_known_by_its_numbers() {
        let read = |name| UsbId::read(name).map(|id| (id.maker, id.model, id.serial));
        assert_eq!(read(r"USB\VID_046D&PID_C077\6&1A2B3C&0&3"), Some((0x046D, 0xC077, None)));
        let serial = Some("4C530001".to_owned());
        assert_eq!(read(r"USB\VID_0781&PID_5581\4C530001"), Some((0x0781, 0x5581, serial)));
        // A part of one, and a hub of the PC itself.
        assert_eq!(read(r"USB\VID_046D&PID_C52B&MI_00\7&1A2B&0&0000"), None);
        assert_eq!(read(r"USB\ROOT_HUB30\4&1A2B&0&0"), None);
        assert_eq!(read("USB"), None);
    }

    #[test]
    fn the_same_mouse_in_another_port_is_the_same_mouse() {
        let described = |name, own: Option<&str>| {
            let id = UsbId::read(name).unwrap();
            id.described(PartKind::Mouse, own.map(str::to_owned))
        };
        let own = Some("USB Optical Mouse");
        let mouse = described(r"USB\VID_046D&PID_C077\6&1&0&3", own);
        assert_eq!(mouse, described(r"USB\VID_046D&PID_C077\6&1&0&4", own));
        assert_eq!(mouse.name, "Logitech USB Optical Mouse");
        assert_eq!(described(r"USB\VID_046D&PID_C077\6&1&0&4", None).name, "Logitech mouse");
        assert_eq!(described(r"USB\VID_FFF0&PID_C077\6&1&0&4", None).name, "Mouse FFF0:C077");
    }

    #[test]
    fn people_have_names_for_devices() {
        use PartKind::{Camera, Keyboard, Mouse, Phone, Receiver, Stick};
        let both = [GUID_DEVCLASS_KEYBOARD, GUID_DEVCLASS_MOUSE];
        for (classes, name, kind) in [
            (&both[..], "USB Receiver", Some(Receiver)),
            (&both, "Gaming Mouse G502", Some(Mouse)),
            (&both, "Wired Keyboard K120", Some(Keyboard)),
            (&both[1..], "", Some(Mouse)),
            (&[GUID_DEVCLASS_MEDIA, GUID_DEVCLASS_CAMERA], "HD Webcam", Some(Camera)),
            (&[GUID_DEVCLASS_DISKDRIVE, GUID_DEVCLASS_WPD], "Ultra", Some(Stick)),
            (&[GUID_DEVCLASS_WPD], "Galaxy", Some(Phone)),
            (&[GUID_DEVCLASS_BLUETOOTH], "", None),
        ] {
            assert_eq!(usb_kind(classes, name), kind, "{name}");
        }
    }
}
