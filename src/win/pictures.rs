//! Imágenes de archivo o de memoria, con el decodificador de Windows (PNG, JPG, WebP…). Los GIF se animan.

use std::path::Path;

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::Result;

use crate::gifs::{self, Frame, Picture};

pub fn decode(bytes: &[u8], width: u32, height: u32) -> Option<Picture> {
    if bytes.is_empty() {
        return None;
    }
    let read = || -> Result<Picture> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stream = wic.CreateStream()?;
            stream.InitializeFromMemory(bytes)?;
            let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
            let c = wic.CreateFormatConverter()?;
            c.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let (mut w, mut h) = (0, 0);
            c.GetSize(&mut w, &mut h)?;
            if w == 0 || h == 0 || w as u64 * h as u64 > 64 << 20 {
                return Err(windows::Win32::Foundation::E_FAIL.into());
            }
            let mut pixels = vec![0u8; w as usize * h as usize * 4];
            c.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
            Ok(gifs::cover(&pixels, w, h, width, height))
        }
    };
    read().ok()
}

/// Una imagen fija es un único fotograma.
pub fn load(path: &Path, width: u32, height: u32) -> Option<Vec<Frame>> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.starts_with(b"GIF8") {
        return gifs::decode(&bytes, width, height);
    }
    Some(vec![Frame { picture: decode(&bytes, width, height)?, millis: 0 }])
}
