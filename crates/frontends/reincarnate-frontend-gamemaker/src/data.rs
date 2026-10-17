use std::fmt::Write;
use std::path::PathBuf;

use datawin::DataWin;
use reincarnate_core::ir::NameInterner;
use reincarnate_core::project::{Asset, AssetCatalog, AssetKind};

use crate::assets::detect_audio_extension;
use crate::naming;

/// Return true if `s` is a valid JavaScript identifier.
///
/// JS identifiers use Unicode ID_Start for the first character and
/// ID_Continue for subsequent characters, plus `$` which JS allows as
/// both a start and continue character (it is not in the Unicode
/// ID_Start/ID_Continue sets).
fn is_valid_js_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if unicode_ident::is_xid_start(c) || c == '_' || c == '$' => {}
        _ => return false,
    }
    chars.all(|c| unicode_ident::is_xid_continue(c) || c == '$')
}

/// Resolve a string reference. An unresolvable reference is a decoding error.
fn resolve_name(dw: &DataWin, string: datawin::StringRef, what: &str) -> Result<String, String> {
    dw.resolve_string(string)
        .map_err(|e| format!("{what}: cannot resolve name: {e}"))
}

/// Generate TypeScript data files from parsed chunks and add them to the catalog.
///
/// A chunk the game does not contain produces no data file; a chunk that is
/// present but does not parse is an error.
pub fn generate_data_files(
    dw: &DataWin,
    catalog: &mut AssetCatalog,
    obj_names: &[String],
) -> Result<(), String> {
    generate_textures(dw, catalog)?;
    generate_sprites(dw, catalog)?;
    generate_fonts(dw, catalog)?;
    generate_sounds(dw, catalog)?;
    generate_shaders(dw, catalog)?;
    generate_rooms(dw, catalog)?;
    generate_objects(catalog, obj_names);
    generate_asset_ids(dw, catalog)?;
    Ok(())
}

/// Generate `data/textures.ts` from TPAG entries.
fn generate_textures(dw: &DataWin, catalog: &mut AssetCatalog) -> Result<(), String> {
    if !dw.has_chunk(b"TPAG") {
        return Ok(());
    }
    let tpag = dw.tpag().map_err(|e| format!("TPAG: {e}"))?;

    let mut out = String::new();
    out.push_str("export interface Texture {\n");
    out.push_str("  src: { x: number; y: number; w: number; h: number };\n");
    out.push_str("  dest: { w: number; h: number };\n");
    out.push_str("  sheetId: number;\n");
    out.push_str("}\n\n");
    out.push_str("export const textures: Texture[] = [\n");

    for item in &tpag.items {
        let _ =
            writeln!(
            out,
            "  {{ src: {{ x: {}, y: {}, w: {}, h: {} }}, dest: {{ w: {}, h: {} }}, sheetId: {} }},",
            item.source_x, item.source_y, item.source_width, item.source_height,
            item.render_width, item.render_height,
            item.texture_page_id,
        );
    }

    out.push_str("];\n");

    catalog.add(Asset {
        id: "data_textures".into(),
        kind: AssetKind::Data,
        original_name: "textures".into(),
        path: PathBuf::from("data/textures.ts"),
        size: out.len() as u64,
        data: out.into_bytes(),
    });
    Ok(())
}

