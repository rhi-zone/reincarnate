//! UILR chunk: the UI layers (GameMaker 2024.13+).
//!
//! Layout: `UndertaleChunkUILR` (UndertaleChunks.cs:1633-1636) over
//! `UndertaleListChunk<UndertaleUIRootNode>` (UndertaleChunkTypes.cs:221-255), so the
//! chunk is an `UndertalePointerList` of root nodes (UndertaleLists.cs:398-686).
//! A node (`UndertaleUINode`, Models/UndertaleUINode.cs:19-137) is
//! `i32 type`, `u32 pointer to the node data`, the child list, then the node data:
//!
//! * containers (types 0 and 1) write their children as an inline pointer list
//!   (`container.Children.Serialize`, UndertaleUINode.cs:46-49), each child a node;
//! * every other type writes `i32 0` in that place (UndertaleUINode.cs:50-53, 84-91).
//!
//! UMT realigns (with a warning) if the data pointer is not at the end of the child
//! list (UndertaleUINode.cs:94-98); here that is an error.
//!
//! The chunk has no version probes of its own. Its presence makes
//! [`crate::detect`] start at 2024.13, so the 2024.11 rule for null pointer slots
//! (UndertaleLists.cs:513-519, 606-612) can never change anything for it.
//!
//! UndertaleModTool citations in this crate refer to commit
//! f43e12c445c37d50dc6244caa12ccab232983f3f of UnderminersTeam/UndertaleModTool.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::room::{
    expect_at, finish_chunk, int_enum, parse_effect_property, parse_room_object,
    parse_sequence_instance, parse_sprite_instance, parse_text_item_instance, read_bool,
    read_nullable_ptr_list, read_opt_str, read_ptr_list, read_str, write_effect_property,
    write_ptr_list, write_room_object, write_sequence_instance, write_sprite_instance,
    write_text_item_instance, EffectProperty, RoomObject, SequenceInstance, Site, SpriteInstance,
    TextItemInstance,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

int_enum! {
    /// `UndertaleFlexValue.UnitKind` (UndertaleUINode.cs:166-172).
    pub enum FlexUnit: i32 {
        Undefined = 0,
        Point = 1,
        Percent = 2,
        Auto = 3,
    }
}

int_enum! {
    /// `IUndertaleFlexProperties.AlignmentKind` (UndertaleUINode.cs:221-232).
    pub enum Alignment: i32 {
        Auto = 0,
        FlexStart = 1,
        Center = 2,
        FlexEnd = 3,
        Stretch = 4,
        Baseline = 5,
        SpaceBetween = 6,
        SpaceAround = 7,
        SpaceEvenly = 8,
    }
}

int_enum! {
    /// `IUndertaleFlexProperties.FlexDirectionKind` (UndertaleUINode.cs:237-243).
    pub enum FlexDirection: i32 {
        Column = 0,
        ColumnReverse = 1,
        Row = 2,
        RowReverse = 3,
    }
}

int_enum! {
    /// `IUndertaleFlexProperties.WrapKind` (UndertaleUINode.cs:248-253).
    pub enum FlexWrap: i32 {
        NoWrap = 0,
        Wrap = 1,
        WrapReverse = 2,
    }
}

int_enum! {
    /// `IUndertaleFlexProperties.JustifyKind` (UndertaleUINode.cs:258-266).
    pub enum Justify: i32 {
        FlexStart = 0,
        Center = 1,
        FlexEnd = 2,
        SpaceBetween = 3,
        SpaceAround = 4,
        SpaceEvenly = 5,
    }
}

int_enum! {
    /// `IUndertaleFlexProperties.LayoutDirectionKind` (UndertaleUINode.cs:271-276).
    pub enum LayoutDirection: i32 {
        Inherit = 0,
        Ltr = 1,
        Rtl = 2,
    }
}

int_enum! {
    /// `UndertaleUILayer.DrawSpaceKind` (UndertaleUINode.cs:521-525).
    pub enum DrawSpace: i32 {
        Gui = 1,
        View = 2,
    }
}

