//! ROOM fixtures. The goldens follow `UndertaleRoom.Serialize`
//! (Models/UndertaleRoom.cs:301-353) and the serializers of the objects it writes.

use super::*;
use datawin::chunks::room::*;

// ---------------------------------------------------------------------------
// Golden builder
// ---------------------------------------------------------------------------

/// A golden under construction. Positions are chunk-relative byte offsets; a list
/// is laid out the way `UndertalePointerList.Serialize` does: count, one pointer
/// slot per element, then the elements in order, each slot patched to the position
/// its element starts at (UndertaleLists.cs:422-490, UndertaleIO.cs:852-939).
pub(super) struct Gb {
    pub items: Vec<G>,
}

impl Gb {
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    pub fn pos(&self) -> u32 {
        self.items
            .iter()
            .map(|g| if matches!(g, G::B(_)) { 1 } else { 4 })
            .sum()
    }

    pub fn w(&mut self, v: u32) {
        self.items.push(G::W(v));
    }

    pub fn i(&mut self, v: i32) {
        self.items.push(G::I(v));
    }

    pub fn f(&mut self, v: f32) {
        self.items.push(G::F(v));
    }

    pub fn s(&mut self, n: u32) {
        self.items.push(G::S(n));
    }

    pub fn b(&mut self, v: u8) {
        self.items.push(G::B(v));
    }

    /// A pointer slot to be filled when its target is laid out.
    pub fn slot(&mut self) -> usize {
        self.items.push(G::P(0));
        self.items.len() - 1
    }

    pub fn fill(&mut self, slot: usize) {
        let here = self.pos();
        self.items[slot] = G::P(here);
    }

    pub fn ptr_list(&mut self, n: usize, mut each: impl FnMut(&mut Gb, usize)) {
        self.w(n as u32);
        let slots: Vec<usize> = (0..n).map(|_| self.slot()).collect();
        for (i, s) in slots.into_iter().enumerate() {
            self.fill(s);
            each(self, i);
        }
    }

    pub fn simple_list(&mut self, n: usize, mut each: impl FnMut(&mut Gb, usize)) {
        self.w(n as u32);
        for i in 0..n {
            each(self, i);
        }
    }

    /// Zero bytes up to the next multiple of 4. The chunk starts 4-aligned in the
    /// fixture files, so chunk-relative and absolute alignment agree.
    pub fn align4(&mut self) {
        while !self.pos().is_multiple_of(4) {
            self.b(0);
        }
    }
}

/// Which optional parts of the layout a version has; each test states the
/// versions it stands for and the UMT condition behind every flag.
#[derive(Clone, Copy, Default)]
pub(super) struct F {
    /// `IsGameMaker2()`: room layers (UndertaleRoom.cs:331-333).
    pub gms2: bool,
    /// `IsVersionAtLeast(2, 3)`: room sequences, assets layer sequences.
    pub seq: bool,
    /// `IsVersionAtLeast(2024, 13)`: instance creation order ids.
    pub ico: bool,
    /// Bytecode >= 16: `PreCreateCode` (UndertaleRoom.cs:1134).
    pub pre_create: bool,
    /// `IsVersionAtLeast(2, 2, 2, 302)`: image speed and index (UndertaleRoom.cs:1127).
    pub image: bool,
    /// `IsVersionAtLeast(2022, 1)`: layer effect fields (UndertaleRoom.cs:1505).
    pub effect: bool,
    /// 2.3 and not 2.3.2: nine slices (UndertaleRoom.cs:2125).
    pub nine: bool,
    /// 2.3 and non-LTS 2023.2: particle systems (UndertaleRoom.cs:2127).
    pub particles: bool,
    /// 2.3 and 2024.6: text items (UndertaleRoom.cs:2129).
    pub text: bool,
    /// `IsVersionAtLeast(2024, 2)`: compressed tile data (UndertaleRoom.cs:1727).
    pub rle: bool,
    /// `IsVersionAtLeast(2024, 4)`: tile data ends 4-aligned (UndertaleRoom.cs:1984).
    pub align: bool,
    /// `IsVersionAtLeast(2024, 14)`: particle ids, text item paragraph/wrap/origin.
    pub new14: bool,
}

// Presets, in order of the versions.
pub(super) const F_GMS1: F = F {
    gms2: false,
    seq: false,
    ico: false,
    pre_create: false,
    image: false,
    effect: false,
    nine: false,
    particles: false,
    text: false,
    rle: false,
    align: false,
    new14: false,
};

pub(super) fn f_bc16() -> F {
    F {
        pre_create: true,
        ..F_GMS1
    }
}

pub(super) fn f_20() -> F {
    F {
        gms2: true,
        pre_create: true,
        ..F_GMS1
    }
}

pub(super) fn f_2_2_2_302() -> F {
    F {
        image: true,
        ..f_20()
    }
}

pub(super) fn f_23() -> F {
    F {
        seq: true,
        nine: true,
        ..f_2_2_2_302()
    }
}

pub(super) fn f_232() -> F {
    F {
        nine: false,
        ..f_23()
    }
}

pub(super) fn f_2022_1() -> F {
    F {
        effect: true,
        ..f_232()
    }
}

pub(super) fn f_2023_2() -> F {
    F {
        particles: true,
        ..f_2022_1()
    }
}

pub(super) fn f_2024_2() -> F {
    F {
        rle: true,
        ..f_2023_2()
    }
}

pub(super) fn f_2024_4() -> F {
    F {
        align: true,
        ..f_2024_2()
    }
}

pub(super) fn f_2024_6() -> F {
    F {
        text: true,
        ..f_2024_4()
    }
}

pub(super) fn f_2024_13() -> F {
    F {
        ico: true,
        ..f_2024_6()
    }
}

pub(super) fn f_2024_14() -> F {
    F {
        new14: true,
        ..f_2024_13()
    }
}

// ---------------------------------------------------------------------------
// Parts: value and golden, side by side
// ---------------------------------------------------------------------------