/// Generate `data/sprites.ts` from SPRT entries.
fn generate_sprites(dw: &DataWin, catalog: &mut AssetCatalog) -> Result<(), String> {
    if !dw.has_chunk(b"SPRT") {
        return Ok(());
    }
    let sprt = dw.sprt().map_err(|e| format!("SPRT: {e}"))?;
    // In GMS1, SPRT frame entries store raw absolute file offsets (pointers) into the TPAG
    // chunk, not 0-based indices. Resolve them via the pointer_to_index map so that emitted
    // `textures` arrays contain the correct 0-based index into `textures[]`.
    let tpag_ptr_map = if dw.has_chunk(b"TPAG") {
        Some(
            &dw.tpag()
                .map_err(|e| format!("TPAG: {e}"))?
                .pointer_to_index,
        )
    } else {
        None
    };

    let mut out = String::new();
    out.push_str("export interface Sprite {\n");
    out.push_str("  name: string;\n");
    out.push_str("  size: { width: number; height: number };\n");
    out.push_str("  origin: { x: number; y: number };\n");
    out.push_str("  bbox: { left: number; right: number; top: number; bottom: number };\n");
    out.push_str("  textures: number[];\n");
    out.push_str("}\n\n");
    out.push_str("export const sprites: Sprite[] = [\n");

    for sprite in &sprt.sprites {
        let name = resolve_name(dw, sprite.name, "SPRT entry")?;
        // Convert each raw pointer to a 0-based TPAG index.
        let tpag_ptr_map = tpag_ptr_map.ok_or_else(|| {
            format!(
                "SPRT entry {name}: sprite frames reference TPAG, which the game does not contain"
            )
        })?;
        let tpag_str: Vec<String> = sprite
            .tpag_indices
            .iter()
            .map(|ptr| {
                tpag_ptr_map
                    .get(ptr)
                    .map(|idx| idx.to_string())
                    .ok_or_else(|| {
                        format!("SPRT entry {name}: frame pointer {ptr:#x} is not a TPAG entry")
                    })
            })
            .collect::<Result<_, _>>()?;
        let _ = writeln!(
            out,
            "  {{ name: {:?}, size: {{ width: {}, height: {} }}, origin: {{ x: {}, y: {} }}, bbox: {{ left: {}, right: {}, top: {}, bottom: {} }}, textures: [{}] }},",
            name,
            sprite.width, sprite.height,
            sprite.origin_x, sprite.origin_y,
            sprite.bbox_left, sprite.bbox_right, sprite.bbox_top, sprite.bbox_bottom,
            tpag_str.join(", "),
        );
    }

    out.push_str("];\n\n");

    // Sprites enum: PascalCase name → index.
    // Use `as const` (no explicit type) so property access returns the exact literal
    // type (e.g. `322`) rather than `number | undefined` under noUncheckedIndexedAccess.
    // Deduplicate keys: if two sprites strip to the same PascalCase name, append _2, _3…
    out.push_str("export const Sprites = {\n");
    let mut interner = NameInterner::new();
    for (i, sprite) in sprt.sprites.iter().enumerate() {
        let raw = resolve_name(dw, sprite.name, "SPRT entry")?;
        let base_key = naming::sprite_name_to_pascal(&raw);
        let key = interner.intern(base_key);
        // Emit as a plain identifier when valid, otherwise as a quoted string key.
        // A valid JS identifier starts with [a-zA-Z_$] and continues with [a-zA-Z0-9_$].
        // serde_json::to_string provides correct JSON string escaping for quoted keys.
        let key_token = if is_valid_js_ident(&key) {
            key
        } else {
            serde_json::to_string(&key).expect("string serialization cannot fail")
        };
        let _ = writeln!(out, "  {key_token}: {i},");
    }
    out.push_str("} as const;\n");

    catalog.add(Asset {
        id: "data_sprites".into(),
        kind: AssetKind::Data,
        original_name: "sprites".into(),
        path: PathBuf::from("data/sprites.ts"),
        size: out.len() as u64,
        data: out.into_bytes(),
    });
    Ok(())
}

/// Returns the PascalCase name of the first room (used for `initialRoom` in main.ts),
/// or `None` if the game has no rooms.
pub fn extract_initial_room_name(dw: &DataWin) -> Result<Option<String>, String> {
    if !dw.has_chunk(b"ROOM") {
        return Ok(None);
    }
    let room = dw.room().map_err(|e| format!("ROOM: {e}"))?;
    let Some(first) = room.rooms.first() else {
        return Ok(None);
    };
    let raw = resolve_name(dw, first.name, "ROOM entry")?;
    Ok(Some(naming::room_name_to_pascal(&raw)))
}

/// Extract PascalCase sprite names indexed by sprite ID.
pub fn extract_sprite_names(dw: &DataWin) -> Result<Vec<String>, String> {
    if !dw.has_chunk(b"SPRT") {
        return Ok(Vec::new());
    }
    let sprt = dw.sprt().map_err(|e| format!("SPRT: {e}"))?;
    sprt.sprites
        .iter()
        .map(|sprite| {
            let raw = resolve_name(dw, sprite.name, "SPRT entry")?;
            Ok(naming::sprite_name_to_pascal(&raw))
        })
        .collect()
}

