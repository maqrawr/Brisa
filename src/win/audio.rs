//! Volumen general y de cada app, con las API públicas de audio de Windows.

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl, IAudioMeterInformation};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{Interface, PCWSTR, Result, implement};

use super::{WM_AUDIO, apps};

/// Un sitio por donde puede salir el sonido.
#[derive(Clone)]
pub struct Output {
    id: String,
    pub name: String,
    /// El que Windows usa ahora.
    pub on: bool,
}

/// Elegir la salida no tiene API pública: es la interfaz interna que usa la propia Configuración de Windows, la misma de
/// otros mezcladores conocidos. Si algún día cambia, elegir abre la página de Windows.
mod policy {
    use windows::Win32::Media::Audio::ERole;
    use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR, interface};

    pub const CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    type Unused = *const core::ffi::c_void;

    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    pub unsafe trait IPolicyConfig: IUnknown {
        pub fn get_mix_format(&self, a: Unused, b: Unused) -> HRESULT;
        pub fn get_device_format(&self, a: Unused, b: i32, c: Unused) -> HRESULT;
        pub fn reset_device_format(&self, a: Unused) -> HRESULT;
        pub fn set_device_format(&self, a: Unused, b: Unused, c: Unused) -> HRESULT;
        pub fn get_processing_period(&self, a: Unused, b: i32, c: Unused, d: Unused) -> HRESULT;
        pub fn set_processing_period(&self, a: Unused, b: Unused) -> HRESULT;
        pub fn get_share_mode(&self, a: Unused, b: Unused) -> HRESULT;
        pub fn set_share_mode(&self, a: Unused, b: Unused) -> HRESULT;
        pub fn get_property_value(&self, a: Unused, b: Unused, c: Unused) -> HRESULT;
        pub fn set_property_value(&self, a: Unused, b: Unused, c: Unused) -> HRESULT;
        pub fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
        pub fn set_endpoint_visibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
    }
}

pub struct Session {
    /// La ruta del programa.
    pub key: String,
    pub name: String,
    pub volume: f32,
    pub muted: bool,
    controls: Vec<ISimpleAudioVolume>,
}

impl Session {
    pub fn set(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        for c in &self.controls {
            let _ = unsafe { c.SetMasterVolume(self.volume, std::ptr::null()) };
        }
        if self.muted && self.volume > 0.0 {
            self.toggle_mute();
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted ^= true;
        for c in &self.controls {
            let _ = unsafe { c.SetMute(self.muted, std::ptr::null()) };
        }
    }
}

struct Device {
    name: String,
    device: IMMDevice,
    volume: IAudioEndpointVolume,
    meter: Option<IAudioMeterInformation>,
    callback: IAudioEndpointVolumeCallback,
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = unsafe { self.volume.UnregisterControlChangeNotify(&self.callback) };
    }
}

pub struct Audio {
    hwnd: HWND,
    devices: Option<IMMDeviceEnumerator>,
    watcher: Option<IMMNotificationClient>,
    device: Option<Device>,
    pub volume: f32,
    pub muted: bool,
}

impl Audio {
    pub fn new(hwnd: HWND) -> Self {
        let devices: Option<IMMDeviceEnumerator> = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
        let watcher: IMMNotificationClient = DeviceWatcher(hwnd.0 as isize).into();
        let watcher = devices.as_ref().filter(|d| unsafe { d.RegisterEndpointNotificationCallback(&watcher) }.is_ok()).map(|_| watcher);
        let mut a = Self { hwnd, devices, watcher, device: None, volume: 0.0, muted: false };
        a.reconnect();
        a
    }

    /// Al cambiar de auriculares a altavoces, por ejemplo.
    pub fn reconnect(&mut self) {
        self.device = None;
        self.device = self.open().ok();
        self.refresh();
    }

