// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! PDF pages for the preview pane and Quick Look, rendered by Windows itself (`Windows.Data.Pdf`,
//! built into Windows 10 and 11). No third-party PDF library: the page is rendered to PNG in an
//! in-memory stream and decoded with the `image` crate. Background threads only.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use arke_core::thumbs::Thumbnail;
use windows::Data::Pdf::{PdfDocument, PdfPage, PdfPageRenderOptions};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HSTRING;

use crate::types::PdfRender;

use crate::error::PlatformError;

/// Largest side rendered, whatever the caller asks for (a 4K Quick Look at 200 % stays sane).
const MAX_SIDE: u32 = 4096;

/// Pixel size that fits a `page_w` × `page_h` page (any unit) inside `max`, keeping its aspect
/// ratio. Never 0, never past [`MAX_SIDE`].
pub(crate) fn fit_page(page_w: f32, page_h: f32, max: (u32, u32)) -> (u32, u32) {
    let (mw, mh) = (
        max.0.clamp(1, MAX_SIDE) as f32,
        max.1.clamp(1, MAX_SIDE) as f32,
    );
    let (pw, ph) = (page_w.max(1.), page_h.max(1.));
    let scale = (mw / pw).min(mh / ph);
    let side = |v: f32| ((v * scale).round() as u32).clamp(1, MAX_SIDE);
    (side(pw), side(ph))
}

/// How many times larger than asked Windows renders pages here (the bits of an `f32`), as last
/// measured. On a scaled display it enlarges them (1.4 times was seen at 150 %), by an amount it
/// says nowhere.
static ENLARGED: AtomicU32 = AtomicU32::new(1f32.to_bits());

/// What to ask for to get `want` pixels from a renderer that enlarges by `scale`.
fn ask_for(want: (u32, u32), scale: f32) -> (u32, u32) {
    let side = |v: u32| ((v as f32 / scale).round() as u32).max(1);
    (side(want.0), side(want.1))
}

/// How much the renderer enlarged `asked` to `got`, when that isn't the `scale` it was asked with
/// in mind. Never below 1: a page that came out smaller isn't asked for larger than wanted.
fn other_scale(asked: (u32, u32), got: (u32, u32), scale: f32) -> Option<f32> {
    // The longer side tells it best.
    let (asked, got) = if asked.0 >= asked.1 {
        (asked.0 as f32, got.0 as f32)
    } else {
        (asked.1 as f32, got.1 as f32)
    };
    let found = (got / asked).max(1.);
    ((got - asked * scale).abs() > 1. && (found - scale).abs() > f32::EPSILON).then_some(found)
}

/// Renders one page. Opens the file through the Storage API, so it must be local content (the
/// caller skips cloud placeholders).
pub fn render_page(path: &Path, page: u32, max: (u32, u32)) -> Result<PdfRender, PlatformError> {
    // SAFETY: this background thread's own COM init; CoUninitialize only on success.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let result = render(path, page, max);
    if com.is_ok() {
        // SAFETY: pairs with the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    result
}

fn render(path: &Path, page: u32, max: (u32, u32)) -> Result<PdfRender, PlatformError> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
    let document = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    let pages = document.PageCount()?;
    if pages == 0 {
        return Err(PlatformError::Unsupported);
    }
    let pdf_page = document.GetPage(page.min(pages - 1))?;
    // Size in device-independent pixels, already rotated
    let size = pdf_page.Size()?;
    let want = fit_page(size.Width, size.Height, max);
    let scale = f32::from_bits(ENLARGED.load(Ordering::Relaxed));
    let asked = ask_for(want, scale);
    let mut image = render_at(&pdf_page, asked)?;
    if let Some(found) = other_scale(asked, image.dimensions(), scale) {
        // The first page, or the display's scale changed: once more at the right size, which the
        // pages after it get at once.
        log::debug!("Windows renders PDF pages {found} times as large as asked");
        ENLARGED.store(found.to_bits(), Ordering::Relaxed);
        image = render_at(&pdf_page, ask_for(want, found))?;
    }
    let _ = pdf_page.Close();
    Ok(PdfRender {
        pages,
        image: Thumbnail {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        },
    })
}