fn bg_value() -> RoomBackground {
    RoomBackground {
        enabled: true,
        foreground: false,
        background_id: 2,
        x: 3,
        y: -4,
        tile_x: 1,
        tile_y: 0,
        speed_x: 5,
        speed_y: -6,
        stretch: true,
    }
}

/// UndertaleRoom.cs:793-805.
fn g_bg(gb: &mut Gb) {
    gb.w(1); // enabled
    gb.w(0); // foreground
    gb.i(2); // background id
    gb.i(3); // x
    gb.i(-4); // y
    gb.i(1); // tileX
    gb.i(0); // tileY
    gb.i(5); // speed x
    gb.i(-6); // speed y
    gb.w(1); // stretch
}

fn view_value() -> RoomView {
    RoomView {
        enabled: true,
        view_x: 1,
        view_y: 2,
        view_width: 640,
        view_height: 480,
        port_x: 3,
        port_y: 4,
        port_width: 320,
        port_height: 240,
        border_x: 32,
        border_y: 16,
        speed_x: -1,
        speed_y: -1,
        object_id: 9,
    }
}

/// UndertaleRoom.cs:920-936.
fn g_view(gb: &mut Gb) {
    gb.w(1);
    gb.i(1);
    gb.i(2);
    gb.i(640);
    gb.i(480);
    gb.i(3);
    gb.i(4);
    gb.i(320);
    gb.i(240);
    gb.w(32);
    gb.w(16);
    gb.i(-1);
    gb.i(-1);
    gb.i(9);
}

pub(super) fn obj_value(n: i32, f: F) -> RoomObject {
    RoomObject {
        x: 10 * n,
        y: -10 * n,
        object_id: 7 + n,
        instance_id: 100000 + n as u32,
        creation_code_id: if n == 0 { -1 } else { 33 },
        scale_x: 1.0,
        scale_y: -1.5,
        image_speed: f.image.then_some(0.5),
        image_index: f.image.then_some(2),
        color: 0xFFFFFFFF,
        rotation: 90.0,
        pre_create_code_id: f.pre_create.then_some(if n == 0 { 44 } else { -1 }),
    }
}

/// UndertaleRoom.cs:1118-1136.
pub(super) fn g_obj(gb: &mut Gb, n: i32, f: F) {
    gb.i(10 * n);
    gb.i(-10 * n);
    gb.i(7 + n);
    gb.w(100000 + n as u32);
    gb.i(if n == 0 { -1 } else { 33 });
    gb.f(1.0);
    gb.f(-1.5);
    if f.image {
        gb.f(0.5);
        gb.i(2);
    }
    gb.w(0xFFFFFFFF);
    gb.f(90.0); // written as its bit pattern (FloatAsInt)
    if f.pre_create {
        gb.i(if n == 0 { 44 } else { -1 });
    }
}

fn tile_value() -> RoomTile {
    RoomTile {
        x: 32,
        y: 64,
        definition_id: 5,
        source_x: 8,
        source_y: 16,
        width: 16,
        height: 16,
        tile_depth: 1000000,
        instance_id: 10000001,
        scale_x: 1.0,
        scale_y: 1.0,
        color: 0xFFFFFFFF,
    }
}

/// UndertaleRoom.cs:1320-1339.
fn g_tile(gb: &mut Gb) {
    gb.i(32);
    gb.i(64);
    gb.i(5); // background (Studio 1) or sprite (Studio 2) id
    gb.i(8);
    gb.i(16);
    gb.w(16);
    gb.w(16);
    gb.i(1000000);
    gb.w(10000001);
    gb.f(1.0);
    gb.f(1.0);
    gb.w(0xFFFFFFFF);
}

pub(super) fn prop_value() -> EffectProperty {
    EffectProperty {
        kind: EffectPropertyKind::Real,
        name: sr(S_PROP),
        value: Some(sr(S_VALUE)),
    }
}

/// UndertaleRoom.cs:2341-2346.
pub(super) fn g_prop(gb: &mut Gb) {
    gb.i(0);
    gb.s(S_PROP);
    gb.s(S_VALUE);
}

pub(super) fn sprite_inst_value(speed_type: AnimationSpeedType) -> SpriteInstance {
    SpriteInstance {
        name: sr(S_INST),
        sprite_id: 4,
        x: 1,
        y: 2,
        scale_x: 1.0,
        scale_y: 2.0,
        color: 0xFFFFFFFF,
        animation_speed: 1.0,
        animation_speed_type: speed_type,
        frame_index: 0.0,
        rotation: 45.0,
    }
}

/// UndertaleRoom.cs:2453-2466.
pub(super) fn g_sprite_inst(gb: &mut Gb, speed_type: u32) {
    gb.s(S_INST);
    gb.i(4);
    gb.i(1);
    gb.i(2);
    gb.f(1.0);
    gb.f(2.0);
    gb.w(0xFFFFFFFF);
    gb.f(1.0);
    gb.w(speed_type);
    gb.f(0.0);
    gb.f(45.0);
}

pub(super) fn seq_inst_value() -> SequenceInstance {
    SequenceInstance {
        name: sr(S_INST),
        sequence_id: 6,
        x: 1,
        y: 2,
        scale_x: 1.0,
        scale_y: 2.0,
        color: 0xFF00FF00,
        animation_speed: 2.0,
        animation_speed_type: AnimationSpeedType::FramesPerGameFrame,
        frame_index: 3.0,
        rotation: 0.0,
    }
}

/// UndertaleRoom.cs:2532-2545.
pub(super) fn g_seq_inst(gb: &mut Gb) {
    gb.s(S_INST);
    gb.i(6);
    gb.i(1);
    gb.i(2);
    gb.f(1.0);
    gb.f(2.0);
    gb.w(0xFF00FF00);
    gb.f(2.0);
    gb.w(1);
    gb.f(3.0);
    gb.f(0.0);
}