/// Generate `data/fonts.ts` from FONT entries.
fn generate_fonts(dw: &DataWin, catalog: &mut AssetCatalog) -> Result<(), String> {
    if !dw.has_chunk(b"FONT") {
        return Ok(());
    }
    let font = dw.font().map_err(|e| format!("FONT: {e}"))?;
    if !dw.has_chunk(b"TPAG") {
        return Ok(());
    }
    let tpag = dw.tpag().map_err(|e| format!("TPAG: {e}"))?;

    let mut out = String::new();
    out.push_str("export interface FontGlyph {\n");
    out.push_str("  char: number;\n");
    out.push_str("  frame: { x: number; y: number; width: number; height: number };\n");
    out.push_str("  shift: number;\n");
    out.push_str("  offset: number;\n");
    out.push_str("}\n\n");
    out.push_str("export interface Font {\n");
    out.push_str("  name: string;\n");
    out.push_str("  size: number;\n");
    out.push_str("  texture: number;\n");
    out.push_str("  chars: FontGlyph[];\n");
    out.push_str("}\n\n");
    out.push_str("export const fonts: Font[] = [\n");

    for entry in &font.fonts {
        let name = resolve_name(dw, entry.name, "FONT entry")?;
        // The font's tpag_ptr is a raw absolute file pointer to a TPAG entry (GMS1).
        // Resolve it to a 0-based index via the pointer_to_index map.
        let texture_idx = tpag
            .pointer_to_index
            .get(&entry.tpag_ptr)
            .copied()
            .ok_or_else(|| {
                format!(
                    "FONT entry {name}: texture pointer {:#x} is not a TPAG entry",
                    entry.tpag_ptr
                )
            })?;

        let _ = writeln!(
            out,
            "  {{ name: {:?}, size: {}, texture: {texture_idx}, chars: [",
            name, entry.size
        );
        for glyph in &entry.glyphs {
            // Font glyphs have their own x,y on the texture — offset from the font's TPAG region.
            // The reference uses the TPAG src as a base offset for the font texture.
            let _ = writeln!(
                out,
                "    {{ char: {}, frame: {{ x: {}, y: {}, width: {}, height: {} }}, shift: {}, offset: {} }},",
                glyph.character,
                glyph.x, glyph.y, glyph.width, glyph.height,
                glyph.shift, glyph.offset,
            );
        }
        out.push_str("  ] },\n");
    }

    out.push_str("];\n");

    catalog.add(Asset {
        id: "data_fonts".into(),
        kind: AssetKind::Data,
        original_name: "fonts".into(),
        path: PathBuf::from("data/fonts.ts"),
        size: out.len() as u64,
        data: out.into_bytes(),
    });
    Ok(())
}

/// Generate `data/sounds.ts` from SOND/AUDO entries.
fn generate_sounds(dw: &DataWin, catalog: &mut AssetCatalog) -> Result<(), String> {
    if !dw.has_chunk(b"SOND") {
        return Ok(());
    }
    let sond = dw.sond().map_err(|e| format!("SOND: {e}"))?;
    if !dw.has_chunk(b"AUDO") {
        return Ok(());
    }
    let audo = dw.audo().map_err(|e| format!("AUDO: {e}"))?;

    let mut out = String::new();
    out.push_str(
        "export interface Sound {
",
    );
    out.push_str(
        "  name: string;
",
    );
    out.push_str(
        "  url: string;
",
    );
    out.push_str(
        "}

",
    );
    out.push_str(
        "export const sounds: Sound[] = [
",
    );

    for entry in &sond.sounds {
        let name = resolve_name(dw, entry.name, "SOND entry")?;
        if entry.audio_id >= 0 {
            let idx = entry.audio_id as usize;
            let data = audo.audio_data(idx, dw.data()).ok_or_else(|| {
                format!("SOND entry {name}: audio {idx} is not embedded in the AUDO chunk")
            })?;
            let ext = detect_audio_extension(data);
            let _ = writeln!(
                out,
                "  {{ name: {:?}, url: {:?} }},",
                name,
                format!("assets/audio/{name}.{ext}")
            );
        } else {
            // External audio (not embedded in data.win) — no URL available.
            let _ = writeln!(out, "  {{ name: {:?}, url: \"\" }},", name);
        }
    }

    out.push_str(
        "];
",
    );

    catalog.add(Asset {
        id: "data_sounds".into(),
        kind: AssetKind::Data,
        original_name: "sounds".into(),
        path: PathBuf::from("data/sounds.ts"),
        size: out.len() as u64,
        data: out.into_bytes(),
    });
    Ok(())
}