int_enum! {
    /// `UndertaleUIFlexPanel.PositionTypeKind` (UndertaleUINode.cs:576-581).
    pub enum PositionType: i32 {
        Static = 0,
        Relative = 1,
        Absolute = 2,
    }
}

/// A float with its unit (`UndertaleFlexValue`, UndertaleUINode.cs:161-211).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlexValue {
    pub value: f32,
    pub unit: FlexUnit,
}

/// The flex layout properties of a container (`IUndertaleFlexProperties`,
/// UndertaleUINode.cs:216-381).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlexProperties {
    /// Alignment of child items along the cross axis.
    pub align_items: Alignment,
    /// Main direction that child items are laid out.
    pub flex_direction: FlexDirection,
    /// Wrapping type.
    pub flex_wrap: FlexWrap,
    /// Alignment of lines when items wrap.
    pub align_content: Alignment,
    /// Gap between rows of items.
    pub gap_row: f32,
    /// Gap between columns of items.
    pub gap_column: f32,
    pub padding_left: FlexValue,
    pub padding_right: FlexValue,
    pub padding_top: FlexValue,
    pub padding_bottom: FlexValue,
    /// Alignment of child items along the main axis.
    pub justify_content: Justify,
    /// Layout direction of the container.
    pub layout_direction: LayoutDirection,
}

/// The flex properties of an instance node (`IUndertaleFlexInstanceProperties`,
/// UndertaleUINode.cs:387-458).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlexInstanceProperties {
    pub visible: bool,
    /// Anchor of the instance's (0, 0) position, based on the container.
    pub anchor: i32,
    pub stretch_width: bool,
    pub stretch_height: bool,
    pub tile_h: bool,
    pub tile_v: bool,
    pub keep_aspect: bool,
}

/// A UI layer node, type 0 (`UndertaleUILayer`, UndertaleUINode.cs:516-566).
#[derive(Debug, Clone, PartialEq)]
pub struct UiLayer {
    pub name: StringRef,
    pub draw_space: DrawSpace,
    pub visible: bool,
    pub flex: FlexProperties,
    pub children: Vec<UiNode>,
}

/// A UI flex panel node, type 1 (`UndertaleUIFlexPanel`, UndertaleUINode.cs:571-741).
#[derive(Debug, Clone, PartialEq)]
pub struct UiFlexPanel {
    pub name: StringRef,
    pub width: FlexValue,
    pub height: FlexValue,
    pub minimum_width: FlexValue,
    pub minimum_height: FlexValue,
    pub maximum_width: FlexValue,
    pub maximum_height: FlexValue,
    pub offset_left: FlexValue,
    pub offset_right: FlexValue,
    pub offset_top: FlexValue,
    pub offset_bottom: FlexValue,
    pub clips_contents: bool,
    pub position_type: PositionType,
    pub align_self: Alignment,
    pub margin_left: FlexValue,
    pub margin_right: FlexValue,
    pub margin_top: FlexValue,
    pub margin_bottom: FlexValue,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex: FlexProperties,
    pub children: Vec<UiNode>,
}

/// A UI game object node, type 3 (`UndertaleUIGameObject`, UndertaleUINode.cs:746-789):
/// a room object plus flex instance properties.
#[derive(Debug, Clone, PartialEq)]
pub struct UiGameObject {
    pub object: RoomObject,
    pub flex: FlexInstanceProperties,
}

/// A UI sequence instance node, type 4 (`UndertaleUISequenceInstance`,
/// UndertaleUINode.cs:794-837).
#[derive(Debug, Clone, PartialEq)]
pub struct UiSequenceInstance {
    pub instance: SequenceInstance,
    pub flex: FlexInstanceProperties,
}

/// A UI sprite instance node, type 5 (`UndertaleUISpriteInstance`,
/// UndertaleUINode.cs:842-885).
#[derive(Debug, Clone, PartialEq)]
pub struct UiSpriteInstance {
    pub instance: SpriteInstance,
    pub flex: FlexInstanceProperties,
}

