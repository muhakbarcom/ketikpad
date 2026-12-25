//! Reads and writes picture files with the codecs that come with Windows.

use std::{io, path::Path};
use windows::{
    core::*,
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::{Gdi::*, Imaging::*},
        System::Com::{StructuredStorage::*, *},
        UI::Shell::SHCreateMemStream,
    },
};

fn factory() -> Result<IWICImagingFactory> {
    unsafe {
        // Harmless when this thread has done so already.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
    }
}

fn open(f: &IWICImagingFactory, path: &Path) -> Result<(IWICBitmapFrameDecode, WICBitmapTransformOptions)> {
    unsafe {
        let name = HSTRING::from(path);
        let decoder = f.CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let turn = turned(&frame).unwrap_or(WICBitmapTransformRotate0);
        Ok((frame, turn))
    }
}

/// Phones store photos lying on their side, with a note on how to hold them.
fn turned(frame: &IWICBitmapFrameDecode) -> Option<WICBitmapTransformOptions> {
    let mut value = PROPVARIANT::default();
    unsafe {
        let reader = frame.GetMetadataQueryReader().ok()?;
        reader.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value).ok()?;
    }
    let (flip, turn) = match u16::try_from(&value).ok()? {
        2 => (true, WICBitmapTransformRotate0),
        3 => (false, WICBitmapTransformRotate180),
        4 => (true, WICBitmapTransformRotate180),
        5 => (true, WICBitmapTransformRotate270),
        6 => (false, WICBitmapTransformRotate90),
        7 => (true, WICBitmapTransformRotate90),
        8 => (false, WICBitmapTransformRotate270),
        _ => return None,
    };
    Some(if flip { WICBitmapTransformOptions(turn.0 | WICBitmapTransformFlipHorizontal.0) } else { turn })
}

fn on_its_side(turn: WICBitmapTransformOptions) -> bool {
    turn.0 & WICBitmapTransformRotate90.0 != 0
}

/// Width and height in pixels, or `None` when Windows cannot read the file as a picture.
pub fn size(path: &Path) -> Option<(u32, u32)> {
    let (frame, turn) = open(&factory().ok()?, path).ok()?;
    let (mut w, mut h) = (0, 0);
    unsafe { frame.GetSize(&mut w, &mut h) }.ok()?;
    let size = if on_its_side(turn) { (h, w) } else { (w, h) };
    (w > 0 && h > 0).then_some(size)
}

/// Decodes a picture at exactly this size.
pub fn load(path: &Path, w: u32, h: u32) -> Result<IWICBitmapSource> {
    unsafe {
        let f = factory()?;
        let (frame, turn) = open(&f, path)?;
        let (sw, sh) = if on_its_side(turn) { (h, w) } else { (w, h) };
        // Colours first: scaling the entries of a palette would make no sense.
        let colours = f.CreateFormatConverter()?;
        let format = &GUID_WICPixelFormat32bppPBGRA;
        colours.Initialize(&frame, format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let scaler = f.CreateBitmapScaler()?;
        scaler.Initialize(&colours, sw.max(1), sh.max(1), WICBitmapInterpolationModeFant)?;
        if turn == WICBitmapTransformRotate0 {
            return scaler.cast();
        }
        // Turning reads pixels in any order, which is slow unless they are all in memory.
        let small = f.CreateBitmapFromSource(&scaler, WICBitmapCacheOnLoad)?;
        let turner = f.CreateBitmapFlipRotator()?;
        turner.Initialize(&small, turn)?;
        turner.cast()
    }
}

/// Turns a bitmap from the clipboard into a PNG file.
pub fn to_png(bitmap: HBITMAP) -> Result<Vec<u8>> {
    unsafe {
        let f = factory()?;
        // The fourth channel of clipboard bitmaps is usually rubbish.
        let source = f.CreateBitmapFromHBITMAP(bitmap, HPALETTE::default(), WICBitmapIgnoreAlpha)?;
        let (mut w, mut h) = (0, 0);
        source.GetSize(&mut w, &mut h)?;
        let stream = SHCreateMemStream(None).ok_or_else(Error::from_thread)?;
        let encoder = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(Error::empty)?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        frame.WriteSource(&source, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut len = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut len))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0; len as usize];
        stream.Read(out.as_mut_ptr().cast(), len as u32, None).ok()?;
        Ok(out)
    }
}

/// The usual ending for a file with this content, for the kinds we show.
pub fn ending(path: &Path) -> io::Result<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let end = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if crate::model::is_picture_file(&format!("x.{end}")) && size(path).is_some() {
        return Ok(end);
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, format!("{name} is not a picture SlashPad can show")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bitmap_becomes_a_png_file() {
        let pixels = [[10u8, 20, 200, 0]; 6];
        let png = unsafe {
            let bitmap = CreateBitmap(3, 2, 1, 32, Some(pixels.as_ptr().cast()));
            let png = to_png(bitmap).unwrap();
            let _ = DeleteObject(bitmap.into());
            png
        };
        let path = std::env::temp_dir().join(format!("slash-pad-bitmap-{}.png", std::process::id()));
        std::fs::write(&path, &png).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        assert_eq!(size(&path), Some((3, 2)));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn photos_are_shown_the_right_way_up() {
        let path = std::env::temp_dir().join(format!("slash-pad-turned-{}.jpg", std::process::id()));
        std::fs::write(&path, include_bytes!("turned.jpg")).unwrap();
        assert_eq!(size(&path), Some((8, 16)));
        let (mut w, mut h) = (0, 0);
        unsafe { load(&path, 4, 8).unwrap().GetSize(&mut w, &mut h).unwrap() };
        assert_eq!((w, h, ending(&path).unwrap().as_str()), (4, 8, "jpg"));
        std::fs::write(&path, "not a picture").unwrap();
        assert!(size(&path).is_none() && ending(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