/// Generate `data/shaders.ts` from SHDR entries (embeds GLSL ES source strings, the kind the WebGL2 runtime compiles).
fn generate_shaders(dw: &DataWin, catalog: &mut AssetCatalog) -> Result<(), String> {
    if !dw.has_chunk(b"SHDR") {
        return Ok(());
    }
    let shdr = dw.shdr().map_err(|e| format!("SHDR: {e}"))?;

    let mut out = String::new();
    out.push_str("// GML shader data — auto-generated, do not edit.\n");
    out.push_str(
        "export interface GmlShader { name: string; vertex: string; fragment: string; }\n",
    );
    out.push_str("export const shaders: GmlShader[] = [\n");

    for (i, entry) in shdr.shaders.iter().enumerate() {
        // `shaders` is indexed by shader id, so an id with no data cannot be
        // skipped without shifting every later id.
        let entry = entry
            .as_ref()
            .ok_or_else(|| format!("SHDR slot {i} is a null pointer (a shader with no data)"))?;
        let name = resolve_name(dw, entry.name, "SHDR entry")?;
        let vertex = resolve_name(
            dw,
            entry.glsl_es_vertex,
            &format!("SHDR entry {name} vertex source"),
        )?;
        let fragment = resolve_name(
            dw,
            entry.glsl_es_fragment,
            &format!("SHDR entry {name} fragment source"),
        )?;
        let _ = writeln!(
            out,
            "  {{ name: {}, vertex: {}, fragment: {} }},",
            serde_json::to_string(&name).map_err(|e| e.to_string())?,
            serde_json::to_string(&vertex).map_err(|e| e.to_string())?,
            serde_json::to_string(&fragment).map_err(|e| e.to_string())?,
        );
    }

    out.push_str("];\n");

    // Also emit `Shaders` as-const enum for named access by index.
    out.push_str("\nexport const Shaders: Record<string, number> = {\n");
    for (i, entry) in shdr.shaders.iter().enumerate() {
        let entry = entry
            .as_ref()
            .ok_or_else(|| format!("SHDR slot {i} is a null pointer (a shader with no data)"))?;
        let name = resolve_name(dw, entry.name, "SHDR entry")?;
        if is_valid_js_ident(&name) {
            let _ = writeln!(out, "  {name}: {i},");
        }
    }
    out.push_str("};\n");

    catalog.add(Asset {
        id: "data_shaders".into(),
        kind: AssetKind::Data,
        original_name: "shaders".into(),
        path: PathBuf::from("data/shaders.ts"),
        size: out.len() as u64,
        data: out.into_bytes(),
    });
    Ok(())
}

