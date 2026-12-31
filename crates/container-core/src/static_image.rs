//! Static image decoding for already-authorized bytes. The caller owns the
//! encoded byte budget, asset authorization and any caching of decoded pixels.
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use std::io::Cursor;

#[derive(Debug)]
pub enum DecodeError {
    Unsupported(&'static str),
    Invalid(String),
}

use DecodeError::{Invalid, Unsupported};

/// Reject animation before a codec can silently select just the first frame.
fn check_png(mut chunks: &[u8]) -> Result<(), DecodeError> {
    while !chunks.is_empty() {
        let header = chunks
            .first_chunk::<8>()
            .ok_or_else(|| Invalid("truncated PNG chunk".into()))?;
        let len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        chunks = len
            .checked_add(12)
            .and_then(|n| chunks.get(n..))
            .ok_or_else(|| Invalid("invalid PNG chunk length".into()))?;
        if &header[4..] == b"acTL" {
            return Err(Unsupported("animated PNG images are not implemented"));
        }
    }
    Ok(())
}

fn check_webp(mut chunks: &[u8]) -> Result<(), DecodeError> {
    while !chunks.is_empty() {
        let (header, payload) = chunks
            .split_first_chunk::<8>()
            .ok_or_else(|| Invalid("truncated WebP chunk".into()))?;
        let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        chunks = len
            .checked_add(len & 1)
            .and_then(|n| payload.get(n..))
            .ok_or_else(|| Invalid("invalid WebP chunk length".into()))?;
        if matches!(&header[..4], b"ANIM" | b"ANMF")
            || (&header[..4] == b"VP8X" && payload.first().is_some_and(|flag| flag & 2 != 0))
        {
            return Err(Unsupported("animated WebP images are not implemented"));
        }
    }
    Ok(())
}

/// Decode into straight RGBA8. `remaining` may be less than the per-image
/// budget when the caller has already admitted other images in this frame.
pub fn decode(
    bytes: &[u8],
    max_side: u32,
    max_bytes: usize,
    remaining: usize,
) -> Result<RgbaImage, DecodeError> {
    let format = image::guess_format(bytes).map_err(|_| {
        if std::str::from_utf8(bytes).is_ok_and(|text| text.contains("<svg")) {
            Unsupported("SVG images are not implemented")
        } else {
            Invalid("image bytes do not identify a supported image".into())
        }
    })?;
    match format {
        ImageFormat::Png => check_png(
            bytes
                .get(8..)
                .ok_or_else(|| Invalid("truncated PNG".into()))?,
        )?,
        ImageFormat::WebP => check_webp(
            bytes
                .get(12..)
                .ok_or_else(|| Invalid("truncated WebP".into()))?,
        )?,
        ImageFormat::Jpeg => {}
        _ => {
            return Err(Unsupported(
                "only static PNG, JPEG and WebP images are implemented",
            ))
        }
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_side);
    limits.max_image_height = Some(max_side);
    // Codec scratch accounting is best effort. Independently bound output
    // before the decode, including the conversion to four channels.
    limits.max_alloc = Some(max_bytes as u64);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let decoder = reader
        .into_decoder()
        .map_err(|e| Invalid(format!("image header: {e}")))?;
    let (width, height) = decoder.dimensions();
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|n| *n > 0 && *n <= max_bytes && width <= max_side && height <= max_side)
        .ok_or_else(|| Invalid("image dimensions exceed the decoded image limit".into()))?;
    if size > remaining {
        return Err(Invalid("frame image byte budget exceeded".into()));
    }
    let image = DynamicImage::from_decoder(decoder)
        .map_err(|e| Invalid(format!("image decode: {e}")))?
        .into_rgba8();
    if image.as_raw().len() != size {
        return Err(Invalid(
            "decoded image byte length differs from its header".into(),
        ));
    }
    Ok(image)
}
