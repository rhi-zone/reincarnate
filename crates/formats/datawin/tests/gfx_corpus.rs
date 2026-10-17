//! Corpus tests for the graphics chunks: SPRT, BGND, TPAG, TXTR, TGIN, EMBI,
//! FONT, SHDR. Run with `--include-ignored` (the corpora are local game files).
//!
//! The version-17 corpora need the version probes of every chunk to be detected
//! exactly (`DataWin::version`); a failure there that does not come from this
//! group's probes points at a probe another chunk's owner has to deliver.

mod common;
#[path = "common/roundtrip.rs"]
mod roundtrip;

use datawin::chunks::bgnd::Bgnd;
use datawin::chunks::embi::Embi;
use datawin::chunks::font::Font;
use datawin::chunks::shdr::Shdr;
use datawin::chunks::sprt::Sprt;
use datawin::chunks::tgin::Tgin;
use datawin::chunks::tpag::Tpag;
use datawin::chunks::txtr::Txtr;

macro_rules! round_trip {
    ($name:ident, $chunk:ty) => {
        #[test]
        #[ignore = "requires local game files; run with --include-ignored"]
        fn $name() {
            roundtrip::assert_chunk_roundtrip::<$chunk>();
        }
    };
}

round_trip!(tpag_round_trip_on_corpora, Tpag);
round_trip!(embi_round_trip_on_corpora, Embi);
round_trip!(tgin_round_trip_on_corpora, Tgin);
round_trip!(bgnd_round_trip_on_corpora, Bgnd);
round_trip!(shdr_round_trip_on_corpora, Shdr);
round_trip!(font_round_trip_on_corpora, Font);
round_trip!(txtr_round_trip_on_corpora, Txtr);
round_trip!(sprt_round_trip_on_corpora, Sprt);

use datawin::chunks::font::FontSize;
use datawin::chunks::sprt::SpriteBody;
use datawin::chunks::txtr::{TextureData, TextureImage};

/// Value-level assertions carried over from the old corpus tests
/// (`tests/read_files.rs`: bounty and Undertale sprites, texture page items,
/// texture pages and fonts), on the typed API.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn graphics_values_of_bounty_and_undertale() {
    common::each_corpus("graphics values", |c, dw| match c.name.as_str() {
        "bounty" => {
            let sprt = dw.sprt().map_err(|e| e.to_string())?;
            assert_eq!(sprt.sprites.len(), 41);
            let s0 = sprt.sprites[0].as_ref().expect("sprite 0");
            assert_eq!((s0.width, s0.height), (200, 40));
            let SpriteBody::Plain(frames) = &s0.body else {
                panic!("a GMS1 sprite is plain")
            };
            assert_eq!(frames.tpag_indices.len(), 5);

            let tpag = dw.tpag().map_err(|e| e.to_string())?;
            assert_eq!(tpag.items.len(), 118);
            let t0 = tpag.items[0].as_ref().expect("item 0");
            assert_eq!((t0.source_width, t0.source_height), (200, 40));
            assert_eq!(t0.texture_page_id, 0);

            let txtr = dw.txtr().map_err(|e| e.to_string())?;
            assert_eq!(txtr.textures.len(), 1);
            let TextureData::Embedded(TextureImage::Png(png)) = &txtr.textures[0].data else {
                panic!("the texture page is an embedded PNG")
            };
            assert_eq!(&png[..4], b"\x89PNG");

            let font = dw.font().map_err(|e| e.to_string())?;
            assert_eq!(font.fonts.len(), 3);
            let f0 = font.fonts[0].as_ref().expect("font 0");
            assert_eq!(f0.size, FontSize::Integer(12));
            assert_eq!((f0.range_start, f0.range_end), (0x20, 0x7F));
            assert_eq!(f0.glyphs.len(), 96); // 0x20..=0x7F
            assert!((f0.scale_x - 1.0).abs() < f32::EPSILON);
            Ok("sprites, texture page items, texture pages and fonts as before".into())
        }
        "undertale" => {
            assert_eq!(dw.sprt().map_err(|e| e.to_string())?.sprites.len(), 2583);
            assert_eq!(dw.tpag().map_err(|e| e.to_string())?.items.len(), 6550);
            let txtr = dw.txtr().map_err(|e| e.to_string())?;
            assert_eq!(txtr.textures.len(), 26);
            for (i, t) in txtr.textures.iter().enumerate() {
                assert!(
                    matches!(t.data, TextureData::Embedded(TextureImage::Png(_))),
                    "texture {i} should be an embedded PNG"
                );
            }
            assert_eq!(dw.font().map_err(|e| e.to_string())?.fonts.len(), 20);
            Ok("sprites, texture page items, texture pages and fonts as before".into())
        }
        _ => Ok("no value assertions for this corpus".into()),
    });
}

/// Every graphics chunk of every corpus parses through the lazy accessors, and
/// the detected version is printed (run with `--nocapture`). The version-17
/// corpora need every chunk's probes for an exact version; what this group's
/// probes contribute is in the line printed per corpus.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn graphics_chunks_parse_and_versions_are_reported() {
    common::each_corpus("graphics chunks", |_, dw| {
        let v = dw.version().map_err(|e| e.to_string())?;
        let mut parsed = Vec::new();
        macro_rules! parse_chunk {
            ($ty:ty) => {
                if dw.has_chunk(&<$ty as datawin::chunk::ChunkData>::MAGIC) {
                    dw.require::<$ty>().map_err(|e| e.to_string())?;
                    parsed.push(
                        String::from_utf8_lossy(&<$ty as datawin::chunk::ChunkData>::MAGIC)
                            .into_owned(),
                    );
                }
            };
        }
        parse_chunk!(Sprt);
        parse_chunk!(Bgnd);
        parse_chunk!(Tpag);
        parse_chunk!(Txtr);
        parse_chunk!(Tgin);
        parse_chunk!(Embi);
        parse_chunk!(Font);
        parse_chunk!(Shdr);
        Ok(format!(
            "bytecode {} runtime {}.{}.{}.{} {:?}; parsed {}",
            v.bytecode,
            v.runtime.major,
            v.runtime.minor,
            v.runtime.release,
            v.runtime.build,
            v.branch,
            parsed.join(" ")
        ))
    });
}