/// Generate `data/rooms.ts` from ROOM entries.
fn generate_rooms(dw: &DataWin, catalog: &mut AssetCatalog) -> Result<(), String> {
    if !dw.has_chunk(b"ROOM") {
        return Ok(());
    }
    let room = dw.room().map_err(|e| format!("ROOM: {e}"))?;

    let mut out = String::new();
    out.push_str("export interface RoomObj {\n");
    out.push_str("  obj: number;\n");
    out.push_str("  pos: { x: number; y: number };\n");
    out.push_str("}\n\n");
    out.push_str("export interface Room {\n");
    out.push_str("  name: string;\n");
    out.push_str("  size: { width: number; height: number };\n");
    out.push_str("  speed: number;\n");
    out.push_str("  objs: RoomObj[];\n");
    out.push_str("}\n\n");
    out.push_str("export const rooms: Room[] = [\n");

    for entry in &room.rooms {
        let name = resolve_name(dw, entry.name, "ROOM entry")?;
        let _ = writeln!(
            out,
            "  {{ name: {:?}, size: {{ width: {}, height: {} }}, speed: {}, objs: [",
            name, entry.width, entry.height, entry.speed,
        );
        for obj in &entry.objects {
            if obj.object_id >= 0 {
                let _ = writeln!(
                    out,
                    "    {{ obj: {}, pos: {{ x: {}, y: {} }} }},",
                    obj.object_id, obj.x, obj.y,
                );
            }
        }
        out.push_str("  ] },\n");
    }

    out.push_str("];\n\n");

    // Rooms enum: PascalCase name → index (as const for exact literal types).
    // Deduplicate keys: if two rooms strip to the same PascalCase name, append _2, _3…
    out.push_str("export const Rooms = {\n");
    let mut interner = NameInterner::new();
    for (i, entry) in room.rooms.iter().enumerate() {
        let raw = resolve_name(dw, entry.name, "ROOM entry")?;
        let base_key = naming::room_name_to_pascal(&raw);
        let key = interner.intern(base_key);
        let key_token = if is_valid_js_ident(&key) {
            key
        } else {
            serde_json::to_string(&key).expect("string serialization cannot fail")
        };
        let _ = writeln!(out, "  {key_token}: {i},");
    }
    out.push_str("} as const;\n");

    catalog.add(Asset {
        id: "data_rooms".into(),
        kind: AssetKind::Data,
        original_name: "rooms".into(),
        path: PathBuf::from("data/rooms.ts"),
        size: out.len() as u64,
        data: out.into_bytes(),
    });
    Ok(())
}

/// Generate `data/objects.ts` — Classes name→index enum.
fn generate_objects(catalog: &mut AssetCatalog, obj_names: &[String]) {
    let mut out = String::new();
    out.push_str("export const Classes = {\n");
    // Deduplicate keys: if the OBJT chunk contains two objects with the same
    // name, append _2, _3, … to the second and subsequent occurrences.  The
    // first occurrence keeps the original GML name so lookups by the canonical
    // name still resolve correctly.
    let mut interner = NameInterner::new();
    for (i, name) in obj_names.iter().enumerate() {
        let key = interner.intern(name.clone());
        // Use quoted string keys so names like "3platgen" are valid TypeScript.
        let escaped = key.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(out, "  \"{escaped}\": {i},");
    }
    out.push_str("} as const;\n");

    catalog.add(Asset {
        id: "data_objects".into(),
        kind: AssetKind::Data,
        original_name: "objects".into(),
        path: PathBuf::from("data/objects.ts"),
        size: out.len() as u64,
        data: out.into_bytes(),
    });
}

