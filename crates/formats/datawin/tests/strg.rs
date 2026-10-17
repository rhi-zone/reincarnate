mod common;
#[path = "common/roundtrip.rs"]
mod roundtrip;

use datawin::chunks::strg::Strg;

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn strg_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Strg>();
}

/// The string tables of the two corpora with known contents: Bounty has 2281 strings, the
/// first five of which are below; Undertale has more than a thousand and starts with the
/// same first string (a GameMaker Studio convention).
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn string_table_values_of_known_corpora() {
    common::each_corpus("string table values", |c, dw| {
        let strg = dw.strings().map_err(|e| e.to_string())?;
        match c.name.as_str() {
            "bounty" => {
                if strg.len() != 2281 {
                    return Err(format!("{} strings, expected 2281", strg.len()));
                }
                let first: Vec<&str> = strg.strings.iter().take(5).map(String::as_str).collect();
                let want = [
                    "prototype",
                    "@@array@@",
                    "arguments",
                    "active",
                    "mouse_check_button_pressed",
                ];
                if first != want {
                    return Err(format!("first strings {first:?}"));
                }
            }
            "undertale" => {
                if strg.len() <= 1000 {
                    return Err(format!("{} strings, expected more than 1000", strg.len()));
                }
                if strg.strings[0] != "prototype" {
                    return Err(format!("first string {:?}", strg.strings[0]));
                }
            }
            _ => return Ok(format!("{} strings", strg.len())),
        }
        Ok(format!("{} strings as expected", strg.len()))
    });
}
