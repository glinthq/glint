//! Images the `image` crate GPUI decodes with cannot read: AVIF, HEIC/HEIF,
//! JPEG XL, JPEG 2000, Photoshop, ICNS and camera RAW. macOS decodes them with
//! ImageIO, the same system decoder Preview and Finder use.

use std::fmt;

/// Extensions only the system decoder handles (lowercase).
const SYSTEM_EXTENSIONS: &[&str] = &[
    "avif", "heic", "heif", "heics", "avci", "jxl", "jp2", "j2k", "jpf", "jpx", "psd", "icns",
    // Camera RAW.
    "dng", "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "raf", "orf", "rw2", "pef",
    "srw", "3fr", "erf", "mrw", "rwl", "iiq",
];

/// Whether files with this extension are images only the system decoder reads.
/// False on platforms without one.
pub fn is_system_image(extension: &str) -> bool {
    cfg!(target_os = "macos") && needs_system_decoder(extension)
}

/// Whether files with this extension are images that take a system decoder, on
/// whatever platform this is. Where there is none ([`is_system_image`] is false)
/// such a file is still an image, one this build cannot show.
pub fn needs_system_decoder(extension: &str) -> bool {
    SYSTEM_EXTENSIONS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(extension))
}

/// A decoded image: straight (not premultiplied) alpha, BGRA byte order,
/// rows packed tightly — the layout GPUI's `RenderImage` expects.
pub struct DecodedImage {
    /// Pixel size of the decoded bitmap (after EXIF orientation, capped by
    /// `max_side`).
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// Full pixel size of the source image, after orientation.
    pub source_width: u32,
    pub source_height: u32,
}

impl fmt::Debug for DecodedImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodedImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("source_width", &self.source_width)
            .field("source_height", &self.source_height)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageError(String);

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImageError {}