/// A UI text item instance node, type 6 (`UndertaleUITextItemInstance`,
/// UndertaleUINode.cs:890-933).
#[derive(Debug, Clone, PartialEq)]
pub struct UiTextItemInstance {
    pub instance: TextItemInstance,
    pub flex: FlexInstanceProperties,
}

/// A UI effect layer node, type 7 (`UndertaleUIEffectLayer`, UndertaleUINode.cs:938-977).
/// Its properties are a pointer list, unlike the simple lists of room layers.
#[derive(Debug, Clone, PartialEq)]
pub struct UiEffectLayer {
    pub enabled: bool,
    pub effect_type: Option<StringRef>,
    pub properties: Vec<EffectProperty>,
}

/// The node data and its type (the discriminator of UndertaleUINode.cs:30-40, 64-74).
#[derive(Debug, Clone, PartialEq)]
pub enum UiNodeData {
    Layer(UiLayer),
    FlexPanel(UiFlexPanel),
    GameObject(UiGameObject),
    SequenceInstance(UiSequenceInstance),
    SpriteInstance(UiSpriteInstance),
    TextItemInstance(UiTextItemInstance),
    EffectLayer(UiEffectLayer),
}

/// A UI node (`UndertaleUINode`, UndertaleUINode.cs:19-137).
#[derive(Debug, Clone, PartialEq)]
pub struct UiNode {
    pub data: UiNodeData,
}

/// Parsed UILR chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Uilr {
    /// The root nodes (`UndertaleUIRootNode`, which has the layout of a node);
    /// `None` is a removed root (a null pointer slot).
    pub roots: Vec<Option<UiNode>>,
}

fn site(what: &'static str) -> Site {
    Site {
        chunk: "UILR",
        what,
    }
}

fn parse_flex_value(c: &mut Cursor) -> Result<FlexValue> {
    Ok(FlexValue {
        value: c.read_f32()?,
        unit: FlexUnit::from_raw(c.read_i32()?, site("flex value"))?,
    })
}

fn write_flex_value(w: &mut ChunkWriter, v: &FlexValue) {
    w.write_f32(v.value);
    w.write_i32(v.unit.to_raw());
}

fn parse_flex_properties(c: &mut Cursor) -> Result<FlexProperties> {
    let s = site("flex properties");
    Ok(FlexProperties {
        align_items: Alignment::from_raw(c.read_i32()?, s)?,
        flex_direction: FlexDirection::from_raw(c.read_i32()?, s)?,
        flex_wrap: FlexWrap::from_raw(c.read_i32()?, s)?,
        align_content: Alignment::from_raw(c.read_i32()?, s)?,
        gap_row: c.read_f32()?,
        gap_column: c.read_f32()?,
        padding_left: parse_flex_value(c)?,
        padding_right: parse_flex_value(c)?,
        padding_top: parse_flex_value(c)?,
        padding_bottom: parse_flex_value(c)?,
        justify_content: Justify::from_raw(c.read_i32()?, s)?,
        layout_direction: LayoutDirection::from_raw(c.read_i32()?, s)?,
    })
}

fn write_flex_properties(w: &mut ChunkWriter, p: &FlexProperties) {
    w.write_i32(p.align_items.to_raw());
    w.write_i32(p.flex_direction.to_raw());
    w.write_i32(p.flex_wrap.to_raw());
    w.write_i32(p.align_content.to_raw());
    w.write_f32(p.gap_row);
    w.write_f32(p.gap_column);
    write_flex_value(w, &p.padding_left);
    write_flex_value(w, &p.padding_right);
    write_flex_value(w, &p.padding_top);
    write_flex_value(w, &p.padding_bottom);
    w.write_i32(p.justify_content.to_raw());
    w.write_i32(p.layout_direction.to_raw());
}

