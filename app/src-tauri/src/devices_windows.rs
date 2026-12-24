// Speakers, headphones and microphones: list them and choose the ones Windows uses.
use crate::audio_sessions::text;
use serde::Serialize;
use std::ffi::c_void;
use std::time::Duration;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
    eCommunications, eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, STGM_READ};
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, Result};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub output: bool,
    pub input: bool,
    pub default_output: bool,
    pub default_input: bool,
}

/// Those connected and switched on. Can take a moment: not on the main thread.
pub fn list() -> Result<Vec<Device>> {
    let _com = Com::start()?;
    let every = every()?;
    let mut devices = Vec::new();
    for (flow, output) in [(eRender, true), (eCapture, false)] {
        let default = default_id(&every, flow);
        let found = unsafe { every.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)? };
        for i in 0..unsafe { found.GetCount()? } {
            // One that goes away right now must not hide the others
            let Ok((id, name)) = unsafe { found.Item(i) }.and_then(|device| id_and_name(&device)) else { continue };
            let is_default = default.as_ref() == Some(&id);
            devices.push(Device { id, name, output, input: !output, default_output: output && is_default, default_input: !output && is_default });
        }
    }
    devices.sort_by_key(|d| d.name.to_lowercase());
    Ok(devices)
}

/// `output`: the speakers, otherwise the microphone. Windows keeps one for sounds and one for calls: both change.
pub fn set_default(id: &str, output: bool) -> std::result::Result<(), String> {
    let device = list().map_err(|e| e.message())?.into_iter().find(|d| d.id == id).ok_or("this device is gone")?;
    if device.output != output {
        return Err("this device can't do that".into());
    }
    let refused = |e: windows::core::Error| format!("Windows said no ({e})");
    let _com = Com::start().map_err(refused)?;
    set_everywhere(id).map_err(refused)?;
    // Windows can say yes and change nothing: only what it uses now tells
    let every = every().map_err(refused)?;
    let flow = if output { eRender } else { eCapture };
    for _ in 0..20 {
        if default_id(&every, flow).as_deref() == Some(id) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("Windows didn't change it".into())
}

/// COM on this thread, for as long as this value lives.
struct Com;

impl Com {
    fn start() -> Result<Com> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Com)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn every() -> Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// None: there is no device.
fn default_id(every: &IMMDeviceEnumerator, flow: EDataFlow) -> Option<String> {
    unsafe { every.GetDefaultAudioEndpoint(flow, eMultimedia).and_then(|device| device.GetId()).map(text).ok() }
}

/// The name is the one that Windows shows: "Speakers (Realtek(R) Audio)".
fn id_and_name(device: &IMMDevice) -> Result<(String, String)> {
    unsafe {
        let id = device.GetId().map(text)?;
        let name = device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
        Ok((id, name))
    }
}

/// Windows gives programs no way to change the default device: this is what its own settings use. It isn't
/// documented, but it has been the same since Windows 7.
const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const I_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
/// Where SetDefaultEndpoint is among its functions
const SET_DEFAULT_ENDPOINT: usize = 13;
type SetDefaultEndpoint = unsafe extern "system" fn(this: *mut c_void, id: PCWSTR, role: ERole) -> HRESULT;

fn set_everywhere(id: &str) -> Result<()> {
    let id = HSTRING::from(id);
    unsafe {
        let object: IUnknown = CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL)?;
        let mut policy = std::ptr::null_mut();
        object.query(&I_POLICY_CONFIG, &mut policy).ok()?;
        let policy = IUnknown::from_raw(policy); // freed at the end
        let functions = *policy.as_raw().cast::<*const *const c_void>();
        let set: SetDefaultEndpoint = std::mem::transmute(*functions.add(SET_DEFAULT_ENDPOINT));
        for role in [eConsole, eMultimedia, eCommunications] {
            set(policy.as_raw(), PCWSTR(id.as_ptr()), role).ok()?;
        }
    }
    Ok(())
}