    fn open(&self) -> Result<Device> {
        unsafe {
            let devices = self.devices.as_ref().ok_or(windows::Win32::Foundation::E_FAIL)?;
            let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let name = device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName).map(|v| v.to_string()).unwrap_or_default();
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            let callback: IAudioEndpointVolumeCallback = VolumeWatcher(self.hwnd.0 as isize).into();
            volume.RegisterControlChangeNotify(&callback)?;
            let meter = device.Activate(CLSCTX_ALL, None).ok();
            Ok(Device { name, device, volume, meter, callback })
        }
    }

    pub fn refresh(&mut self) {
        if let Some(d) = &self.device {
            unsafe {
                self.volume = d.volume.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                self.muted = d.volume.GetMute().is_ok_and(|m| m.as_bool());
            }
        } else if cfg!(feature = "wine") {
            (self.volume, self.muted) = (0.6, false);
        }
    }

    pub fn device_name(&self) -> &str {
        self.device.as_ref().map_or("Sin salida de audio", |d| &d.name)
    }

    pub fn outputs(&self) -> Vec<Output> {
        let list = || -> Result<Vec<Output>> {
            unsafe {
                let devices = self.devices.as_ref().ok_or(windows::Win32::Foundation::E_FAIL)?;
                let text = |d: &IMMDevice| -> Result<String> {
                    let id = d.GetId()?;
                    let text = id.to_string();
                    CoTaskMemFree(Some(id.0 as *const _));
                    Ok(text?)
                };
                let now = devices.GetDefaultAudioEndpoint(eRender, eMultimedia).and_then(|d| text(&d)).unwrap_or_default();
                let all = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
                let mut out = Vec::new();
                for i in 0..all.GetCount()? {
                    let d = all.Item(i)?;
                    let id = text(&d)?;
                    let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName).map(|v| v.to_string()).unwrap_or_default();
                    out.push(Output { on: id == now, id, name });
                }
                Ok(out)
            }
        };
        let found = list().unwrap_or_default();
        if cfg!(feature = "wine") && found.is_empty() {
            let demo = |name: &str, on| Output { id: name.into(), name: name.into(), on };
            return vec![demo("Audífonos (USB Audio)", true), demo("Monitor (NVIDIA High Definition Audio)", false), demo("Altavoces (Realtek Audio)", false)];
        }
        found
    }

    /// Manda el sonido a otra salida, también el de las llamadas. `false` si Windows no quiso.
    pub fn choose(&mut self, to: &Output) -> bool {
        let id = windows::core::HSTRING::from(&to.id);
        let done = unsafe { CoCreateInstance::<_, policy::IPolicyConfig>(&policy::CLIENT, None, CLSCTX_ALL) }
            .and_then(|p| [eConsole, eMultimedia, eCommunications].into_iter().try_for_each(|role| unsafe { p.set_default_endpoint(PCWSTR(id.as_ptr()), role) }.ok()));
        self.reconnect();
        done.is_ok()
    }

    pub fn set(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        if let Some(d) = &self.device {
            let _ = unsafe { d.volume.SetMasterVolumeLevelScalar(self.volume, std::ptr::null()) };
        }
        if self.muted && self.volume > 0.0 {
            self.toggle_mute();
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted ^= true;
        if let Some(d) = &self.device {
            let _ = unsafe { d.volume.SetMute(self.muted, std::ptr::null()) };
        }
    }

    fn microphone(&self) -> Result<IAudioEndpointVolume> {
        unsafe { self.devices.as_ref().ok_or(windows::Win32::Foundation::E_FAIL)?.GetDefaultAudioEndpoint(eCapture, eCommunications)?.Activate(CLSCTX_ALL, None) }
    }

    /// Si el micrófono está abierto; `None` si no hay.
    pub fn microphone_on(&self) -> Option<bool> {
        let muted = self.microphone().and_then(|m| unsafe { m.GetMute() });
        if cfg!(feature = "wine") { Some(true) } else { muted.ok().map(|m| !m.as_bool()) }
    }

    pub fn set_microphone(&self, on: bool) {
        let _ = self.microphone().and_then(|m| unsafe { m.SetMute(!on, std::ptr::null()) });
    }

    /// Lo fuerte que suena ahora, de 0 a 1.
    pub fn peak(&self) -> f32 {
        self.device.as_ref().and_then(|d| d.meter.as_ref()).and_then(|m| unsafe { m.GetPeakValue() }.ok()).unwrap_or(0.0)
    }

    /// Las apps con sonido abierto, una fila por programa.
    pub fn sessions(&self) -> Vec<Session> {
        if cfg!(feature = "wine") && self.device.is_none() {
            let demo = |key: &str, name: &str, volume| Session { key: key.into(), name: name.into(), volume, muted: false, controls: vec![] };
            return vec![demo("C:\\windows\\regedit.exe", "Discord", 0.35), demo("C:\\windows\\system32\\taskmgr.exe", "Steam", 0.8)];
        }
        let mut out: Vec<Session> = Vec::new();
        let _ = self.each_session(|control, simple| unsafe {
            if control.IsSystemSoundsSession().0 == 0 || control.GetState()? == AudioSessionStateExpired {
                return Ok(());
            }
            let Some(key) = apps::process_path(control.GetProcessId()?) else { return Ok(()) };
            if let Some(s) = out.iter_mut().find(|s| crate::pins::same(&s.key, &key)) {
                s.controls.push(simple);
                return Ok(());
            }
            let (volume, muted) = (simple.GetMasterVolume()?, simple.GetMute()?.as_bool());
            out.push(Session { name: apps::display_name(&key), key, volume, muted, controls: vec![simple] });
            Ok(())
        });
        out.sort_by_key(|s| s.name.to_lowercase());
        out
    }

    fn each_session(&self, mut each: impl FnMut(IAudioSessionControl2, ISimpleAudioVolume) -> Result<()>) -> Result<()> {
        let Some(d) = &self.device else { return Ok(()) };
        unsafe {
            let manager: IAudioSessionManager2 = d.device.Activate(CLSCTX_ALL, None)?;
            let list = manager.GetSessionEnumerator()?;
            for i in 0..list.GetCount()? {
                let control: IAudioSessionControl2 = list.GetSession(i)?.cast()?;
                let simple = control.cast()?;
                // Una app que se cierra justo ahora no debe ocultar a las demás.
                let _ = each(control, simple);
            }
        }
        Ok(())
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        if let (Some(d), Some(w)) = (&self.devices, &self.watcher) {
            let _ = unsafe { d.UnregisterEndpointNotificationCallback(w) };
        }
    }
}

fn notify(hwnd: isize, device_changed: bool) {
    let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_AUDIO, WPARAM(device_changed as usize), LPARAM(0)) };
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeWatcher(isize);

impl IAudioEndpointVolumeCallback_Impl for VolumeWatcher_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        notify(self.0, false);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceWatcher(isize);

impl IMMNotificationClient_Impl for DeviceWatcher_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eMultimedia {
            notify(self.0, true);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

