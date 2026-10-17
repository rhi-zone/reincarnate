//! UILR fixtures. The goldens follow `UndertaleUINode.Serialize`
//! (Models/UndertaleUINode.cs:27-57) and the node data serializers.

use super::room::*;
use super::*;
use datawin::chunks::room::AnimationSpeedType;
use datawin::chunks::uilr::*;

fn fv(value: f32, unit: FlexUnit) -> FlexValue {
    FlexValue { value, unit }
}

fn flex_value() -> FlexProperties {
    FlexProperties {
        align_items: Alignment::Center,
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        align_content: Alignment::SpaceBetween,
        gap_row: 1.5,
        gap_column: 2.5,
        padding_left: fv(4.0, FlexUnit::Point),
        padding_right: fv(5.0, FlexUnit::Percent),
        padding_top: fv(0.0, FlexUnit::Auto),
        padding_bottom: fv(0.0, FlexUnit::Undefined),
        justify_content: Justify::SpaceEvenly,
        layout_direction: LayoutDirection::Rtl,
    }
}

/// `IUndertaleFlexProperties.Serialize` (UndertaleUINode.cs:341-355): 16 words.
fn g_flex(gb: &mut Gb) {
    gb.i(2); // align items: center
    gb.i(2); // direction: row
    gb.i(1); // wrap
    gb.i(6); // align content: space between
    gb.f(1.5);
    gb.f(2.5);
    gb.f(4.0);
    gb.i(1); // point
    gb.f(5.0);
    gb.i(2); // percent
    gb.f(0.0);
    gb.i(3); // auto
    gb.f(0.0);
    gb.i(0); // undefined
    gb.i(5); // justify: space evenly
    gb.i(2); // layout direction: rtl
}

fn flex_instance() -> FlexInstanceProperties {
    FlexInstanceProperties {
        visible: true,
        anchor: 3,
        stretch_width: true,
        stretch_height: false,
        tile_h: true,
        tile_v: false,
        keep_aspect: true,
    }
}

/// `IUndertaleFlexInstanceProperties.Serialize` (UndertaleUINode.cs:427-436): 7 words.
fn g_flex_instance(gb: &mut Gb) {
    gb.w(1);
    gb.i(3);
    gb.w(1);
    gb.w(0);
    gb.w(1);
    gb.w(0);
    gb.w(1);
}

/// A node: `i32 type`, a pointer to the data, the children (an inline pointer list for
/// containers, `0` otherwise), then the data (UndertaleUINode.cs:27-57).
type EachChild<'a> = &'a dyn Fn(&mut Gb, usize);

fn g_node(gb: &mut Gb, type_id: i32, children: Option<(usize, EachChild)>, data: &dyn Fn(&mut Gb)) {
    gb.i(type_id);
    let slot = gb.slot();
    match children {
        Some((n, each)) => gb.ptr_list(n, |gb, i| each(gb, i)),
        None => gb.w(0),
    }
    gb.fill(slot);
    data(gb);
}

fn panel_value(children: Vec<UiNode>) -> UiFlexPanel {
    UiFlexPanel {
        name: sr(S_LAYER),
        width: fv(100.0, FlexUnit::Point),
        height: fv(50.0, FlexUnit::Percent),
        minimum_width: fv(1.0, FlexUnit::Point),
        minimum_height: fv(2.0, FlexUnit::Point),
        maximum_width: fv(3.0, FlexUnit::Point),
        maximum_height: fv(4.0, FlexUnit::Point),
        offset_left: fv(5.0, FlexUnit::Point),
        offset_right: fv(6.0, FlexUnit::Point),
        offset_top: fv(7.0, FlexUnit::Point),
        offset_bottom: fv(8.0, FlexUnit::Point),
        clips_contents: true,
        position_type: PositionType::Absolute,
        align_self: Alignment::FlexEnd,
        margin_left: fv(9.0, FlexUnit::Point),
        margin_right: fv(10.0, FlexUnit::Point),
        margin_top: fv(11.0, FlexUnit::Point),
        margin_bottom: fv(12.0, FlexUnit::Auto),
        flex_grow: 1.0,
        flex_shrink: 0.5,
        flex: flex_value(),
        children,
    }
}