fn parse_flex_instance(c: &mut Cursor) -> Result<FlexInstanceProperties> {
    let s = site("flex instance properties");
    Ok(FlexInstanceProperties {
        visible: read_bool(c, s)?,
        anchor: c.read_i32()?,
        stretch_width: read_bool(c, s)?,
        stretch_height: read_bool(c, s)?,
        tile_h: read_bool(c, s)?,
        tile_v: read_bool(c, s)?,
        keep_aspect: read_bool(c, s)?,
    })
}

fn write_flex_instance(w: &mut ChunkWriter, p: &FlexInstanceProperties) {
    w.write_bool32(p.visible);
    w.write_i32(p.anchor);
    w.write_bool32(p.stretch_width);
    w.write_bool32(p.stretch_height);
    w.write_bool32(p.tile_h);
    w.write_bool32(p.tile_v);
    w.write_bool32(p.keep_aspect);
}

/// The type discriminator of a node.
fn type_id(data: &UiNodeData) -> i32 {
    match data {
        UiNodeData::Layer(_) => 0,
        UiNodeData::FlexPanel(_) => 1,
        UiNodeData::GameObject(_) => 3,
        UiNodeData::SequenceInstance(_) => 4,
        UiNodeData::SpriteInstance(_) => 5,
        UiNodeData::TextItemInstance(_) => 6,
        UiNodeData::EffectLayer(_) => 7,
    }
}

fn parse_node(cx: &ParseCx, c: &mut Cursor) -> Result<UiNode> {
    let s = site("node");
    let type_id = c.read_i32()?;
    let data_ptr = c.read_u32()?;
    let is_container = matches!(type_id, 0 | 1);
    let children = if is_container {
        Some(read_ptr_list(c, site("children"), |c| parse_node(cx, c))?)
    } else {
        if !matches!(type_id, 3..=7) {
            return Err(Error::Unsupported {
                chunk: "UILR",
                message: format!(
                    "unknown UI node type {type_id}: UndertaleModTool knows 0, 1 and 3-7 \
                     (UndertaleUINode.cs:64-74)"
                ),
            });
        }
        let zero = c.read_i32()?;
        if zero != 0 {
            return Err(Error::Parse {
                context: "UILR",
                message: format!("expected 0 as the child count of a leaf node, found {zero}"),
            });
        }
        None
    };
    expect_at(c, data_ptr, s)?;
    let children_or_empty = children.unwrap_or_default();
    let data = match type_id {
        0 => UiNodeData::Layer(UiLayer {
            name: read_str(cx, c)?,
            draw_space: DrawSpace::from_raw(c.read_i32()?, s)?,
            visible: read_bool(c, s)?,
            flex: parse_flex_properties(c)?,
            children: children_or_empty,
        }),
        1 => UiNodeData::FlexPanel(UiFlexPanel {
            name: read_str(cx, c)?,
            width: parse_flex_value(c)?,
            height: parse_flex_value(c)?,
            minimum_width: parse_flex_value(c)?,
            minimum_height: parse_flex_value(c)?,
            maximum_width: parse_flex_value(c)?,
            maximum_height: parse_flex_value(c)?,
            offset_left: parse_flex_value(c)?,
            offset_right: parse_flex_value(c)?,
            offset_top: parse_flex_value(c)?,
            offset_bottom: parse_flex_value(c)?,
            clips_contents: read_bool(c, s)?,
            position_type: PositionType::from_raw(c.read_i32()?, s)?,
            align_self: Alignment::from_raw(c.read_i32()?, s)?,
            margin_left: parse_flex_value(c)?,
            margin_right: parse_flex_value(c)?,
            margin_top: parse_flex_value(c)?,
            margin_bottom: parse_flex_value(c)?,
            flex_grow: c.read_f32()?,
            flex_shrink: c.read_f32()?,
            flex: parse_flex_properties(c)?,
            children: children_or_empty,
        }),
        3 => UiNodeData::GameObject(UiGameObject {
            object: parse_room_object(cx, c)?,
            flex: parse_flex_instance(c)?,
        }),
        4 => UiNodeData::SequenceInstance(UiSequenceInstance {
            instance: parse_sequence_instance(cx, c)?,
            flex: parse_flex_instance(c)?,
        }),
        5 => UiNodeData::SpriteInstance(UiSpriteInstance {
            instance: parse_sprite_instance(cx, c)?,
            flex: parse_flex_instance(c)?,
        }),
        6 => UiNodeData::TextItemInstance(UiTextItemInstance {
            instance: parse_text_item_instance(cx, c)?,
            flex: parse_flex_instance(c)?,
        }),
        7 => UiNodeData::EffectLayer(UiEffectLayer {
            enabled: read_bool(c, s)?,
            effect_type: read_opt_str(cx, c)?,
            properties: read_ptr_list(c, site("effect properties"), |c| {
                parse_effect_property(cx, c)
            })?,
        }),
        other => {
            return Err(Error::Unsupported {
                chunk: "UILR",
                message: format!(
                    "unknown UI node type {other}: UndertaleModTool knows 0, 1 and 3-7 \
                     (UndertaleUINode.cs:64-74)"
                ),
            })
        }
    };
    Ok(UiNode { data })
}