/// Generate `data/asset_ids.d.ts` — ambient declarations for all named GML assets.
///
/// GML code references asset names (sprites, sounds, fonts, shaders, etc.) as
/// bare identifiers (e.g. `spr_player`, `snd_jump`). In the lifted TypeScript these
/// become global constant references that need `declare const` declarations so the
/// TypeScript compiler knows they exist and have type `number`.
fn generate_asset_ids(dw: &DataWin, catalog: &mut AssetCatalog) -> Result<(), String> {
    let mut out = String::new();
    out.push_str("// GML asset ID declarations — auto-generated, do not edit.\n");
    out.push_str("// Each constant is the numeric asset index used by the GameMaker runtime.\n\n");

    // Helper: emit `declare const <name>: number;` for each resolved name.
    let mut emit_group = |label: &str, names: Vec<String>| {
        if names.is_empty() {
            return;
        }
        let _ = writeln!(out, "// {label}");
        for name in &names {
            if is_valid_js_ident(name) {
                let _ = writeln!(out, "declare const {name}: number;");
            }
        }
        out.push('\n');
    };

    // Resolve the names of one chunk's entries; a chunk the game does not
    // contain has no names.
    let names_of = |magic: &[u8; 4], refs: &dyn Fn() -> Result<Vec<datawin::StringRef>, String>| {
        if !dw.has_chunk(magic) {
            return Ok(Vec::new());
        }
        let what = String::from_utf8_lossy(magic).into_owned();
        refs()?
            .into_iter()
            .map(|r| resolve_name(dw, r, &format!("{what} entry")))
            .collect::<Result<Vec<String>, String>>()
    };

    // Note: OBJT (object classes) are NOT declared as numeric constants here.
    // Object names (OEnemy, Player, etc.) are class constructors in emitted TypeScript,
    // imported by name from ./objects/<ClassName>. Declaring them as `number` would
    // break the generic instance_create_* and withInstances APIs.

    // Sprites.
    emit_group(
        "Sprites",
        names_of(b"SPRT", &|| {
            let c = dw.sprt().map_err(|e| format!("SPRT: {e}"))?;
            Ok(c.sprites.iter().map(|e| e.name).collect())
        })?,
    );

    // Sounds.
    emit_group(
        "Sounds",
        names_of(b"SOND", &|| {
            let c = dw.sond().map_err(|e| format!("SOND: {e}"))?;
            Ok(c.sounds.iter().map(|e| e.name).collect())
        })?,
    );

    // Rooms (type=3 in pushref encoding).
    emit_group(
        "Rooms",
        names_of(b"ROOM", &|| {
            let c = dw.room().map_err(|e| format!("ROOM: {e}"))?;
            Ok(c.rooms.iter().map(|e| e.name).collect())
        })?,
    );

    // Fonts (type=6).
    emit_group(
        "Fonts",
        names_of(b"FONT", &|| {
            let c = dw.font().map_err(|e| format!("FONT: {e}"))?;
            Ok(c.fonts.iter().map(|e| e.name).collect())
        })?,
    );

    // Shaders (type=8 in pushref encoding).
    emit_group(
        "Shaders",
        names_of(b"SHDR", &|| {
            let c = dw.shdr().map_err(|e| format!("SHDR: {e}"))?;
            // A null slot is a shader id with no data, hence no name.
            Ok(c.shaders.iter().flatten().map(|e| e.name).collect())
        })?,
    );

    // Sequences (type=9; SEQN chunk; GMS2.3+ only).
    emit_group(
        "Sequences",
        names_of(b"SEQN", &|| {
            let c = dw.seqn().map_err(|e| format!("SEQN: {e}"))?;
            Ok(c.map_or_else(Vec::new, |c| c.sequences.iter().map(|e| e.name).collect()))
        })?,
    );

    // Backgrounds/tilesets (type=13 in 2024.4+ pushref; BGND chunk).
    emit_group(
        "Backgrounds/tilesets",
        names_of(b"BGND", &|| {
            let c = dw.bgnd().map_err(|e| format!("BGND: {e}"))?;
            Ok(c.backgrounds.iter().map(|e| e.name).collect())
        })?,
    );

    // Scripts that are NOT emitted as TypeScript functions (legacy GMS1 scripts
    // with no gml_Script_* code entry, only a gml_GlobalScript_* stub).
    // These need a `declare const` so that `script_execute(scrFoo)` compiles.
    let mut stub_script_names: Vec<String> = Vec::new();
    {
        let scpt = dw.scpt().map_err(|e| format!("SCPT: {e}"))?;
        let code = dw.code().map_err(|e| format!("CODE: {e}"))?;
        for s in &scpt.scripts {
            // A script whose code id has the high bit set is a GMS2.3+ constructor,
            // not a legacy stub.
            if s.code_id & 0x8000_0000 != 0 {
                continue;
            }
            let name = resolve_name(dw, s.name, "SCPT entry")?;
            let code_entry = code.entries.get(s.code_id as usize).ok_or_else(|| {
                format!(
                    "SCPT entry {name}: references CODE entry {}, but the CODE chunk has {} entries",
                    s.code_id,
                    code.entries.len()
                )
            })?;
            let code_name = resolve_name(dw, code_entry.name, "CODE entry")?;
            // Only emit if this is a legacy stub (no modern function body).
            if code_name.starts_with("gml_GlobalScript_") {
                // Strip the legacy prefix to get the bare script name.
                let bare = name
                    .strip_prefix("gml_Script_")
                    .or_else(|| name.strip_prefix("gml_GlobalScript_"))
                    .unwrap_or(&name)
                    .to_string();
                stub_script_names.push(bare);
            }
        }
    }
    emit_group("Scripts (no function body)", stub_script_names);

    catalog.add(Asset {
        id: "data_asset_ids".into(),
        kind: AssetKind::Data,
        original_name: "asset_ids".into(),
        path: PathBuf::from("data/asset_ids.d.ts"),
        size: out.len() as u64,
        data: out.into_bytes(),
    });
    Ok(())
}
