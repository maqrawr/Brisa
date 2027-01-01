//! El brillo del monitor, por el cable de vídeo (DDC/CI). Solo se usa si se activa en los ajustes: en algunos modelos
//! consultarlo da problemas. Es lento, así que siempre va en otro hilo.

use std::sync::Mutex;

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};

use super::{Data, deliver};

/// Lo último que se pidió. `Some` mientras un hilo lo esté aplicando.
static WANTED: Mutex<Option<f32>> = Mutex::new(None);

fn with_monitor<T>(run: impl FnOnce(&PHYSICAL_MONITOR) -> Option<T>) -> Option<T> {
    unsafe {
        let screen = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut n = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(screen, &mut n).ok()?;
        let mut all = vec![PHYSICAL_MONITOR::default(); n as usize];
        GetPhysicalMonitorsFromHMONITOR(screen, &mut all).ok()?;
        let out = all.first().and_then(run);
        let _ = DestroyPhysicalMonitors(&all);
        out
    }
}

fn range(m: &PHYSICAL_MONITOR) -> Option<(u32, u32, u32)> {
    let (mut low, mut now, mut high) = (0, 0, 0);
    let handle = m.hPhysicalMonitor;
    (unsafe { GetMonitorBrightness(handle, &mut low, &mut now, &mut high) } != 0 && high > low).then_some((low, now, high))
}

pub fn read() {
    std::thread::spawn(|| {
        let now = with_monitor(range).map(|(low, now, high)| now.saturating_sub(low) as f32 / (high - low) as f32);
        deliver(Data::Brightness(now));
    });
}

/// Al arrastrar llegan muchos valores: solo se aplica el último.
pub fn set(v: f32) {
    if WANTED.lock().unwrap().replace(v).is_some() {
        return;
    }
    std::thread::spawn(|| {
        with_monitor(|m| {
            let (low, _, high) = range(m)?;
            let mut done = None;
            loop {
                let wanted = *WANTED.lock().unwrap();
                if wanted == done {
                    return Some(());
                }
                let v = wanted?;
                let handle = m.hPhysicalMonitor;
                unsafe { SetMonitorBrightness(handle, low + (v * (high - low) as f32).round() as u32) };
                done = wanted;
            }
        });
        *WANTED.lock().unwrap() = None;
    });
}
