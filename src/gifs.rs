//! GIF animado: fotogramas ya compuestos, recortados y reducidos al tamaño del botón.

/// BGRA con alfa premultiplicado.
#[derive(Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct Frame {
    pub picture: Picture,
    pub millis: u32,
}

/// Un GIF enorme no debe comerse la memoria.
const MAX_FRAMES: usize = 400;
const MAX_SIDE: u32 = 4096;

pub fn decode(data: &[u8], width: u32, height: u32) -> Option<Vec<Frame>> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut reader = options.read_info(data).ok()?;
    let (w, h) = (reader.width() as u32, reader.height() as u32);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let mut canvas = vec![0u8; (w * h * 4) as usize];
    let mut out = Vec::new();
    // Un final dañado no estropea lo que ya se leyó.
    while let Ok(Some(f)) = reader.read_next_frame() {
        let before = (f.dispose == gif::DisposalMethod::Previous).then(|| canvas.clone());
        let (left, top, fw, fh) = (f.left as u32, f.top as u32, f.width as u32, f.height as u32);
        for y in 0..fh.min(h.saturating_sub(top)) {
            for x in 0..fw.min(w.saturating_sub(left)) {
                let from = ((y * fw + x) * 4) as usize;
                let Some(&[r, g, b, a]) = f.buffer.get(from..from + 4).and_then(|p| p.first_chunk::<4>()) else { continue };
                if a > 0 {
                    let to = (((y + top) * w + x + left) * 4) as usize;
                    canvas[to..to + 4].copy_from_slice(&[b, g, r, 255]);
                }
            }
        }
        // Los navegadores tratan 0 y 10 ms como 100 ms.
        let millis = if f.delay <= 1 { 100 } else { f.delay as u32 * 10 };
        out.push(Frame { picture: cover(&canvas, w, h, width, height), millis });
        match f.dispose {
            gif::DisposalMethod::Background => {
                for y in top.min(h)..(top + fh).min(h) {
                    let (a, b) = (((y * w + left.min(w)) * 4) as usize, ((y * w + (left + fw).min(w)) * 4) as usize);
                    canvas[a..b].fill(0);
                }
            }
            gif::DisposalMethod::Previous => canvas = before.unwrap_or(canvas),
            _ => {}
        }
        if out.len() == MAX_FRAMES {
            break;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Llena `width` x `height` sin deformar, recortando lo que sobra por el centro. Promedia, para que no parpadee.
pub fn cover(src: &[u8], w: u32, h: u32, width: u32, height: u32) -> Picture {
    let (width, height) = (width.max(1), height.max(1));
    let scale = (w as f32 / width as f32).min(h as f32 / height as f32);
    let (x0, y0) = ((w as f32 - width as f32 * scale) / 2.0, (h as f32 - height as f32 * scale) / 2.0);
    let span = |start: f32, i: u32, max: u32| {
        let a = ((start + i as f32 * scale) as u32).min(max - 1);
        let b = ((start + (i + 1) as f32 * scale).ceil() as u32).clamp(a + 1, max);
        // Con muchas muestras basta con repartir unas pocas.
        (a, b, ((b - a) / 4).max(1) as usize)
    };
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let (ya, yb, ys) = span(y0, y, h);
        for x in 0..width {
            let (xa, xb, xs) = span(x0, x, w);
            let (mut sum, mut n) = ([0u32; 4], 0);
            for sy in (ya..yb).step_by(ys) {
                for sx in (xa..xb).step_by(xs) {
                    let p = ((sy * w + sx) * 4) as usize;
                    (0..4).for_each(|c| sum[c] += src[p + c] as u32);
                    n += 1;
                }
            }
            pixels.extend(sum.map(|s| (s / n) as u8));
        }
    }
    Picture { width, height, pixels }
}

/// El color que da carácter a una portada: la media, con más peso para lo más vivo.
pub fn vivid(p: &Picture) -> (f32, f32, f32) {
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for px in p.pixels.chunks_exact(4).step_by(7) {
        let c = [px[2], px[1], px[0]].map(|v| v as f32 / 255.0);
        let (hi, lo) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
        let w = 0.02 + (hi - lo) * hi;
        (0..3).for_each(|i| sum[i] += c[i] * w);
        weight += w;
    }
    let [r, g, b] = sum.map(|s| s / weight.max(0.001));
    (r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(dispose: gif::DisposalMethod) -> Vec<u8> {
        let mut data = Vec::new();
        let mut e = gif::Encoder::new(&mut data, 4, 2, &[255, 0, 0, 0, 0, 255]).unwrap();
        e.write_frame(&gif::Frame { width: 4, height: 2, buffer: vec![0u8; 8].into(), delay: 5, dispose: gif::DisposalMethod::Keep, ..Default::default() }).unwrap();
        for _ in 0..2 {
            let f = gif::Frame { left: 0, top: 0, width: 2, height: 2, buffer: vec![1u8, 1, 1, 1].into(), delay: 0, dispose, ..Default::default() };
            e.write_frame(&f).unwrap();
        }
        drop(e);
        data
    }

    #[test]
    fn frames_are_composed_over_the_previous_ones() {
        let f = decode(&make(gif::DisposalMethod::Keep), 4, 2).unwrap();
        assert_eq!(f.len(), 3);
        assert_eq!((f[0].millis, f[1].millis), (50, 100));
        assert_eq!(f[1].picture.pixels[..4], [255, 0, 0, 255], "azul a la izquierda, en BGRA");
        assert_eq!(f[1].picture.pixels[12..16], [0, 0, 255, 255], "el rojo anterior sigue a la derecha");
    }

    #[test]
    fn damaged_files_do_not_panic() {
        let good = make(gif::DisposalMethod::Background);
        for cut in 0..good.len() {
            let _ = decode(&good[..cut], 4, 2);
        }
        assert!(decode(b"no es un gif", 4, 4).is_none());
    }

    #[test]
    fn it_fills_the_button_without_stretching() {
        let p = cover(&vec![255; 10 * 100 * 4], 10, 100, 40, 40);
        assert_eq!((p.width, p.height, p.pixels.len()), (40, 40, 6400));
        cover(&[1, 2, 3, 4], 1, 1, 200, 40);
    }
}