/// `UndertaleUIFlexPanel.Serialize` (UndertaleUINode.cs:684-707).
fn g_panel_data(gb: &mut Gb) {
    gb.s(S_LAYER);
    for (v, unit) in [
        (100.0, 1),
        (50.0, 2),
        (1.0, 1),
        (2.0, 1),
        (3.0, 1),
        (4.0, 1),
        (5.0, 1),
        (6.0, 1),
        (7.0, 1),
        (8.0, 1),
    ] {
        gb.f(v);
        gb.i(unit);
    }
    gb.w(1); // clips contents
    gb.i(2); // position type: absolute
    gb.i(3); // align self: flex end
    for (v, unit) in [(9.0, 1), (10.0, 1), (11.0, 1), (12.0, 3)] {
        gb.f(v);
        gb.i(unit);
    }
    gb.f(1.0);
    gb.f(0.5);
    g_flex(gb);
}

fn sprite_node() -> UiNode {
    UiNode {
        data: UiNodeData::SpriteInstance(UiSpriteInstance {
            instance: sprite_inst_value(AnimationSpeedType::Fps),
            flex: flex_instance(),
        }),
    }
}

fn g_sprite_node(gb: &mut Gb) {
    g_node(gb, 5, None, &|gb| {
        g_sprite_inst(gb, 0);
        g_flex_instance(gb);
    });
}

/// The tree of the main fixture: a layer holding a flex panel (which holds a sprite
/// instance), a game object, a sequence instance, a sprite instance, a text item
/// instance and an effect layer.
fn tree_value(f: F) -> UiNode {
    UiNode {
        data: UiNodeData::Layer(UiLayer {
            name: sr(S_LAYER),
            draw_space: DrawSpace::Gui,
            visible: true,
            flex: flex_value(),
            children: vec![
                UiNode {
                    data: UiNodeData::FlexPanel(panel_value(vec![sprite_node()])),
                },
                UiNode {
                    data: UiNodeData::GameObject(UiGameObject {
                        object: obj_value(1, f),
                        flex: flex_instance(),
                    }),
                },
                UiNode {
                    data: UiNodeData::SequenceInstance(UiSequenceInstance {
                        instance: seq_inst_value(),
                        flex: flex_instance(),
                    }),
                },
                sprite_node(),
                UiNode {
                    data: UiNodeData::TextItemInstance(UiTextItemInstance {
                        instance: text_value(f),
                        flex: flex_instance(),
                    }),
                },
                UiNode {
                    data: UiNodeData::EffectLayer(UiEffectLayer {
                        enabled: true,
                        effect_type: Some(sr(S_EFFECT)),
                        properties: vec![prop_value()],
                    }),
                },
            ],
        }),
    }
}

fn g_tree(gb: &mut Gb, f: F) {
    g_node(
        gb,
        0,
        Some((6, &|gb, i| match i {
            0 => g_node(gb, 1, Some((1, &|gb, _| g_sprite_node(gb))), &g_panel_data),
            1 => g_node(gb, 3, None, &|gb| {
                g_obj(gb, 1, f);
                g_flex_instance(gb);
            }),
            2 => g_node(gb, 4, None, &|gb| {
                g_seq_inst(gb);
                g_flex_instance(gb);
            }),
            3 => g_sprite_node(gb),
            4 => g_node(gb, 6, None, &|gb| {
                g_text(gb, f);
                g_flex_instance(gb);
            }),
            // UndertaleUINode.cs:956-961: enabled, effect type, a *pointer list* of properties.
            _ => g_node(gb, 7, None, &|gb| {
                gb.w(1);
                gb.s(S_EFFECT);
                gb.ptr_list(1, |gb, _| g_prop(gb));
            }),
        })),
        &|gb| {
            // UndertaleUILayer.Serialize (UndertaleUINode.cs:543-549).
            gb.s(S_LAYER);
            gb.i(1); // draw space: gui
            gb.w(1); // visible
            g_flex(gb);
        },
    );
}

/// A chunk with one root at offset 8.
fn chunk_with_tree(f: F) -> Vec<G> {
    let mut gb = Gb::new();
    gb.w(1);
    let s = gb.slot();
    gb.fill(s);
    g_tree(&mut gb, f);
    gb.items
}

#[test]
fn uilr_every_node_type() {
    // UILR only exists from 2024.13, where objects have pre-create code and image
    // speed and text items have no 2024.14 fields.
    let f = f_2024_13();
    let uilr = Uilr {
        roots: vec![Some(tree_value(f))],
    };
    check(v17(2024, 13, 0, 0), &uilr, &chunk_with_tree(f));
}

#[test]
fn uilr_2024_14_text_items_have_the_new_fields() {
    let f = f_2024_14();
    let uilr = Uilr {
        roots: vec![Some(tree_value(f))],
    };
    check(v17(2024, 14, 0, 0), &uilr, &chunk_with_tree(f));
}

