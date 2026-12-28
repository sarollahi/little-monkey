//! A picture of what a web page shows, small enough for a model.
//!
//! Each system's web view draws the picture itself, so it is what the user sees:
//! the part of the page that is in view, without other windows over it. No
//! permission to record the screen is needed.

use std::io::Cursor;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use tauri::{Runtime, Webview};

/// Models scale larger pictures down themselves, and charge for the pixels.
const LONGEST_SIDE: u32 = 1280;
/// The picture goes along with every later request of the turn.
const MAX_BYTES: usize = 1_500_000;
const TIMEOUT: Duration = Duration::from_secs(8);
const NOT_IN_VIEW: &str = "There is no picture, because the page is not in view. A dialog of the app may cover the browser panel.";
/// The app makes a page tiny while something of its own is in the same place.
const LEAST_SIDE: u32 = 32;

/// Eight bits each of red, green and blue, row by row.
struct Pixels {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

type Answer = Sender<Result<Pixels, String>>;

/// The page as a PNG file. Blocks until the web view has drawn it, so not for the
/// main thread.
pub(crate) fn take<R: Runtime>(webview: &Webview<R>) -> Result<Vec<u8>, String> {
    let (sender, receiver) = mpsc::channel();
    capture(webview, sender).map_err(|error| error.to_string())?;
    let pixels = receiver
        .recv_timeout(TIMEOUT)
        .map_err(|_| NOT_IN_VIEW.to_string())??;
    require_in_view(&pixels)?;
    encode_small(&pixels)
}

fn require_in_view(pixels: &Pixels) -> Result<(), String> {
    if pixels.width.min(pixels.height) < LEAST_SIDE {
        return Err(NOT_IN_VIEW.to_string());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn capture<R: Runtime>(webview: &Webview<R>, answer: Answer) -> tauri::Result<()> {
    use webkit2gtk::{gio::Cancellable, SnapshotOptions, SnapshotRegion, WebViewExt};

    webview.with_webview(move |platform| {
        platform.inner().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&Cancellable>,
            move |surface| {
                let _ = answer.send(match surface {
                    Ok(surface) => pixels_of(surface),
                    Err(_) => Err(NOT_IN_VIEW.to_string()),
                });
            },
        );
    })
}

#[cfg(target_os = "linux")]
fn pixels_of(surface: gtk::cairo::Surface) -> Result<Pixels, String> {
    use gtk::cairo::{Format, ImageSurface};

    let unusable = || "The picture could not be read".to_string();
    let image = ImageSurface::try_from(surface).map_err(|_| unusable())?;
    if !matches!(image.format(), Format::ARgb32 | Format::Rgb24) {
        return Err(unusable());
    }
    let opaque = image.format() == Format::Rgb24;
    let (width, height) = (
        image.width().max(0) as usize,
        image.height().max(0) as usize,
    );
    let stride = image.stride().max(0) as usize;
    let mut rgb = Vec::with_capacity(width * height * 3);
    image
        .with_data(|data| {
            for row in data.chunks(stride.max(1)).take(height) {
                for pixel in row.chunks_exact(4).take(width) {
                    let [alpha, red, green, blue] =
                        u32::from_ne_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]).to_be_bytes();
                    // The colours are already multiplied with the alpha, and what
                    // a page leaves open is white.
                    let white = if opaque { 0 } else { 255 - alpha };
                    rgb.extend([red, green, blue].map(|part| part.saturating_add(white)));
                }
            }
        })
        .map_err(|_| unusable())?;
    Ok(Pixels {
        width: width as u32,
        height: height as u32,
        rgb,
    })
}

#[cfg(target_os = "macos")]
fn capture<R: Runtime>(webview: &Webview<R>, answer: Answer) -> tauri::Result<()> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError};
    use objc2_web_kit::WKWebView;

    webview.with_webview(move |platform| {
        let done = block2::RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
            // SAFETY: WebKit hands over an image that lives as long as this call,
            // or null.
            let png = unsafe { image.as_ref() }
                .and_then(|image| image.TIFFRepresentation())
                .and_then(|tiff| NSBitmapImageRep::imageRepWithData(&tiff))
                // SAFETY: there are no properties whose types could be wrong.
                .and_then(|bitmap| unsafe {
                    bitmap.representationUsingType_properties(
                        NSBitmapImageFileType::PNG,
                        &NSDictionary::new(),
                    )
                });
            let _ = answer.send(match png {
                Some(png) => decode(&png.to_vec()),
                None => Err(NOT_IN_VIEW.to_string()),
            });
        });
        // SAFETY: Tauri runs this on the main thread, with a pointer to the live
        // web view.
        unsafe {
            let view: &WKWebView = &*platform.inner().cast();
            view.takeSnapshotWithConfiguration_completionHandler(None, &done);
        }
    })
}