fn particle_value(f: F) -> ParticleSystemInstance {
    ParticleSystemInstance {
        name: sr(S_INST),
        instance_id: f.new14.then_some(77),
        particle_system_id: 3,
        x: 5,
        y: 6,
        scale_x: 1.0,
        scale_y: 1.0,
        color: 0xFFFFFFFF,
        rotation: 0.0,
    }
}

/// UndertaleRoom.cs:2616-2628.
fn g_particle(gb: &mut Gb, f: F) {
    gb.s(S_INST);
    if f.new14 {
        gb.i(77);
    }
    gb.i(3);
    gb.i(5);
    gb.i(6);
    gb.f(1.0);
    gb.f(1.0);
    gb.w(0xFFFFFFFF);
    gb.f(0.0);
}

pub(super) fn text_value(f: F) -> TextItemInstance {
    TextItemInstance {
        name: sr(S_INST),
        x: 1,
        y: 2,
        font_id: 3,
        scale_x: 1.0,
        scale_y: 1.0,
        rotation: 0.0,
        color: 0xFFFFFFFF,
        origin_x: 0.5,
        origin_y: 0.25,
        text: Some(sr(S_TEXT)),
        alignment: 5,
        char_spacing: 0.0,
        line_spacing: 1.0,
        paragraph_spacing: f.new14.then_some(2.0),
        frame_width: 100.0,
        frame_height: 50.0,
        wrap: true,
        wrap_mode: f.new14.then_some(TextWrapMode::SplitWords),
        origin: f.new14.then_some(TextOrigin::MiddleCenter),
    }
}

/// UndertaleRoom.cs:2732-2758.
pub(super) fn g_text(gb: &mut Gb, f: F) {
    gb.s(S_INST);
    gb.i(1);
    gb.i(2);
    gb.i(3); // font id
    gb.f(1.0);
    gb.f(1.0);
    gb.f(0.0);
    gb.w(0xFFFFFFFF);
    gb.f(0.5);
    gb.f(0.25);
    gb.s(S_TEXT);
    gb.i(5); // alignment
    gb.f(0.0); // char spacing
    gb.f(1.0); // line spacing
    if f.new14 {
        gb.f(2.0); // paragraph spacing
    }
    gb.f(100.0);
    gb.f(50.0);
    gb.w(1); // wrap
    if f.new14 {
        gb.i(1); // wrap mode: split words
        gb.i(4); // origin: middle center
    }
}

/// The kinds of layer a fixture can contain.
#[derive(Clone)]
pub(super) enum LK {
    Path,
    Path2,
    Instances,
    /// Tiles layer: width, height, ids, and the golden of the data as the version
    /// stores it when compressed (hand-derived per case; ignored before 2024.2).
    Tiles(u32, u32, Vec<u32>, Vec<G>),
    Background,
    Assets,
    Effect,
}

fn effect_value() -> LayerEffect {
    LayerEffect {
        enabled: true,
        effect_type: Some(sr(S_EFFECT)),
        properties: vec![prop_value()],
    }
}

pub(super) fn layer_value(k: &LK, f: F) -> Layer {
    let data = match k {
        LK::Path => LayerData::Path,
        LK::Path2 => LayerData::Path2,
        LK::Instances => LayerData::Instances(vec![100000, 100001]),
        LK::Tiles(x, y, ids, _) => LayerData::Tiles(LayerTiles {
            background_id: 3,
            tiles_x: *x,
            tiles_y: *y,
            tile_data: ids.clone(),
        }),
        LK::Background => LayerData::Background(LayerBackground {
            visible: true,
            foreground: false,
            sprite_id: 4,
            tiled_horizontally: true,
            tiled_vertically: false,
            stretch: true,
            color: 0xFF000000,
            first_frame: 0.0,
            animation_speed: 1.0,
            animation_speed_type: AnimationSpeedType::Fps,
        }),
        LK::Assets => LayerData::Assets(LayerAssets {
            legacy_tiles: vec![tile_value()],
            sprites: vec![sprite_inst_value(AnimationSpeedType::Fps)],
            sequences: f.seq.then(|| vec![seq_inst_value()]),
            nine_slices: f
                .nine
                .then(|| vec![sprite_inst_value(AnimationSpeedType::FramesPerGameFrame)]),
            particle_systems: f.particles.then(|| vec![particle_value(f)]),
            text_items: f.text.then(|| vec![text_value(f)]),
        }),
        LK::Effect => {
            if f.effect {
                LayerData::Effect(None)
            } else {
                LayerData::Effect(Some(EffectData {
                    effect_type: Some(sr(S_EFFECT)),
                    properties: vec![prop_value()],
                }))
            }
        }
    };
    Layer {
        name: sr(S_LAYER),
        id: 7,
        depth: -100,
        x_offset: 1.5,
        y_offset: 2.5,
        h_speed: 0.5,
        v_speed: 0.25,
        visible: true,
        effect: f.effect.then(effect_value),
        data,
    }
}

