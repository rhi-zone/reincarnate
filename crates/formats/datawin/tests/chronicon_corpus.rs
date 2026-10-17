//! Value assertions for the Chronicon corpus, a GameMaker 2 (bytecode 17) game: GEN8, and the
//! sizes of its sprite, texture, sound and room chunks. They come from the old
//! `tests/read_files.rs`, which hard-coded the data file's path; the corpus is found
//! through its manifest (see `tests/common`) and reported as `SKIPPED` where the data
//! file is absent.
//!
//! The chunks' round trips on every corpus, Chronicon included, are in
//! `tests/{gfx,audio,world}_corpus.rs` and `tests/form_roundtrip.rs`.

mod common;

use datawin::version::BytecodeVersion;

fn str_err(e: impl ToString) -> String {
    e.to_string()
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn chronicon_values() {
    common::each_corpus("Chronicon values", |c, dw| {
        if c.name != "chronicon" {
            return Ok("not this test's corpus".into());
        }
        let gen8 = dw.gen8().map_err(str_err)?;
        assert_eq!(gen8.bytecode_version, BytecodeVersion::V17);
        assert_eq!(gen8.major, 2); // GMS2
        assert_eq!(gen8.default_window_width, 960);
        assert_eq!(gen8.default_window_height, 540);
        assert_eq!(gen8.room_order.len(), 6);
        assert!(
            gen8.gms2.is_some(),
            "the GameMaker 2 tail should be present"
        );

        assert_eq!(dw.sprt().map_err(str_err)?.sprites.len(), 1569);
        assert_eq!(dw.tpag().map_err(str_err)?.items.len(), 16989);
        assert_eq!(dw.txtr().map_err(str_err)?.textures.len(), 10);
        assert_eq!(dw.sond().map_err(str_err)?.sounds.len(), 1357);

        let room = dw.room().map_err(str_err)?;
        assert_eq!(room.rooms.len(), 6);
        let r0 = room.rooms[0].as_ref().ok_or("room 0 is removed")?;
        assert_eq!((r0.width, r0.height), (4000, 4000));
        Ok("GEN8, sprites, texture page items, textures, sounds and rooms as before".into())
    });
}