#[cfg(windows)]
fn capture<R: Runtime>(webview: &Webview<R>, answer: Answer) -> tauri::Result<()> {
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;

    webview.with_webview(move |platform| {
        let failed = answer.clone();
        // SAFETY: Tauri runs this on the thread of the web view. The stream is
        // released with its last user.
        let started = unsafe {
            CreateStreamOnHGlobal(HGLOBAL::default(), true).and_then(|stream| {
                let filled = stream.clone();
                platform.controller().CoreWebView2()?.CapturePreview(
                    COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                    &stream,
                    &CapturePreviewCompletedHandler::create(Box::new(move |result| {
                        let _ = answer.send(match result {
                            Ok(()) => read_all(&filled).and_then(|png| decode(&png)),
                            Err(_) => Err(NOT_IN_VIEW.to_string()),
                        });
                        Ok(())
                    })),
                )
            })
        };
        if started.is_err() {
            let _ = failed.send(Err(NOT_IN_VIEW.to_string()));
        }
    })
}

#[cfg(windows)]
fn read_all(stream: &windows::Win32::System::Com::IStream) -> Result<Vec<u8>, String> {
    use windows::Win32::System::Com::STREAM_SEEK_SET;

    let mut all = Vec::new();
    let mut part = vec![0u8; 64 * 1024];
    // SAFETY: the pointers are to `part` and `read`, which outlive the calls, and
    // the length is that of `part`.
    unsafe {
        stream
            .Seek(0, STREAM_SEEK_SET, None)
            .map_err(|error| error.to_string())?;
        loop {
            let mut read = 0u32;
            stream
                .Read(part.as_mut_ptr().cast(), part.len() as u32, Some(&mut read))
                .ok()
                .map_err(|error| error.to_string())?;
            if read == 0 {
                return Ok(all);
            }
            all.extend_from_slice(&part[..read as usize]);
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn capture<R: Runtime>(_webview: &Webview<R>, answer: Answer) -> tauri::Result<()> {
    let _ = answer.send(Err(NOT_IN_VIEW.to_string()));
    Ok(())
}

#[cfg(any(target_os = "macos", windows, test))]
fn decode(bytes: &[u8]) -> Result<Pixels, String> {
    let unusable = |error: png::DecodingError| format!("The picture could not be read: {error}");
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(unusable)?;
    let size = reader
        .output_buffer_size()
        .ok_or("The picture is too large")?;
    let mut data = vec![0; size];
    let info = reader.next_frame(&mut data).map_err(unusable)?;
    data.truncate(info.buffer_size());
    let white = |part: u8, alpha: u8| {
        ((u32::from(part) * u32::from(alpha) + 255 * (255 - u32::from(alpha))) / 255) as u8
    };
    let rgb = match info.color_type {
        png::ColorType::Rgb => data,
        png::ColorType::Rgba => data
            .chunks_exact(4)
            .flat_map(|pixel| [0, 1, 2].map(|part| white(pixel[part], pixel[3])))
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|gray| [*gray; 3]).collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .flat_map(|pixel| [white(pixel[0], pixel[1]); 3])
            .collect(),
        png::ColorType::Indexed => return Err("The picture could not be read".to_string()),
    };
    Ok(Pixels {
        width: info.width,
        height: info.height,
        rgb,
    })
}

fn encode_small(pixels: &Pixels) -> Result<Vec<u8>, String> {
    let mut longest = LONGEST_SIDE;
    loop {
        let png = encode(&scaled(pixels, longest))?;
        // A page full of photos compresses badly.
        if png.len() <= MAX_BYTES || longest <= 400 {
            return Ok(png);
        }
        longest = longest * 3 / 4;
    }
}

fn encode(pixels: &Pixels) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(Cursor::new(&mut bytes), pixels.width, pixels.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&pixels.rgb))
        .map_err(|error| format!("The picture could not be made: {error}"))?;
    Ok(bytes)
}