/// UndertaleRoom.cs:1493-1523 and the data serializers.
pub(super) fn g_layer(gb: &mut Gb, k: &LK, f: F) {
    gb.s(S_LAYER);
    gb.w(7); // layer id
    gb.w(match k {
        LK::Path => 0,
        LK::Background => 1,
        LK::Instances => 2,
        LK::Assets => 3,
        LK::Tiles(..) => 4,
        LK::Effect => 6,
        LK::Path2 => 7,
    });
    gb.i(-100);
    gb.f(1.5);
    gb.f(2.5);
    gb.f(0.5);
    gb.f(0.25);
    gb.w(1); // visible
    if f.effect {
        gb.w(1); // effect enabled
        gb.s(S_EFFECT);
        gb.simple_list(1, |gb, _| g_prop(gb));
    }
    match k {
        LK::Path | LK::Path2 => {}
        // UndertaleRoom.cs:1622-1627
        LK::Instances => gb.simple_list(2, |gb, i| gb.w(100000 + i as u32)),
        // UndertaleRoom.cs:1720-1738
        LK::Tiles(x, y, ids, rle) => {
            gb.i(3); // background id
            gb.w(*x);
            gb.w(*y);
            if f.rle {
                gb.items.extend(rle.iter().copied());
                // An empty layer writes nothing, not even the alignment (:1905-1906).
                if f.align && !ids.is_empty() {
                    gb.align4();
                }
            } else {
                for id in ids {
                    gb.w(*id);
                }
            }
        }
        // UndertaleRoom.cs:2055-2067
        LK::Background => {
            gb.w(1); // visible
            gb.w(0); // foreground
            gb.i(4); // sprite id
            gb.w(1); // tiled horizontally
            gb.w(0); // tiled vertically
            gb.w(1); // stretch
            gb.w(0xFF000000);
            gb.f(0.0);
            gb.f(1.0);
            gb.w(0); // fps
        }
        // UndertaleRoom.cs:2118-2144: the pointers, then the lists in the same order.
        LK::Assets => {
            let legacy = gb.slot();
            let sprites = gb.slot();
            let seq = f.seq.then(|| gb.slot());
            let nine = f.nine.then(|| gb.slot());
            let particles = f.particles.then(|| gb.slot());
            let text = f.text.then(|| gb.slot());
            gb.fill(legacy);
            gb.ptr_list(1, |gb, _| g_tile(gb));
            gb.fill(sprites);
            gb.ptr_list(1, |gb, _| g_sprite_inst(gb, 0));
            if let Some(s) = seq {
                gb.fill(s);
                gb.ptr_list(1, |gb, _| g_seq_inst(gb));
            }
            if let Some(s) = nine {
                gb.fill(s);
                gb.ptr_list(1, |gb, _| g_sprite_inst(gb, 1));
            }
            if let Some(s) = particles {
                gb.fill(s);
                gb.ptr_list(1, |gb, _| g_particle(gb, f));
            }
            if let Some(s) = text {
                gb.fill(s);
                gb.ptr_list(1, |gb, _| g_text(gb, f));
            }
        }
        // UndertaleRoom.cs:2278-2284: nothing from 2022.1.
        LK::Effect => {
            if !f.effect {
                gb.s(S_EFFECT);
                gb.simple_list(1, |gb, _| g_prop(gb));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Rooms
// ---------------------------------------------------------------------------

pub(super) fn room_value(f: F, layers: &[LK]) -> RoomEntry {
    room_value_n(f, layers, 2)
}

pub(super) fn room_value_n(f: F, layers: &[LK], n_objects: i32) -> RoomEntry {
    RoomEntry {
        name: sr(S_ROOM),
        caption: (!f.gms2).then(|| sr(S_CAPTION)),
        width: 640,
        height: 480,
        speed: 30,
        persistent: false,
        background_color: 0x00FF8040,
        draw_background_color: true,
        creation_code_id: 12,
        flags: if f.gms2 { 0x20001 } else { 1 },
        backgrounds: vec![bg_value()],
        views: vec![view_value()],
        objects: (0..n_objects).map(|n| obj_value(n, f)).collect(),
        tiles: vec![tile_value()],
        instance_creation_order_ids: f.ico.then(|| vec![100000, 100001]),
        physics_world: false,
        physics_top: 0,
        physics_left: 0,
        physics_right: 1024,
        physics_bottom: 768,
        physics_gravity_x: 0.0,
        physics_gravity_y: 10.0,
        physics_pixels_to_meters: 0.1,
        layers: f
            .gms2
            .then(|| layers.iter().map(|k| layer_value(k, f)).collect()),
        sequences: f.seq.then(|| vec![3, -1]),
    }
}

/// UndertaleRoom.cs:301-353. `null_backgrounds` makes the backgrounds list hold one
/// null slot instead of its element (a pointer of 0 and no object).
pub(super) fn g_room(gb: &mut Gb, f: F, layers: &[LK], null_backgrounds: bool) {
    g_room_n(gb, f, layers, null_backgrounds, 2);
}

pub(super) fn g_room_n(gb: &mut Gb, f: F, layers: &[LK], null_backgrounds: bool, n_objects: usize) {
    gb.s(S_ROOM);
    if f.gms2 {
        gb.w(0); // caption
    } else {
        gb.s(S_CAPTION);
    }
    gb.w(640);
    gb.w(480);
    gb.w(30);
    gb.w(0); // persistent
    gb.w(0x00FF8040);
    gb.w(1); // draw background colour
    gb.i(12); // creation code
    gb.w(if f.gms2 { 0x20001 } else { 1 });
    let bgs = gb.slot();
    let views = gb.slot();
    let objs = gb.slot();
    let tiles = gb.slot();
    let ico = f.ico.then(|| gb.slot());
    gb.w(0); // world
    gb.w(0); // top
    gb.w(0); // left
    gb.w(1024); // right
    gb.w(768); // bottom
    gb.f(0.0);
    gb.f(10.0);
    gb.f(0.1);
    let layers_slot = f.gms2.then(|| gb.slot());
    let seq_slot = f.seq.then(|| gb.slot());
    gb.fill(bgs);
    if null_backgrounds {
        gb.w(1);
        gb.w(0);
    } else {
        gb.ptr_list(1, |gb, _| g_bg(gb));
    }
    gb.fill(views);
    gb.ptr_list(1, |gb, _| g_view(gb));
    gb.fill(objs);
    gb.ptr_list(n_objects, |gb, i| g_obj(gb, i as i32, f));
    gb.fill(tiles);
    gb.ptr_list(1, |gb, _| g_tile(gb));
    if let Some(s) = ico {
        gb.fill(s);
        gb.simple_list(2, |gb, i| gb.w(100000 + i as u32));
    }
    if let Some(s) = layers_slot {
        gb.fill(s);
        gb.ptr_list(layers.len(), |gb, i| g_layer(gb, &layers[i], f));
    }
    if let Some(s) = seq_slot {
        gb.fill(s);
        gb.simple_list(2, |gb, i| gb.i(if i == 0 { 3 } else { -1 }));
    }
}

/// A chunk of one room at offset 8.
pub(super) fn chunk_one(f: F, layers: &[LK]) -> Vec<G> {
    let mut gb = Gb::new();
    gb.w(1);
    let s = gb.slot();
    gb.fill(s);
    g_room(&mut gb, f, layers, false);
    gb.items
}

fn check_room(v: FormatVersion, f: F, layers: &[LK]) {
    let room = Room {
        rooms: vec![Some(room_value(f, layers))],
    };
    check(v, &room, &chunk_one(f, layers));
}

/// [1, 2, 3, 4] in 2 x 2, compressed: all four tiles differ, so one verbatim run of
/// 4 and then the padding run (UndertaleRoom.cs:1918-1982 traced by hand).
fn tiles_2x2_rle() -> Vec<G> {
    vec![
        G::B(4),
        G::W(1),
        G::W(2),
        G::W(3),
        G::W(4),
        G::B(0x81),
        G::W(0xFFFFFFFF),
    ]
}

fn all_layers() -> Vec<LK> {
    vec![
        LK::Path,
        LK::Instances,
        LK::Tiles(2, 2, vec![1, 2, 3, 4], tiles_2x2_rle()),
        LK::Background,
        LK::Assets,
        LK::Effect,
        LK::Path2,
    ]
}

// ---------------------------------------------------------------------------
// Layout by version family
// ---------------------------------------------------------------------------

#[test]
fn room_studio1_bytecode15() {
    // Studio 1: no layers, no sequences, no pre-create code (bytecode < 16).
    check_room(v_gms1(), F_GMS1, &[]);
}

#[test]
fn room_bytecode14_has_the_same_layout_as_15() {
    check_room(ver(14, 1, 0, 0, 200, Branch::Pre2022), F_GMS1, &[]);
}

#[test]
fn room_bytecode16_objects_have_pre_create_code() {
    check_room(ver(16, 1, 0, 0, 1539, Branch::Pre2022), f_bc16(), &[]);
}

#[test]
fn room_gms2_before_2_2_2_302() {
    // Layers, but no sequences list (needs 2.3), no image speed, and an assets layer
    // with just legacy tiles and sprites.
    check_room(v17(2, 0, 0, 0), f_20(), &all_layers());
}

#[test]
fn room_2_2_2_302_objects_have_image_speed() {
    check_room(v17(2, 2, 2, 302), f_2_2_2_302(), &all_layers());
}

#[test]
fn room_2_3_has_sequences_and_nine_slices() {
    check_room(v17(2, 3, 0, 0), f_23(), &all_layers());
    check_room(v17(2, 3, 1, 0), f_23(), &all_layers());
}

#[test]
fn room_2_3_2_drops_nine_slices() {
    check_room(v17(2, 3, 2, 0), f_232(), &all_layers());
    check_room(v17(2022, 0, 0, 0), f_232(), &all_layers());
}

#[test]
fn room_2022_1_layers_carry_effect_fields() {
    check_room(v17(2022, 1, 0, 0), f_2022_1(), &all_layers());
}

#[test]
fn room_2023_2_non_lts_has_particle_systems() {
    check_room(v17(2023, 2, 0, 0), f_2023_2(), &all_layers());
    // The LTS branch of the same number lacks them (IsNonLTSVersionAtLeast).
    check_room(
        ver(17, 2023, 2, 0, 0, Branch::Lts2022),
        F {
            particles: false,
            ..f_2023_2()
        },
        &all_layers(),
    );
}

/// The compressed tile data of the cases below, derived by running the loop of
/// `WriteCompressedTileData` (UndertaleRoom.cs:1903-1988) by hand.
type RleCase = (u32, u32, Vec<u32>, Vec<G>);

fn rle_cases() -> Vec<RleCase> {
    let mut cases: Vec<RleCase> = vec![
        // [1,1,1,1, 2,3,3,4] in 4 x 2: repeat 4 of 1; verbatim 2; repeat 2 of 3;
        // verbatim 4, then the two padding tiles because the last two tiles differ
        // (:1860-1891).
        (
            4,
            2,
            vec![1, 1, 1, 1, 2, 3, 3, 4],
            vec![
                G::B(0x83),
                G::W(1),
                G::B(0x01),
                G::W(2),
                G::B(0x81),
                G::W(3),
                G::B(0x01),
                G::W(4),
                G::B(0x81),
                G::W(0xFFFFFFFF),
            ],
        ),
        // [5,5] in 2 x 1: one repeat run, no padding because the last two tiles are equal.
        (2, 1, vec![5, 5], vec![G::B(0x81), G::W(5)]),
        // One tile: verbatim 1, then the padding run.
        (
            1,
            1,
            vec![9],
            vec![G::B(0x01), G::W(9), G::B(0x81), G::W(0xFFFFFFFF)],
        ),
        // 130 equal tiles in 130 x 1: a repeat run is split at 128 (:1957-1964).
        (
            130,
            1,
            vec![7; 130],
            vec![G::B(0xFF), G::W(7), G::B(0x81), G::W(7)],
        ),
        // An empty layer writes nothing at all (:1905-1906).
        (0, 0, vec![], vec![]),
    ];
    // 130 distinct tiles in 13 x 10: the verbatim run is split at 127 (:1941-1953),
    // then the padding run.
    let ids: Vec<u32> = (0..130).map(|k| 10 + k).collect();
    let mut rle = vec![G::B(127)];
    rle.extend(ids[..127].iter().map(|&t| G::W(t)));
    rle.push(G::B(3));
    rle.extend(ids[127..].iter().map(|&t| G::W(t)));
    rle.extend([G::B(0x81), G::W(0xFFFFFFFF)]);
    cases.push((13, 10, ids, rle));
    cases
}

#[test]
fn room_2024_2_compresses_tile_data_without_alignment() {
    for (x, y, ids, rle) in rle_cases() {
        let layers = [LK::Tiles(x, y, ids, rle)];
        check_room(v17(2024, 2, 0, 0), f_2024_2(), &layers);
    }
}

#[test]
fn room_2024_4_aligns_the_end_of_tile_data() {
    for (x, y, ids, rle) in rle_cases() {
        let layers = [LK::Tiles(x, y, ids, rle)];
        check_room(v17(2024, 4, 0, 0), f_2024_4(), &layers);
    }
}

#[test]
fn room_before_2024_2_stores_tile_ids_plainly() {
    let layers = [LK::Tiles(3, 2, vec![1, 2, 3, 4, 5, 6], vec![])];
    check_room(v17(2023, 2, 0, 0), f_2023_2(), &layers);
    // Plain data for an empty layer is empty too.
    check_room(
        v17(2023, 2, 0, 0),
        f_2023_2(),
        &[LK::Tiles(0, 0, vec![], vec![])],
    );
}

#[test]
fn room_2024_6_assets_layers_have_text_items() {
    check_room(v17(2024, 6, 0, 0), f_2024_6(), &all_layers());
}

#[test]
fn room_2024_13_has_instance_creation_order_ids() {
    check_room(v17(2024, 13, 0, 0), f_2024_13(), &all_layers());
}

#[test]
fn room_2024_14_extends_particles_and_text_items() {
    check_room(v17(2024, 14, 0, 0), f_2024_14(), &all_layers());
}

#[test]
fn room_null_slots_are_none_and_write_nothing() {
    let f = f_2024_6();
    let mut gb = Gb::new();
    gb.w(3);
    gb.w(0);
    let s = gb.slot();
    gb.w(0);
    gb.fill(s);
    g_room(&mut gb, f, &[], false);
    let room = Room {
        rooms: vec![None, Some(room_value(f, &[])), None],
    };
    check(v17(2024, 11, 0, 0), &room, &gb.items);
}

#[test]
fn room_empty_chunk() {
    check(v_gms1(), &Room { rooms: vec![] }, &[G::W(0)]);
}

#[test]
fn room_two_rooms_back_to_back() {
    let f = F_GMS1;
    let mut gb = Gb::new();
    gb.w(2);
    let s0 = gb.slot();
    let s1 = gb.slot();
    gb.fill(s0);
    g_room(&mut gb, f, &[], false);
    gb.fill(s1);
    g_room(&mut gb, f, &[], false);
    let room = Room {
        rooms: vec![Some(room_value(f, &[])), Some(room_value(f, &[]))],
    };
    check(v_gms1(), &room, &gb.items);
}

#[test]
fn room_keeps_the_stored_background_colour_bits() {
    // UMT forces alpha 255 on read and clears it on write (UndertaleRoom.cs:309, 364);
    // the field keeps what is stored, so a stored alpha survives.
    let mut room = room_value(F_GMS1, &[]);
    room.background_color = 0xFF102030;
    let mut items = chunk_one(F_GMS1, &[]);
    // header: name, caption, width, height, speed, persistent, then the colour.
    items[2 + 6] = G::W(0xFF102030);
    check(
        v_gms1(),
        &Room {
            rooms: vec![Some(room)],
        },
        &items,
    );
}

// ---------------------------------------------------------------------------
// Refusals
// ---------------------------------------------------------------------------

#[test]
fn room_refuses_an_unknown_layer_type() {
    // Layer type 5 is not a LayerType (UndertaleRoom.cs:1382-1416, 1556).
    let f = f_2023_2();
    let mut items = chunk_one(f, &[LK::Path]);
    let at = items
        .iter()
        .position(|g| matches!(g, G::S(n) if *n == S_LAYER))
        .unwrap();
    items[at + 2] = G::W(5);
    assert_unsupported::<Room>(v17(2023, 2, 0, 0), &items, "layer type 5");
}

#[test]
fn room_refuses_null_pointers_in_nested_lists() {
    let f = f_20();
    let mut gb = Gb::new();
    gb.w(1);
    let s = gb.slot();
    gb.fill(s);
    g_room(&mut gb, f, &[], true);
    assert_unsupported::<Room>(v17(2, 0, 0, 0), &gb.items, "null pointer in slot 0");
}

#[test]
fn room_refuses_a_null_list_pointer() {
    // The views pointer of the room header: word 11 of the room (chunk word 2 + 11).
    let mut items = chunk_one(F_GMS1, &[]);
    items[2 + 11] = G::W(0);
    assert_unsupported::<Room>(v_gms1(), &items, "null list pointer");
}

#[test]
fn room_refuses_lists_that_are_not_where_the_layout_puts_them() {
    let mut items = chunk_one(F_GMS1, &[]);
    // Backgrounds pointer (room word 10) one word too far.
    items[2 + 10] = G::P(8 + 4 * 15);
    assert_parse_err::<Room>(v_gms1(), &items, "does not point at the next object");
}

#[test]
fn room_refuses_bad_booleans_and_ids() {
    let mut items = chunk_one(F_GMS1, &[]);
    items[2 + 5] = G::W(2); // persistent
    assert_parse_err::<Room>(v_gms1(), &items, "boolean");
    let mut items = chunk_one(F_GMS1, &[]);
    items[2 + 8] = G::I(-3); // creation code id
    assert_parse_err::<Room>(v_gms1(), &items, "resource id -3");
}

#[test]
fn room_refuses_compressed_tile_runs_that_overrun_the_layer() {
    let f = f_2024_2();
    // 2 x 1 layer whose single repeat run claims 4 tiles.
    let layers = [LK::Tiles(2, 1, vec![5, 5], vec![G::B(0x83), G::W(5)])];
    let items = chunk_one(f, &layers);
    assert_parse_err::<Room>(v17(2024, 2, 0, 0), &items, "overruns");
}

#[test]
fn room_refuses_a_wrong_padding_run() {
    let f = f_2024_2();
    // One tile followed by something other than the 0x81 / -1 run.
    let layers = [LK::Tiles(
        1,
        1,
        vec![9],
        vec![G::B(0x01), G::W(9), G::B(0x82), G::W(0xFFFFFFFF)],
    )];
    let items = chunk_one(f, &layers);
    assert_parse_err::<Room>(v17(2024, 2, 0, 0), &items, "padding run");
    let layers = [LK::Tiles(
        1,
        1,
        vec![9],
        vec![G::B(0x01), G::W(9), G::B(0x81), G::W(0)],
    )];
    let items = chunk_one(f, &layers);
    assert_parse_err::<Room>(v17(2024, 2, 0, 0), &items, "padding tile");
}

#[test]
fn room_refuses_compressed_layers_with_one_empty_dimension() {
    // UndertaleModTool indexes TileData[y][x] on an empty row and cannot read this
    // (UndertaleRoom.cs:1812-1858).
    let f = f_2024_2();
    let layers = [LK::Tiles(0, 3, vec![], vec![])];
    let items = chunk_one(f, &layers);
    assert_unsupported::<Room>(v17(2024, 2, 0, 0), &items, "empty dimension");
}

#[test]
fn room_refuses_non_zero_alignment_padding() {
    let f = f_2024_4();
    // Two tiles written as one repeat run end 1 byte past a word boundary of the
    // chunk: 0x81 + 4 bytes = 5 bytes, so 3 padding bytes follow.
    let layers = [LK::Tiles(2, 1, vec![5, 5], vec![G::B(0x81), G::W(5)])];
    let mut items = chunk_one(f, &layers);
    let at = items.iter().position(|g| matches!(g, G::B(0x81))).unwrap();
    // items: B(0x81), W(5), B(0), B(0), B(0) ...
    assert!(matches!(items[at + 2], G::B(0)));
    items[at + 2] = G::B(1);
    assert_parse_err::<Room>(v17(2024, 4, 0, 0), &items, "alignment padding");
}

#[test]
fn room_serialize_checks_version_gating_and_shapes() {
    let f = f_2023_2();
    let room = |f: F| Room {
        rooms: vec![Some(room_value(f, &[LK::Assets]))],
    };
    // A field set for a version that does not have it, or missing for one that does.
    assert!(serialize(v17(2022, 1, 0, 0), &room(f)).is_err()); // particle systems before 2023.2
    assert!(serialize(v17(2023, 2, 0, 0), &room(f_2022_1())).is_err()); // particles missing
    assert!(serialize(v_gms1(), &room(f_2022_1())).is_err()); // layers in a Studio 1 file
    assert!(serialize(v17(2, 3, 0, 0), &room(f_20())).is_err()); // sequences missing
                                                                 // Tile data that does not fill the layer.
    let mut bad = room_value(f, &[LK::Tiles(2, 2, vec![1, 2, 3, 4], vec![])]);
    if let Some(layers) = bad.layers.as_mut() {
        if let LayerData::Tiles(t) = &mut layers[0].data {
            t.tile_data.pop();
        }
    }
    assert!(serialize(
        v17(2023, 2, 0, 0),
        &Room {
            rooms: vec![Some(bad)]
        }
    )
    .is_err());
}

// ---------------------------------------------------------------------------
// Version probes
// ---------------------------------------------------------------------------

#[test]
fn room_probe_image_speed() {
    // UndertaleChunks.cs:1481-1532: object records 48 bytes apart mean image speed and
    // index are present. With bytecode 17 (pre-create code) that is 36 + 4 + 8.
    let with_image = chunk_one(f_2_2_2_302(), &[]);
    let v = detect::<Room>(v17(2, 0, 0, 0), &with_image);
    assert_eq!(runtime(v), (2, 2, 2, 302));
    // 40 bytes apart: nothing found.
    let without = chunk_one(f_20(), &[]);
    let v = detect::<Room>(v17(2, 0, 0, 0), &without);
    assert_eq!(runtime(v), (2, 0, 0, 0));
    // Not run for Studio 1 files or once the version is known.
    let v = detect::<Room>(v_gms1(), &chunk_one(F_GMS1, &[]));
    assert_eq!(runtime(v), (1, 0, 0, 1539));
}

#[test]
fn room_probe_image_speed_with_a_single_object_uses_the_tile_list() {
    // With one object the second pointer is the tile list's, which starts right
    // after it (UndertaleChunks.cs:1513-1516).
    let f = f_2_2_2_302();
    let mut gb = Gb::new();
    gb.w(1);
    let s = gb.slot();
    gb.fill(s);
    g_room_n(&mut gb, f, &[], false, 1);
    let v = detect::<Room>(v17(2, 0, 0, 0), &gb.items);
    assert_eq!(runtime(v), (2, 2, 2, 302));
    // And without image fields the distance is 40.
    let mut gb = Gb::new();
    gb.w(1);
    let s = gb.slot();
    gb.fill(s);
    g_room_n(&mut gb, f_20(), &[], false, 1);
    let v = detect::<Room>(v17(2, 0, 0, 0), &gb.items);
    assert_eq!(runtime(v), (2, 0, 0, 0));
}

#[test]
fn room_probe_image_speed_skips_rooms_without_objects() {
    // UndertaleChunks.cs:1505-1509: a room without objects is passed over.
    let f = f_2_2_2_302();
    let mut gb = Gb::new();
    gb.w(2);
    let s0 = gb.slot();
    let s1 = gb.slot();
    gb.fill(s0);
    g_room_n(&mut gb, f, &[], false, 0);
    gb.fill(s1);
    g_room_n(&mut gb, f, &[], false, 2);
    let v = detect::<Room>(v17(2, 0, 0, 0), &gb.items);
    assert_eq!(runtime(v), (2, 2, 2, 302));
}

/// Probe `kind` under both layouts: the 2022.1 layout must raise 2.3 to 2022.1, the
/// older one must not (UndertaleChunks.cs:1391-1478).
fn effect_probe(kind: LK, name: &str) {
    let start = v17(2, 3, 2, 0);
    let older = detect::<Room>(start, &chunk_one(f_232(), std::slice::from_ref(&kind)));
    assert_eq!(runtime(older), (2, 3, 2, 0), "{name}: older layout");
    let newer = detect::<Room>(start, &chunk_one(f_2022_1(), std::slice::from_ref(&kind)));
    assert_eq!(runtime(newer), (2022, 1, 0, 0), "{name}: 2022.1 layout");
}

#[test]
fn room_probe_effect_data_per_layer_type() {
    effect_probe(LK::Background, "background");
    effect_probe(LK::Instances, "instances");
    effect_probe(LK::Tiles(2, 2, vec![1, 2, 3, 4], vec![]), "tiles");
    effect_probe(LK::Effect, "effect");
}

#[test]
fn room_probe_effect_data_assets_layer() {
    // 2.3.0 assets layer: 4 pointers (legacy, sprites, sequences, nine slices), so the
    // first list starts 12 bytes after the position the probe reaches (:1453).
    let older = detect::<Room>(v17(2, 3, 0, 0), &chunk_one(f_23(), &[LK::Assets]));
    assert_eq!(runtime(older), (2, 3, 0, 0));
    // 2.3.2 has 3 pointers: 8 bytes.
    let older = detect::<Room>(v17(2, 3, 2, 0), &chunk_one(f_232(), &[LK::Assets]));
    assert_eq!(runtime(older), (2, 3, 2, 0));
    let newer = detect::<Room>(v17(2, 3, 2, 0), &chunk_one(f_2022_1(), &[LK::Assets]));
    assert_eq!(runtime(newer), (2022, 1, 0, 0));
}

#[test]
fn room_probe_effect_data_ignores_path_layers_and_skips_when_known() {
    // Path layers say nothing (:1435-1436); the probe moves on to the next room and,
    // finding none, leaves the version alone.
    let v = detect::<Room>(v17(2, 3, 2, 0), &chunk_one(f_2022_1(), &[LK::Path]));
    assert_eq!(runtime(v), (2, 3, 2, 0));
    // Not run before 2.3 or from 2022.1.
    let v = detect::<Room>(v17(2022, 1, 0, 0), &chunk_one(f_2022_1(), &[LK::Instances]));
    assert_eq!(runtime(v), (2022, 1, 0, 0));
}

#[test]
fn room_probe_tile_compression() {
    // 2023.2 with plain tile data: the length check passes, nothing changes
    // (UndertaleChunks.cs:1609-1616).
    let plain = chunk_one(f_2023_2(), &[LK::Tiles(2, 2, vec![1, 2, 3, 4], vec![])]);
    let v = detect::<Room>(v17(2023, 2, 0, 0), &plain);
    assert_eq!(runtime(v), (2023, 2, 0, 0));
    // Compressed data does not have w*h*4 bytes: 2024.2 is detected, and since no
    // layer is "not aligned" the same probe then settles on 2024.4 (:1620-1625).
    // (The alignment test compares the address of the layer's pointer slot, which is
    // always 4-aligned, so it never finds a misaligned layer.)
    let rle = rle_cases().remove(0);
    let compressed = chunk_one(f_2024_4(), &[LK::Tiles(rle.0, rle.1, rle.2, rle.3)]);
    let v = detect::<Room>(v17(2023, 2, 0, 0), &compressed);
    assert_eq!(runtime(v), (2024, 4, 0, 0));
    // A room without layers while the version is already 2024.2: settles on 2024.4.
    let v = detect::<Room>(v17(2024, 2, 0, 0), &chunk_one(f_2024_2(), &[]));
    assert_eq!(runtime(v), (2024, 4, 0, 0));
    // Not run before 2023.2 or from 2024.4.
    let v = detect::<Room>(v17(2022, 1, 0, 0), &chunk_one(f_2022_1(), &[]));
    assert_eq!(runtime(v), (2022, 1, 0, 0));
    let v = detect::<Room>(v17(2024, 4, 0, 0), &chunk_one(f_2024_4(), &[]));
    assert_eq!(runtime(v), (2024, 4, 0, 0));
}

#[test]
fn room_probe_text_items_in_assets_layers() {
    // An assets layer with the extra text item pointer: the first list starts after
    // more pointers than the version accounts for, so it is 2024.6 or later
    // (UndertaleRoom.cs:2199-2200, 2162-2163).
    let v = detect::<Room>(v17(2023, 2, 0, 0), &chunk_one(f_2024_6(), &[LK::Assets]));
    assert_eq!(runtime(v), (2024, 6, 0, 0));
    // The layout of 2023.2 raises nothing.
    let v = detect::<Room>(v17(2023, 2, 0, 0), &chunk_one(f_2023_2(), &[LK::Assets]));
    assert_eq!(runtime(v), (2023, 2, 0, 0));
    // On the LTS branch of the same version the particle pointer is absent as well.
    let lts = ver(17, 2023, 2, 0, 0, Branch::Lts2022);
    let v = detect::<Room>(
        lts,
        &chunk_one(
            F {
                particles: false,
                ..f_2024_6()
            },
            &[LK::Assets],
        ),
    );
    assert_eq!(runtime(v), (2024, 6, 0, 0));
}

#[test]
fn room_null_pointers_mean_2024_11() {
    // A null room slot (UndertaleLists.cs:606-612).
    let mut gb = Gb::new();
    gb.w(2);
    gb.w(0);
    let s = gb.slot();
    gb.fill(s);
    g_room(&mut gb, f_2022_1(), &[], false);
    // 2022.5: the three CheckFor... probes are skipped, as they are on every version
    // where null slots can occur (they would read the null room's pointer).
    let v = detect::<Room>(v17(2022, 5, 0, 0), &gb.items);
    assert_eq!(runtime(v), (2024, 11, 0, 0));
}
