//! Soltar carpetas y archivos en el dock.
//!
//! Durante un arrastre, Windows no manda los movimientos del ratón a las demás ventanas. Solo un destino registrado se
//! entera de que algo pasa por encima, y es lo que permite que un dock escondido se asome.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, POINT, POINTL};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::core::{Ref, Result, implement};

use super::{Event, push};

const FILES: FORMATETC = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };

/// Hace que la ventana reciba lo que se arrastre. Necesita `OleInitialize`.
pub fn register(hwnd: HWND) -> Result<()> {
    let target: IDropTarget = Target { hwnd, files: Cell::new(false) }.into();
    unsafe { RegisterDragDrop(hwnd, &target) }
}

/// Las rutas que trae un arrastre, 12 como mucho.
pub fn paths(drop: HDROP) -> Vec<String> {
    unsafe {
        let one = |i| {
            let mut name = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
            let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
            String::from_utf16_lossy(&name[..n])
        };
        (0..DragQueryFileW(drop, u32::MAX, None).min(12)).map(one).filter(|p| !p.is_empty()).collect()
    }
}

#[implement(IDropTarget)]
struct Target {
    hwnd: HWND,
    /// Lo que se arrastra ahora son archivos, y no texto o una imagen.
    files: Cell<bool>,
}

impl Target {
    fn over(&self, at: &POINTL, effect: *mut DROPEFFECT) {
        // Nunca «mover»: la app de origen borraría sus archivos.
        let allowed = unsafe { *effect };
        let ours = [DROPEFFECT_LINK, DROPEFFECT_COPY].into_iter().find(|e| allowed.0 & e.0 != 0);
        unsafe { *effect = ours.filter(|_| self.files.get()).unwrap_or(DROPEFFECT_NONE) };
        if self.files.get() {
            let mut p = POINT { x: at.x, y: at.y };
            let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
            push(self.hwnd, Event::DragOver(p.x, p.y));
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.files.set(data.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&FILES) }.is_ok()));
        self.over(at, effect);
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.over(at, effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if self.files.replace(false) {
            push(self.hwnd, Event::Leave);
        }
        Ok(())
    }

    fn Drop(&self, data: Ref<IDataObject>, _keys: MODIFIERKEYS_FLAGS, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.over(at, effect);
        if self.files.replace(false) {
            if let Some(mut medium) = data.as_ref().and_then(|d| unsafe { d.GetData(&FILES) }.ok()) {
                // SAFETY: se pidió CF_HDROP en memoria global, así que `hGlobal` es el campo válido.
                for path in paths(HDROP(unsafe { medium.u.hGlobal }.0)) {
                    push(self.hwnd, Event::Pin(path));
                }
                unsafe { ReleaseStgMedium(&mut medium) };
            }
            push(self.hwnd, Event::Leave);
        }
        Ok(())
    }
}
