//! Extract image, sound, and binary assets from SWF tags.

use reincarnate_core::project::{Asset, AssetCatalog, AssetKind};

/// Walk SWF tags and extract assets into the catalog.
///
/// Fails on assets whose SWF payload cannot be written out as the standalone
/// file the catalog implies: JPEG data split from its shared `JpegTables`,
/// lossless bitmaps, JPEG alpha channels and deblocking, and sounds (the
/// payload is not a standalone file and its format and sample count are not
/// carried). Tags that are not assets are classified by the caller, so this
/// function ignores them.
pub fn extract_assets(tags: &[swf::Tag<'_>]) -> Result<AssetCatalog, String> {
    let mut catalog = AssetCatalog::new();

    for tag in tags {
        match tag {
            swf::Tag::DefineBits { id, .. } => {
                return Err(format!(
                    "DefineBits character {id}: the JPEG data is split from the shared JpegTables and joining them is not implemented"
                ));
            }

            // JPEG images (v2 — self-contained; may also hold PNG or GIF).
            swf::Tag::DefineBitsJpeg2 { id, jpeg_data } => {
                let data = jpeg_data.to_vec();
                let size = data.len() as u64;
                let ext = detect_image_ext(&data)
                    .map_err(|e| format!("DefineBitsJpeg2 character {id}: {e}"))?;
                catalog.add(Asset {
                    id: format!("char_{id}"),
                    kind: AssetKind::Image,
                    original_name: format!("char_{id}"),
                    path: format!("assets/image_{id}.{ext}").into(),
                    size,
                    data,
                });
            }

            // JPEG images (v3/v4 — with alpha or deblocking).
            swf::Tag::DefineBitsJpeg3(jpeg3) => {
                if !jpeg3.alpha_data.is_empty() {
                    return Err(format!(
                        "DefineBitsJpeg3 character {}: alpha channel data is not extracted",
                        jpeg3.id
                    ));
                }
                if !jpeg3.deblocking.is_zero() {
                    return Err(format!(
                        "DefineBitsJpeg3 character {}: the deblocking filter is not carried",
                        jpeg3.id
                    ));
                }
                let data = jpeg3.data.to_vec();
                let size = data.len() as u64;
                let ext = detect_image_ext(&data)
                    .map_err(|e| format!("DefineBitsJpeg3 character {}: {e}", jpeg3.id))?;
                catalog.add(Asset {
                    id: format!("char_{}", jpeg3.id),
                    kind: AssetKind::Image,
                    original_name: format!("char_{}", jpeg3.id),
                    path: format!("assets/image_{}.{ext}", jpeg3.id).into(),
                    size,
                    data,
                });
            }

            swf::Tag::DefineBitsLossless(lossless) => {
                return Err(format!(
                    "DefineBitsLossless character {}: lossless bitmap decoding (format, width, height) is not implemented",
                    lossless.id
                ));
            }

            swf::Tag::DefineSound(sound) => {
                return Err(format!(
                    "DefineSound character {}: the payload ({:?}) is not a standalone audio file (MP3 data is preceded by SeekSamples) and its format and sample count are not carried",
                    sound.id, sound.format.compression
                ));
            }

            // Binary data blobs.
            swf::Tag::DefineBinaryData(bin) => {
                let data = bin.data.to_vec();
                let size = data.len() as u64;
                catalog.add(Asset {
                    id: format!("char_{}", bin.id),
                    kind: AssetKind::Data,
                    original_name: format!("char_{}", bin.id),
                    path: format!("assets/data_{}.bin", bin.id).into(),
                    size,
                    data,
                });
            }

            // Not an asset; `check_tags` has already classified it.
            _ => {}
        }
    }

    Ok(catalog)
}

/// Detect image format from magic bytes (JPEG, PNG or GIF); anything else is
/// not image data.
fn detect_image_ext(data: &[u8]) -> Result<&'static str, String> {
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        Ok("png")
    } else if data.starts_with(b"GIF") {
        Ok("gif")
    } else if data.starts_with(&[0xFF, 0xD8]) {
        Ok("jpg")
    } else {
        Err(
            "image data is not JPEG, PNG or GIF (it may start with the erroneous SOI header)"
                .to_string(),
        )
    }
}