/// `page` as Windows renders it when asked for `width` × `height` pixels.
fn render_at(
    page: &PdfPage,
    (width, height): (u32, u32),
) -> Result<image::RgbaImage, PlatformError> {
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(width)?;
    options.SetDestinationHeight(height)?;
    let stream = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)?
        .join()?;
    let len = u32::try_from(stream.Size()?).map_err(|_too_big| PlatformError::Unsupported)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let loaded = reader.LoadAsync(len)?.join()?;
    let mut png = vec![0; loaded as usize];
    reader.ReadBytes(&mut png)?;
    Ok(arke_core::thumbs::load_image(&png, image::ImageFormat::Png)
        .map_err(|e| PlatformError::Io(std::io::Error::other(e)))?
        .into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_fit_the_box() {
        // A4 portrait into a wide box: height-bound.
        assert_eq!(fit_page(595., 842., (1000, 500)), (353, 500));
        // Landscape into a tall box: width-bound.
        assert_eq!(fit_page(842., 595., (400, 1000)), (400, 283));
        // Degenerate input still gives a drawable size, capped at the max side.
        assert_eq!(fit_page(0., 0., (0, 0)), (1, 1));
        assert_eq!(fit_page(10., 20., (100_000, 100_000)), (2048, MAX_SIDE));
    }

    /// Each row is what a renderer that enlarges by `real` gives: the scale is found once, then
    /// kept until the display's changes, and pages come out as large as wanted.
    #[test]
    fn a_renderer_that_enlarges_is_asked_for_less() {
        let give = |asked: (u32, u32), real: f32| {
            let side = |v: u32| (v as f32 * real).round() as u32;
            (side(asked.0), side(asked.1))
        };
        let mut scale = 1.;
        for (want, real, measures) in [
            ((400, 200), 1., false),
            ((400, 200), 1.4, true),
            ((353, 1001), 1.4, false),
            ((2048, 4096), 1.8, true),
            ((400, 200), 1., true),
            ((399, 200), 1., false),
        ] {
            let mut asked = ask_for(want, scale);
            let found = other_scale(asked, give(asked, real), scale);
            assert_eq!(found.is_some(), measures, "{want:?} at {real}");
            if let Some(found) = found {
                scale = found;
                asked = ask_for(want, scale);
            }
            let got = give(asked, real);
            assert!(
                got.0.abs_diff(want.0) <= 1 && got.1.abs_diff(want.1) <= 1,
                "{got:?} for {want:?} at {real}"
            );
        }
        // One that came out smaller isn't asked for again.
        assert_eq!(other_scale((400, 200), (300, 150), 1.), None);
    }

    /// A minimal two-page PDF with a correct cross-reference table.
    fn tiny_pdf() -> Vec<u8> {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 200] >>",
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (ix, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", ix + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// The real Windows renderer, on a file in the temp folder.
    #[test]
    fn renders_pages_with_windows() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let dir = tmp_dir.path().to_path_buf();
        let path = dir.join("two pages.pdf");
        std::fs::write(&path, tiny_pdf()).unwrap();
        let first = render_page(&path, 0, (400, 400)).unwrap();
        assert_eq!(first.pages, 2);
        assert_eq!((first.image.width, first.image.height), (400, 200));
        assert_eq!(first.image.rgba.len(), 400 * 200 * 4);
        // Blank page: white
        assert_eq!(&first.image.rgba[..4], &[255, 255, 255, 255]);
        let second = render_page(&path, 1, (400, 400)).unwrap();
        assert_eq!((second.image.width, second.image.height), (200, 400));
        // Past the end: the last page
        let past = render_page(&path, 9, (400, 400)).unwrap();
        assert_eq!((past.image.width, past.image.height), (200, 400));
        // Not a PDF: an error, not a panic
        std::fs::write(dir.join("bad.pdf"), b"not a pdf").unwrap();
        assert!(render_page(&dir.join("bad.pdf"), 0, (100, 100)).is_err());
    }
}
