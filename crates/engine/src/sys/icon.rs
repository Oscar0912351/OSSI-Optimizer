//! App icons for the Startup tab (15): a program's own icon, or a packaged
//! app's logo, as a `data:` URL the list shows next to the name.

use std::sync::{Mutex, OnceLock};

use base64::Engine as _;

#[path = "icon_cache.rs"]
mod icon_cache;
use icon_cache::IconCache;
use windows::core::HSTRING;
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::UI::Shell::SHDefExtractIconW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// Drawn at 24 px; 32 keeps it sharp at 125 % and close at 150 %.
const SIZE: u32 = 32;
/// A logo bigger than this is not a list icon.
const MAX_FILE: u64 = 256 * 1024;
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Reuse icons between refreshes while keeping only a bounded set.
fn cached(key: &str, make: impl FnOnce() -> Option<String>) -> Option<String> {
    static CACHE: OnceLock<Mutex<IconCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(key)) {
        return hit;
    }
    let icon = make();
    if let Ok(mut c) = cache.lock() {
        c.insert(key.to_owned(), icon.clone());
    }
    icon
}

fn data_url(png: &[u8]) -> String {
    format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    )
}

/// The first icon of an executable, `None` when it has none.
pub(crate) fn of_program(path: &str) -> Option<String> {
    cached(path, || {
        extract(path)
            .inspect_err(|reason| log::debug!("autostart: no icon from {path}: {reason}"))
            .ok()
            .flatten()
            .and_then(|(width, height, rgba)| encode(width, height, &rgba))
            .map(|png| data_url(&png))
    })
}

/// A packaged app's logo: a PNG in its folder.
pub(crate) fn of_png_file(path: &str) -> Option<String> {
    cached(path, || {
        let read = std::fs::metadata(path)
            .and_then(|m| {
                if m.len() > MAX_FILE {
                    Err(std::io::Error::other("larger than a list icon"))
                } else {
                    std::fs::read(path)
                }
            })
            .inspect_err(|reason| log::debug!("autostart: no logo from {path}: {reason}"))
            .ok()?;
        read.starts_with(PNG_MAGIC).then(|| data_url(&read))
    })
}

type Pixels = (u32, u32, Vec<u8>);

fn extract(path: &str) -> windows::core::Result<Option<Pixels>> {
    let mut icon = HICON::default();
    // SAFETY: a valid path and one out-pointer for the large icon.
    unsafe { SHDefExtractIconW(&HSTRING::from(path), 0, 0, Some(&mut icon), None, SIZE) }.ok()?;
    if icon.is_invalid() {
        return Ok(None);
    }
    let pixels = pixels(icon);
    // SAFETY: the icon was created by SHDefExtractIconW and is ours.
    if let Err(reason) = unsafe { DestroyIcon(icon) } {
        log::debug!("autostart: an icon could not be released: {reason}");
    }
    pixels
}

fn pixels(icon: HICON) -> windows::core::Result<Option<Pixels>> {
    let mut info = ICONINFO::default();
    // SAFETY: a valid icon and an out-struct.
    unsafe { GetIconInfo(icon, &mut info) }?;
    // A monochrome icon has no colour bitmap; it is shown as the initial.
    let read = (!info.hbmColor.is_invalid()).then(|| {
        let (width, height, color) = bits(info.hbmColor)?;
        let (_, _, mask) = bits(info.hbmMask)?;
        Some((width, height, rgba(&color, &mask)?))
    });
    for bitmap in [info.hbmColor, info.hbmMask] {
        if !bitmap.is_invalid() {
            // SAFETY: GetIconInfo made copies the caller deletes.
            let _ = unsafe { DeleteObject(bitmap.into()) };
        }
    }
    Ok(read.flatten())
}

/// A bitmap as top-down BGRA rows.
fn bits(bitmap: HBITMAP) -> Option<Pixels> {
    let mut header = BITMAP::default();
    // SAFETY: the out-struct has the size given.
    let size = unsafe {
        GetObjectW(
            bitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&raw mut header).cast()),
        )
    };
    let (width, height) = (
        u32::try_from(header.bmWidth).ok()?,
        u32::try_from(header.bmHeight).ok()?,
    );
    if size == 0 || width == 0 || height == 0 || width > 256 || height > 256 {
        return None;
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: header.bmWidth,
            biHeight: -header.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buffer = vec![0u8; (width * height * 4) as usize];
    // SAFETY: the screen DC is released below; the buffer holds `height`
    // rows of 32-bit pixels as the header asks for.
    let lines = unsafe {
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            height,
            Some(buffer.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        lines
    };
    (lines == height as i32).then_some((width, height, buffer))
}

/// BGRA plus the AND mask to RGBA. Icons without alpha (older ones) take
/// it from the mask, where white is transparent. `None` when nothing shows.
fn rgba(color: &[u8], mask: &[u8]) -> Option<Vec<u8>> {
    if color.len() != mask.len() {
        return None;
    }
    let (color, mask) = (color.as_chunks::<4>().0, mask.as_chunks::<4>().0);
    let has_alpha = color.iter().any(|p| p[3] != 0);
    let out: Vec<u8> = color
        .iter()
        .zip(mask)
        .flat_map(|(c, m)| {
            let alpha = if has_alpha {
                c[3]
            } else if m[0] == 0 {
                255
            } else {
                0
            };
            [c[2], c[1], c[0], alpha]
        })
        .collect();
    out.as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] != 0)
        .then_some(out)
}

fn encode(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_without_alpha_take_it_from_the_mask() {
        let color = [10, 20, 30, 0, 40, 50, 60, 0];
        let mask = [0, 0, 0, 0, 255, 255, 255, 0];
        assert_eq!(
            rgba(&color, &mask),
            Some(vec![30, 20, 10, 255, 60, 50, 40, 0])
        );
        assert_eq!(rgba(&[1, 2, 3, 0], &[255, 255, 255, 0]), None);
        let png = encode(1, 1, &[1, 2, 3, 255]).unwrap();
        assert!(png.starts_with(PNG_MAGIC));
    }
}
