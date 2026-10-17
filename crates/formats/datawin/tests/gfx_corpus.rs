//! Corpus tests for the graphics chunks: SPRT, BGND, TPAG, TXTR, TGIN, EMBI,
//! FONT, SHDR. Run with `--include-ignored` (the corpora are local game files).
//!
//! The version-17 corpora need the version probes of every chunk to be detected
//! exactly (`DataWin::version`); a failure there that does not come from this
//! group's probes points at a probe another chunk's owner has to deliver.

mod common;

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
            common::assert_chunk_roundtrip::<$chunk>();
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