fn write_node(w: &mut ChunkWriter, n: &UiNode) -> Result<()> {
    w.write_i32(type_id(&n.data));
    let data_slot = w.reserve_slots(1);
    match &n.data {
        UiNodeData::Layer(l) => write_ptr_list(w, &l.children, write_node)?,
        UiNodeData::FlexPanel(p) => write_ptr_list(w, &p.children, write_node)?,
        _ => w.write_u32(0),
    }
    w.patch_slot_here(data_slot, 0)?;
    match &n.data {
        UiNodeData::Layer(l) => {
            w.write_string(l.name);
            w.write_i32(l.draw_space.to_raw());
            w.write_bool32(l.visible);
            write_flex_properties(w, &l.flex);
        }
        UiNodeData::FlexPanel(p) => {
            w.write_string(p.name);
            for v in [
                &p.width,
                &p.height,
                &p.minimum_width,
                &p.minimum_height,
                &p.maximum_width,
                &p.maximum_height,
                &p.offset_left,
                &p.offset_right,
                &p.offset_top,
                &p.offset_bottom,
            ] {
                write_flex_value(w, v);
            }
            w.write_bool32(p.clips_contents);
            w.write_i32(p.position_type.to_raw());
            w.write_i32(p.align_self.to_raw());
            for v in [
                &p.margin_left,
                &p.margin_right,
                &p.margin_top,
                &p.margin_bottom,
            ] {
                write_flex_value(w, v);
            }
            w.write_f32(p.flex_grow);
            w.write_f32(p.flex_shrink);
            write_flex_properties(w, &p.flex);
        }
        UiNodeData::GameObject(o) => {
            write_room_object(w, &o.object)?;
            write_flex_instance(w, &o.flex);
        }
        UiNodeData::SequenceInstance(i) => {
            write_sequence_instance(w, &i.instance)?;
            write_flex_instance(w, &i.flex);
        }
        UiNodeData::SpriteInstance(i) => {
            write_sprite_instance(w, &i.instance)?;
            write_flex_instance(w, &i.flex);
        }
        UiNodeData::TextItemInstance(i) => {
            write_text_item_instance(w, &i.instance)?;
            write_flex_instance(w, &i.flex);
        }
        UiNodeData::EffectLayer(e) => {
            w.write_bool32(e.enabled);
            w.write_opt_string(e.effect_type);
            write_ptr_list(w, &e.properties, write_effect_property)?;
        }
    }
    Ok(())
}

impl ChunkData for Uilr {
    const MAGIC: [u8; 4] = *b"UILR";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let roots = read_nullable_ptr_list(&mut c, site("root list"), |c| parse_node(cx, c))?;
        finish_chunk(cx, &c, chunk, "UILR")?;
        Ok(Self { roots })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.roots.len(), |w, i| match &self.roots[i] {
            None => Ok(false),
            Some(n) => {
                write_node(w, n)?;
                Ok(true)
            }
        })
    }
}
