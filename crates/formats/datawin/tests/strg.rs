mod common;

use datawin::chunks::strg::Strg;

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn strg_round_trip_on_corpora() {
    common::assert_chunk_roundtrip::<Strg>();
}
