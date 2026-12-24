// Speakers, headphones and microphones: list them and choose the ones macOS uses.
use serde::Serialize;
use std::ffi::{c_char, c_void, CStr};

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub output: bool,
    pub input: bool,
    pub default_output: bool,
    pub default_input: bool,
}

pub fn list() -> Vec<Device> {
    let default_output = get_u32(SYSTEM_OBJECT, b"dOut", b"glob").unwrap_or(0);
    let default_input = get_u32(SYSTEM_OBJECT, b"dIn ", b"glob").unwrap_or(0);
    let mut devices: Vec<Device> = all_devices()
        .into_iter()
        .filter(|&id| get_u32(id, b"hidn", b"glob") != Some(1) && !is_ours(id))
        .filter_map(|id| {
            let output = has_streams(id, b"outp");
            let input = has_streams(id, b"inpt");
            (output || input).then(|| Device {
                id,
                name: name(id).unwrap_or_else(|| format!("Device {id}")),
                output,
                input,
                default_output: id == default_output,
                default_input: id == default_input,
            })
        })
        .collect();
    devices.sort_by_key(|d| d.name.to_lowercase());
    devices
}

/// 0 if there is none.
pub fn default_output() -> u32 {
    get_u32(SYSTEM_OBJECT, b"dOut", b"glob").unwrap_or(0)
}

/// `output`: the speakers, otherwise the microphone.
pub fn set_default(id: u32, output: bool) -> Result<(), String> {
    let device = list().into_iter().find(|d| d.id == id).ok_or("this device is gone")?;
    if (output && !device.output) || (!output && !device.input) {
        return Err("this device can't do that".into());
    }
    let addr = address(if output { b"dOut" } else { b"dIn " }, b"glob");
    let status = unsafe {
        AudioObjectSetPropertyData(SYSTEM_OBJECT, &addr, 0, std::ptr::null(), 4, (&id as *const u32).cast())
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("macOS said no (error {status})"))
    }
}

// --- Core Audio, called directly (no extra crate) ---

#[repr(C)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringGetCString(string: *const c_void, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFRelease(object: *const c_void);
}

const SYSTEM_OBJECT: u32 = 1;
const UTF8: u32 = 0x0800_0100;

/// Core Audio names properties and scopes with four letters: "dOut", "outp"…
fn address(selector: &[u8; 4], scope: &[u8; 4]) -> PropertyAddress {
    PropertyAddress {
        selector: u32::from_be_bytes(*selector),
        scope: u32::from_be_bytes(*scope),
        element: 0,
    }
}

fn data_size(object: u32, selector: &[u8; 4], scope: &[u8; 4]) -> Option<u32> {
    let addr = address(selector, scope);
    let mut size = 0u32;
    let status = unsafe { AudioObjectGetPropertyDataSize(object, &addr, 0, std::ptr::null(), &mut size) };
    (status == 0).then_some(size)
}

fn get_u32(object: u32, selector: &[u8; 4], scope: &[u8; 4]) -> Option<u32> {
    let addr = address(selector, scope);
    let mut value = 0u32;
    let mut size = 4u32;
    let status = unsafe {
        AudioObjectGetPropertyData(object, &addr, 0, std::ptr::null(), &mut size, (&mut value as *mut u32).cast())
    };
    (status == 0).then_some(value)
}

fn all_devices() -> Vec<u32> {
    let Some(size) = data_size(SYSTEM_OBJECT, b"dev#", b"glob") else { return Vec::new() };
    let addr = address(b"dev#", b"glob");
    let mut ids = vec![0u32; size as usize / 4];
    let mut size = size;
    let status = unsafe {
        AudioObjectGetPropertyData(SYSTEM_OBJECT, &addr, 0, std::ptr::null(), &mut size, ids.as_mut_ptr().cast())
    };
    if status != 0 {
        return Vec::new();
    }
    ids.truncate(size as usize / 4);
    ids
}

/// True if the device has sound streams that way: "outp" (speakers) or "inpt" (microphone).
fn has_streams(device: u32, scope: &[u8; 4]) -> bool {
    data_size(device, b"stm#", scope).is_some_and(|size| size > 0)
}

fn name(device: u32) -> Option<String> {
    get_string(device, b"lnam")
}

/// The device AudioFocus makes to lower or listen to an app (volume_tap.m). Other programs never see
/// it, but we do: without this it would be among the speakers to choose.
fn is_ours(device: u32) -> bool {
    get_string(device, b"uid ").is_some_and(|uid| uid.starts_with("com.audiofocus.tap."))
}

fn get_string(device: u32, selector: &[u8; 4]) -> Option<String> {
    let addr = address(selector, b"glob");
    let mut string: *const c_void = std::ptr::null();
    let mut size = std::mem::size_of::<*const c_void>() as u32;
    unsafe {
        if AudioObjectGetPropertyData(device, &addr, 0, std::ptr::null(), &mut size, (&mut string as *mut *const c_void).cast()) != 0
            || string.is_null()
        {
            return None;
        }
        let mut buffer = [0 as c_char; 256];
        let ok = CFStringGetCString(string, buffer.as_mut_ptr(), buffer.len() as isize, UTF8);
        CFRelease(string); // macOS gave us a copy: we must free it
        (ok != 0).then(|| CStr::from_ptr(buffer.as_ptr()).to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    /// Reads this Mac's devices: run with `cargo test -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn lists_this_macs_devices() {
        let devices = super::list();
        for d in &devices {
            println!("{d:?}");
        }
        assert_eq!(devices.iter().filter(|d| d.default_output).count(), 1);
    }
}