/// `pixels` with neither side longer than `longest`. Every new pixel is the mean
/// of the area it stands for, so thin lines and small text stay visible.
fn scaled(pixels: &Pixels, longest: u32) -> Pixels {
    let factor = f64::from(pixels.width.max(pixels.height)) / f64::from(longest);
    let shrunk = |side: u32| {
        if factor <= 1.0 {
            side
        } else {
            ((f64::from(side) / factor).round() as u32).max(1)
        }
    };
    let (width, height) = (shrunk(pixels.width), shrunk(pixels.height));
    let columns = shares(pixels.width as usize, width as usize);
    let rows = shares(pixels.height as usize, height as usize);
    let stride = pixels.width as usize * 3;
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for row in &rows {
        // One old row's worth of means first, then the columns of that.
        let mut line = vec![0f32; stride];
        for (y, share) in row {
            for (sum, part) in line.iter_mut().zip(&pixels.rgb[y * stride..]) {
                *sum += f32::from(*part) * share;
            }
        }
        for column in &columns {
            for part in 0..3 {
                let mean: f32 = column
                    .iter()
                    .map(|(x, share)| line[x * 3 + part] * share)
                    .sum();
                rgb.push(mean.round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    Pixels { width, height, rgb }
}

/// For each of `new` places, the `old` places that it covers and how much each
/// counts. The shares of one place add up to 1.
fn shares(old: usize, new: usize) -> Vec<Vec<(usize, f32)>> {
    let factor = old as f64 / new as f64;
    (0..new)
        .map(|place| {
            let (from, to) = (place as f64 * factor, (place + 1) as f64 * factor);
            (from as usize..(to.ceil() as usize).min(old))
                .map(|at| {
                    let covered = to.min((at + 1) as f64) - from.max(at as f64);
                    (at, (covered / factor) as f32)
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 3]) -> Pixels {
        Pixels {
            width,
            height,
            rgb: (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .flat_map(|(x, y)| color(x, y))
                .collect(),
        }
    }

    #[test]
    fn a_small_picture_stays_as_it_is() {
        let picture = pixels(7, 5, |x, y| [x as u8 * 30, y as u8 * 50, 200]);
        let back = decode(&encode_small(&picture).unwrap()).unwrap();
        assert_eq!((back.width, back.height), (7, 5));
        assert_eq!(back.rgb, picture.rgb);
    }

    #[test]
    fn a_large_picture_shrinks_to_the_mean_of_its_parts() {
        // One black line in four white ones, which picking single pixels loses.
        let picture = pixels(4 * LONGEST_SIDE, 40, |x, _| {
            [if x % 4 == 2 { 0 } else { 240 }; 3]
        });
        let back = decode(&encode_small(&picture).unwrap()).unwrap();
        assert_eq!((back.width, back.height), (LONGEST_SIDE, 10));
        assert!(
            back.rgb.iter().all(|part| *part == 180),
            "{:?}",
            &back.rgb[..9]
        );

        let odd = scaled(&pixels(1000, 1501, |_, _| [90, 10, 255]), 640);
        assert_eq!((odd.width, odd.height), (426, 640));
        assert!(odd.rgb.chunks(3).all(|pixel| pixel == [90, 10, 255]));
    }

    #[test]
    fn a_picture_that_compresses_badly_gets_smaller() {
        let noise = pixels(1280, 1280, |x, y| {
            let mix = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(1_597_334_677))
                .wrapping_mul(1_103_515_245);
            [(mix >> 8) as u8, (mix >> 16) as u8, (mix >> 24) as u8]
        });
        let png = encode_small(&noise).unwrap();
        assert!(png.len() <= MAX_BYTES, "{}", png.len());
    }

    #[test]
    fn a_page_that_is_not_in_view_has_no_picture() {
        for (width, height) in [(0, 0), (1, 1), (900, 1)] {
            let hidden = pixels(width, height, |_, _| [0; 3]);
            assert_eq!(require_in_view(&hidden).unwrap_err(), NOT_IN_VIEW);
        }
        assert!(require_in_view(&pixels(320, 480, |_, _| [0; 3])).is_ok());
    }
}