/// Decodes the first image in `bytes`, applying its EXIF orientation and
/// scaling it down so neither side exceeds `max_side`. Blocking and possibly
/// slow (a camera RAW takes a fraction of a second): call it off the UI thread.
pub fn decode(bytes: &[u8], max_side: u32) -> Result<DecodedImage, ImageError> {
    #[cfg(target_os = "macos")]
    {
        mac::decode(bytes, max_side.max(1))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (bytes, max_side);
        Err(ImageError(
            "this image format needs the macOS system decoder".into(),
        ))
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;

    use objc2_core_foundation::{
        CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect,
        CGSize,
    };
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGBlendMode, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
        CGImageByteOrderInfo, kCGColorSpaceSRGB,
    };
    use objc2_image_io::{
        CGImageSource, kCGImageSourceCreateThumbnailFromImageAlways,
        kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceShouldCacheImmediately,
        kCGImageSourceThumbnailMaxPixelSize,
    };

    use glint_platform::num::saturate;

    use super::{DecodedImage, ImageError};

    fn error(message: &str) -> ImageError {
        ImageError(message.to_string())
    }

    pub(super) fn decode(bytes: &[u8], max_side: u32) -> Result<DecodedImage, ImageError> {
        let data = CFData::from_bytes(bytes);
        // SAFETY: no options dictionary.
        let source = unsafe { CGImageSource::with_data(&data, None) }
            .ok_or_else(|| error("not an image the system can read"))?;
        // SAFETY: `source` is a valid image source.
        if unsafe { source.count() } == 0 {
            return Err(error("the file contains no image"));
        }
        // SAFETY: `source` is a valid image source with at least one image (checked above).
        let full = unsafe { source.primary_image_index() };
        // SAFETY: `full` is an index the source just gave, so it exists; no options dictionary.
        // Creating the image is lazy, so this only reads the header.
        let raw = unsafe { source.image_at_index(full, None) }
            .ok_or_else(|| error("the image could not be decoded"))?;
        let (raw_width, raw_height) = (CGImage::width(Some(&raw)), CGImage::height(Some(&raw)));
        if raw_width == 0 || raw_height == 0 {
            return Err(error("the image is empty"));
        }
        let longest = raw_width.max(raw_height);
        let target = longest.min(max_side as usize);

        // The thumbnail API applies the EXIF orientation (iPhone photos are
        // stored sideways) and scales in the decoder, which is far cheaper
        // than decoding a 50-megapixel RAW at full size.
        let true_value: &CFType = CFBoolean::new(true);
        let max_pixels = CFNumber::new_isize(saturate::<isize>(target));
        // SAFETY: the extern statics are valid CFStrings provided by ImageIO.
        let keys: [&CFString; 4] = unsafe {
            [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceShouldCacheImmediately,
                kCGImageSourceThumbnailMaxPixelSize,
            ]
        };
        let values: [&CFType; 4] = [true_value, true_value, true_value, &max_pixels];
        let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        // SAFETY: the dictionary holds the documented key and value types.
        let image = unsafe { source.thumbnail_at_index(full, Some(options.as_ref())) }
            .ok_or_else(|| error("the image could not be decoded"))?;

        let (width, height) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
        if width == 0 || height == 0 {
            return Err(error("the image is empty"));
        }
        // The thumbnail is oriented; when orientation turned the image a
        // quarter, the source's own size is reported turned too.
        let turned = (width > height) != (raw_width > raw_height) && raw_width != raw_height;
        let (source_width, source_height) = if turned {
            (raw_height, raw_width)
        } else {
            (raw_width, raw_height)
        };
        let bgra = draw_bgra(&image, width, height)?;
        Ok(DecodedImage {
            width: saturate::<u32>(width),
            height: saturate::<u32>(height),
            bgra,
            source_width: saturate::<u32>(source_width),
            source_height: saturate::<u32>(source_height),
        })
    }

    /// Draws `image` into an sRGB BGRA bitmap and returns it with straight alpha.
    fn draw_bgra(image: &CGImage, width: usize, height: usize) -> Result<Vec<u8>, ImageError> {
        let stride = width * 4;
        let mut pixels = vec![0u8; stride * height];
        // SAFETY: kCGColorSpaceSRGB is a valid CFString provided by CoreGraphics.
        let space: CFRetained<CGColorSpace> =
            CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
                .ok_or_else(|| error("no sRGB color space"))?;
        // 32-bit little-endian with premultiplied alpha first is BGRA in
        // memory, the only 8-bit layout with alpha CoreGraphics draws into.
        let info = CGImageByteOrderInfo::Order32Little.0 | CGImageAlphaInfo::PremultipliedFirst.0;
        // SAFETY: `pixels` holds `stride * height` bytes and outlives the context.
        let context: CFRetained<CGContext> = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast::<c_void>(),
                width,
                height,
                8,
                stride,
                Some(&space),
                info,
            )
        }
        .ok_or_else(|| error("could not allocate the bitmap"))?;
        CGContext::set_blend_mode(Some(&context), CGBlendMode::Copy);
        let rect = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(width as f64, height as f64),
        );
        CGContext::draw_image(Some(&context), rect, Some(image));
        drop(context);
        unpremultiply(&mut pixels);
        Ok(pixels)
    }

    fn unpremultiply(pixels: &mut [u8]) {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            if alpha != 0 && alpha != 255 {
                for channel in &mut pixel[..3] {
                    *channel =
                        ((*channel as u32 * 255 + alpha as u32 / 2) / alpha as u32).min(255) as u8;
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[cfg(test)]
mod tests {
    use glint_platform::num::saturate;

    use super::*;

    /// Converts a PNG with the system tools into each format and decodes it.
    #[test]
    fn decodes_system_formats() {
        use glint_platform::process::Spawn as _;
        use std::process::Command;
        decode(b"definitely not an image", 4096).unwrap_err();
        let dir = glint_platform::temp::run_dir("glint-media-image");
        std::fs::create_dir_all(&dir).unwrap();
        // A 48×32 PNG: opaque red left half, half-transparent blue right half.
        let png = dir.join("source.png");
        std::fs::write(&png, test_png(48, 32)).unwrap();
        for format in ["avif", "heic", "jp2", "psd"] {
            let out = dir.join(format!("image.{format}"));
            let status = Command::new("sips")
                .args(["-s", "format", format])
                .arg(&png)
                .arg("--out")
                .arg(&out)
                .output_alone();
            let Ok(output) = status else { return };
            if !output.status.success() || !out.exists() {
                eprintln!("sips cannot write {format}; skipped");
                continue;
            }
            let bytes = std::fs::read(&out).unwrap();
            let image = decode(&bytes, 4096).unwrap_or_else(|e| panic!("{format}: {e}"));
            assert_eq!((image.width, image.height), (48, 32), "{format}");
            assert_eq!((image.source_width, image.source_height), (48, 32));
            assert_eq!(image.bgra.len(), 48 * 32 * 4);
            // Left half is red: B≈0, R≈255 (lossy formats get some slack).
            let px = &image.bgra[(16 * 48 + 8) * 4..][..4];
            assert!(px[2] > 200 && px[0] < 60, "{format}: red pixel was {px:?}");
            // Downscaling caps the longest side.
            let small = decode(&bytes, 12).unwrap();
            assert_eq!((small.width, small.height), (12, 8), "{format}");
            assert_eq!((small.source_width, small.source_height), (48, 32));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A minimal uncompressed RGBA PNG (stored deflate blocks).
    fn test_png(width: u32, height: u32) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xffff_ffffu32;
            for &byte in bytes {
                crc ^= byte as u32;
                for _ in 0..8 {
                    crc = if crc & 1 != 0 {
                        (crc >> 1) ^ 0xedb8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        fn adler32(bytes: &[u8]) -> u32 {
            let (mut a, mut b) = (1u32, 0u32);
            for &byte in bytes {
                a = (a + byte as u32) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16) | a
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
            out.extend(saturate::<u32>(data.len()).to_be_bytes());
            let start = out.len();
            out.extend(kind);
            out.extend(data);
            let crc = crc32(&out[start..]);
            out.extend(crc.to_be_bytes());
        }
        // Filter byte (none), then the pixels.
        let mut row = vec![0u8];
        for x in 0..width {
            row.extend(if x < width / 2 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 128]
            });
        }
        let raw = row.repeat(height as usize);
        let mut zlib = vec![0x78, 0x01];
        let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
        for (i, block) in blocks.iter().enumerate() {
            zlib.push(u8::from(i + 1 == blocks.len()));
            let len = saturate::<u16>(block.len());
            zlib.extend(len.to_le_bytes());
            zlib.extend((!len).to_le_bytes());
            zlib.extend(*block);
        }
        zlib.extend(adler32(&raw).to_be_bytes());
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend(width.to_be_bytes());
        ihdr.extend(height.to_be_bytes());
        ihdr.extend([8, 6, 0, 0, 0]);
        chunk(&mut png, b"IHDR", &ihdr);
        chunk(&mut png, b"IDAT", &zlib);
        chunk(&mut png, b"IEND", &[]);
        png
    }
}