#[test]
fn uilr_empty_chunk_and_null_roots() {
    check(v17(2024, 13, 0, 0), &Uilr { roots: vec![] }, &[G::W(0)]);
    let f = f_2024_13();
    let mut gb = Gb::new();
    gb.w(3);
    gb.w(0);
    let s = gb.slot();
    gb.w(0);
    gb.fill(s);
    g_tree(&mut gb, f);
    let uilr = Uilr {
        roots: vec![None, Some(tree_value(f)), None],
    };
    check(v17(2024, 13, 0, 0), &uilr, &gb.items);
}

#[test]
fn uilr_two_roots_back_to_back() {
    let f = f_2024_13();
    let mut gb = Gb::new();
    gb.w(2);
    let s0 = gb.slot();
    let s1 = gb.slot();
    gb.fill(s0);
    g_sprite_node(&mut gb);
    gb.fill(s1);
    g_tree(&mut gb, f);
    let uilr = Uilr {
        roots: vec![Some(sprite_node()), Some(tree_value(f))],
    };
    check(v17(2024, 13, 0, 0), &uilr, &gb.items);
}

#[test]
fn uilr_refuses_unknown_node_types() {
    // Type 2 and 8 are not in UndertaleUINode.cs:64-74.
    for bad in [2, 8, -1] {
        let mut items = chunk_with_tree(f_2024_13());
        items[2] = G::I(bad);
        // The container path would read children first for 0/1 only; the others fail
        // on the type itself.
        match parse_golden::<Uilr>(v17(2024, 13, 0, 0), &items) {
            Err(Error::Unsupported { message, .. }) => {
                assert!(message.contains("unknown UI node type"), "{message}")
            }
            other => panic!("type {bad}: expected Unsupported, got {other:?}"),
        }
    }
}

#[test]
fn uilr_refuses_a_leaf_with_children() {
    // A sprite instance root whose child count is not 0 (UndertaleUINode.cs:84-91).
    let mut gb = Gb::new();
    gb.w(1);
    let s = gb.slot();
    gb.fill(s);
    g_sprite_node(&mut gb);
    let mut items = gb.items;
    // root: [I(5)][P][W(0)] at items 2, 3, 4.
    items[4] = G::W(1);
    assert_parse_err::<Uilr>(v17(2024, 13, 0, 0), &items, "child count of a leaf");
}

#[test]
fn uilr_refuses_a_data_pointer_that_is_not_after_the_children() {
    let mut gb = Gb::new();
    gb.w(1);
    let s = gb.slot();
    gb.fill(s);
    g_sprite_node(&mut gb);
    let mut items = gb.items;
    items[3] = G::P(8 + 16);
    assert_parse_err::<Uilr>(
        v17(2024, 13, 0, 0),
        &items,
        "does not point at the next object",
    );
}

#[test]
fn uilr_refuses_undefined_enum_values_and_booleans() {
    let f = f_2024_13();
    // Draw space 3 is neither GUI (1) nor View (2): root data word 1.
    let items = chunk_with_tree(f);
    let data = items
        .iter()
        .position(|g| matches!(g, G::S(n) if *n == S_LAYER))
        .unwrap();
    // The first S_LAYER in the chunk is the root layer's name (data comes after the
    // children, so look for the last occurrence of the layer data instead).
    let last = items
        .iter()
        .rposition(|g| matches!(g, G::S(n) if *n == S_LAYER))
        .unwrap();
    let _ = data;
    let mut bad = items.clone();
    bad[last + 1] = G::I(3);
    assert_parse_err::<Uilr>(v17(2024, 13, 0, 0), &bad, "DrawSpace");
    let mut bad = items.clone();
    bad[last + 2] = G::W(2);
    assert_parse_err::<Uilr>(v17(2024, 13, 0, 0), &bad, "boolean");
}

#[test]
fn uilr_serialize_checks_version_gating() {
    // A text item with the 2024.14 fields set, written as 2024.13.
    let uilr = Uilr {
        roots: vec![Some(tree_value(f_2024_14()))],
    };
    assert!(serialize(v17(2024, 13, 0, 0), &uilr).is_err());
    let uilr = Uilr {
        roots: vec![Some(tree_value(f_2024_13()))],
    };
    assert!(serialize(v17(2024, 14, 0, 0), &uilr).is_err());
}

#[test]
fn uilr_refuses_null_pointers_in_child_lists() {
    // The first child pointer of the root layer: chunk words [count, ptr], then the
    // root's [type, data pointer, child count, child pointers...].
    let mut items = chunk_with_tree(f_2024_13());
    assert!(
        matches!(items[5], G::P(_)),
        "fixture index is off: {:?}",
        items[5]
    );
    items[5] = G::W(0);
    assert_unsupported::<Uilr>(v17(2024, 13, 0, 0), &items, "null pointer in slot 0");
}
