// The sounds and the microphones of Windows: one "session" for each program on each device in use.
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, eMultimedia,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::core::{Interface, PWSTR};

/// Less than this isn't sound: an app that sends only zeros gives about 0.00000000002.
pub const NO_SOUND: f32 = 0.00001;

/// Every session on every device in use, with the ID of its device: those of the default one first.
/// `flow`: eRender for the outputs, eCapture for the microphones.
pub fn all(flow: EDataFlow) -> windows::core::Result<Vec<(String, IAudioSessionControl2)>> {
    let mut sessions = Vec::new();
    unsafe {
        let every: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let default = every.GetDefaultAudioEndpoint(flow, eMultimedia).and_then(|device| device.GetId()).map(text).ok();
        let list = every.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut devices: Vec<(bool, String, IMMDevice)> = Vec::new();
        for i in 0..list.GetCount()? {
            let device = list.Item(i)?;
            let id = device.GetId().map(text)?;
            devices.push((Some(&id) != default.as_ref(), id, device));
        }
        devices.sort_by_key(|(other, ..)| *other);
        for (_, id, device) in devices {
            // A device that goes away right now must not hide the others
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(list) = manager.GetSessionEnumerator() else { continue };
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(control) = list.GetSession(i).and_then(|session| session.cast::<IAudioSessionControl2>()) else { continue };
                sessions.push((id.clone(), control));
            }
        }
    }
    Ok(sessions)
}

/// A text that Windows gave us: we must free it.
pub fn text(from: PWSTR) -> String {
    unsafe {
        let text = from.to_string().unwrap_or_default();
        CoTaskMemFree(Some(from.0.cast()));
        text
    }
}
