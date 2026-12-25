use std::collections::{HashMap, HashSet};

use datawin::chunks::code::CodeRef;
use datawin::chunks::objt::{event_type, ObjectEntry};
use datawin::DataWin;
use reincarnate_core::ir::builder::ModuleBuilder;
use reincarnate_core::ir::func::{FuncId, MethodKind, Visibility};
use reincarnate_core::ir::module::{ClassDef, FieldDef, StructDef};
use reincarnate_core::ir::ty::TypeId;
use reincarnate_core::ir::{Constant, Type};

use crate::code_refs;
use crate::translate::{self, TranslateCtx};

/// Translate all objects from the OBJT chunk into ClassDefs.
#[allow(clippy::too_many_arguments)]
pub fn translate_objects(
    dw: &DataWin,
    code: &datawin::chunks::code::Code,
    function_names: &HashMap<u32, String>,
    asset_ref_names: &HashMap<u32, String>,
    variables: &[(String, i32)],
    func_ref_map: &HashMap<CodeRef, usize>,
    vari_ref_map: &HashMap<CodeRef, usize>,
    code_locals_map: &HashMap<String, &datawin::chunks::func::CodeLocals>,
    string_table: &[String],
    mb: &mut ModuleBuilder,
    obj_names: &[String],
    script_names: &HashSet<String>,
    gms23_constructor_names: &HashSet<String>,
    bc_version: crate::translate::runner::Target,
    registry: &HashMap<String, FuncId>,
    declared_returns: &HashMap<FuncId, Type>,
    user_func_names: &HashSet<String>,
    rt_ty: &Type,
) -> Result<usize, String> {
    let objt = dw.objt().map_err(|e| e.to_string())?;
    let mut translated = 0;

    // Pre-intern ClassRef TypeIds for all object names so translators can emit
    // correct Type::ClassRef(TypeId) for Break -11 (GMS2.3+ pushref) instructions.
    let mut classref_types: HashMap<String, TypeId> = HashMap::new();
    for name in obj_names {
        match mb.intern_type_classref(name) {
            Type::ClassRef(id) => {
                classref_types.insert(name.clone(), id);
            }
            other => {
                return Err(format!(
                    "interning the class reference of object {name} produced {other:?}, not a ClassRef"
                ));
            }
        }
    }

    // Pre-intern Instance TypeIds for all object names so translators can type
    // self/with-body parameters as Type::Instance(TypeId).
    let mut instance_types: HashMap<String, TypeId> = obj_names
        .iter()
        .map(|name| (name.clone(), mb.intern_type(name)))
        .collect();
    let gml_object_id = mb.intern_type("GMLObject");
    instance_types.insert("GMLObject".to_string(), gml_object_id);
    let type_vars = mb.type_vars().clone();

    for (obj_idx, obj) in objt.objects.iter().enumerate() {
        let obj_name = &obj_names[obj_idx];
        // `obj_names` has an entry for every object slot only if no object was
        // removed; extraction refuses a removed object before reaching here.
        let obj = obj.as_ref().ok_or_else(|| {
            format!("{obj_name}: OBJT entry {obj_idx} was removed from the data file")
        })?;

        // Build instance field defaults from OBJT properties.
        let mut fields = Vec::new();
        // The OBJT record stores sprite_index and depth as i32 and visible and
        // persistent as u32. The GML-level types of these instance variables are
        // not established, so the fields are untyped (unresolved inference is
        // reported by RC0006); the file's own integer is the default.
        if obj.sprite_index >= 0 {
            fields.push(FieldDef {
                name: "sprite_index".into(),
                ty: mb.fresh_var(),
                default: Some(Constant::Int(obj.sprite_index)),
            });
        }
        if obj.depth != 0 {
            fields.push(FieldDef {
                name: "depth".into(),
                ty: mb.fresh_var(),
                default: Some(Constant::Int(obj.depth)),
            });
        }
        // datawin reduces the u32 `persistent` and `visible` words to bool, so the
        // word the runtime would store is not available.
        if obj.persistent {
            return Err(format!(
                "object {obj_name}: persistent is set, and its OBJT u32 word is not preserved by the parser (the GML type of persistent is not established)"
            ));
        }
        if !obj.visible {
            return Err(format!(
                "object {obj_name}: visible is cleared, and its OBJT u32 word is not preserved by the parser (the GML type of visible is not established)"
            ));
        }

        let ns = vec!["objects".into()];

        let type_id = mb
            .add_struct(StructDef {
                name: obj_name.clone(),
                namespace: ns.clone(),
                fields,
                visibility: Visibility::Public,
            })
            .map_err(|e| format!("{obj_name}: {e}"))?;

        let mut method_ids = Vec::new();

        // Translate event handlers.
        for (event_type_idx, event_entries) in obj.events.iter().enumerate() {
            for event in event_entries {
                for action in &event.actions {
                    // -1 is the action's "no code" CODE index: the event has no code to
                    // translate.
                    if action.code_id == -1 {
                        continue;
                    }
                    let event_name = make_event_name(event_type_idx, event.subtype)
                        .map_err(|e| format!("{obj_name}: {e}"))?;
                    let func_name = format!("{obj_name}::{event_name}");
                    let code_idx = usize::try_from(action.code_id).map_err(|_| {
                        format!(
                            "{func_name}: event action has the invalid CODE index {}",
                            action.code_id
                        )
                    })?;
                    let code_entry = code.entries().get(code_idx).ok_or_else(|| {
                        format!(
                            "{func_name}: event action references CODE entry {code_idx}, but the CODE chunk has {} entries",
                            code.entries().len()
                        )
                    })?;
                    let entry_code = code_refs::entry_code(code, code_idx)
                        .map_err(|e| format!("{func_name}: {e}"))?;
                    let code_name = dw
                        .string(code_entry.name)
                        .map_err(|e| format!("{func_name}: CODE entry name: {e}"))?;
                    let locals = code_locals_map.get(code_name).copied();

                    let is_collision = event_type_idx == event_type::COLLISION;

                    let local_names = crate::resolve_local_names(locals, dw)
                        .map_err(|e| format!("{func_name}: {e}"))?;
                    let ctx = TranslateCtx {
                        function_names,
                        asset_ref_names,
                        variables,
                        func_ref_map,
                        vari_ref_map,
                        code_base: entry_code.base,
                        local_names: &local_names,
                        string_table,
                        has_self: true,
                        has_other: is_collision,
                        self_is_object: true,
                        // The other instance of a collision event.
                        other_is_object: true,
                        arg_count: code_entry.header.map_or(0, |h| h.args_count),
                        obj_names,
                        class_name: Some(obj_name),
                        self_object_index: Some(obj_idx),
                        ancestor_indices: build_ancestor_chain(&objt.objects, obj_idx)
                            .map_err(|e| format!("{obj_name}: {e}"))?,
                        script_names,
                        // Event handlers: GML runtime discards return value entirely.
                        is_event_handler: true,
                        is_with_body: false,
                        bytecode_version: bc_version.bytecode,
                        platform: bc_version.platform,
                        classref_types: &classref_types,
                        instance_types: &instance_types,
                        gml_object_type_id: gml_object_id,
                        registry,
                        declared_returns,
                        type_vars: &type_vars,
                        user_func_names,
                        rt_ty: rt_ty.clone(),
                        stateful_runtime_names: &crate::stateful_funs::STATEFUL_RUNTIME_FUNS,
                        gms23_constructor_names,
                    };

                    match translate::translate_code_entry(entry_code.bytes, &func_name, &ctx) {
                        Ok((mut func, extra_funcs)) => {
                            func.namespace = ns.clone();
                            func.class = Some(obj_name.clone());
                            // Create events initialize instance fields and are
                            // constructors. All other event handlers are instance methods.
                            func.method_kind = if event_type_idx == event_type::CREATE {
                                MethodKind::Constructor
                            } else {
                                MethodKind::Instance
                            };
                            let fid = mb
                                .add_function(func)
                                .map_err(|e| format!("{obj_name}: {e}"))?;
                            method_ids.push(fid);
                            // Closure functions extracted from with-bodies: same
                            // namespace/class as the event handler so that
                            // `compile_closures` finds them in the same class group.
                            for mut extra in extra_funcs {
                                extra.namespace = ns.clone();
                                extra.class = Some(obj_name.clone());
                                // method_kind = Closure already set by translate_with_body
                                let fid = mb
                                    .add_function(extra)
                                    .map_err(|e| format!("{obj_name}: {e}"))?;
                                method_ids.push(fid);
                            }
                            translated += 1;
                        }
                        Err(e) => {
                            return Err(format!("{func_name}: {e}"));
                        }
                    }
                }
            }
        }

        // Resolve parent object. Root objects extend GMLObject.
        let super_class = resolve_parent(obj, obj_names)
            .map_err(|e| format!("{obj_name}: {e}"))?
            .or_else(|| Some("GMLObject".into()));

        mb.add_class(ClassDef {
            name: obj_name.clone(),
            namespace: ns,
            type_id,
            methods: method_ids,
            super_class,
            visibility: Visibility::Public,
            static_fields: Vec::new(),
            is_interface: false,
            abstract_members: Vec::new(),
            is_dynamic: false,
            zero_initialized: false,
        })
        .map_err(|e| format!("{obj_name}: {e}"))?;
    }

    Ok(translated)
}

/// Resolve parent object index to a name.
fn resolve_parent(obj: &ObjectEntry, obj_names: &[String]) -> Result<Option<String>, String> {
    // parent_index < 0 means no parent (-100 in most GameMaker versions).
    if obj.parent_index < 0 {
        return Ok(None);
    }
    let idx = obj.parent_index as usize;
    obj_names.get(idx).cloned().map(Some).ok_or_else(|| {
        format!(
            "parent object index {idx} is out of range ({} objects)",
            obj_names.len()
        )
    })
}

/// Walk the parent chain collecting all ancestor object indices.
fn build_ancestor_chain(
    objs: &[Option<ObjectEntry>],
    obj_idx: usize,
) -> Result<HashSet<usize>, String> {
    let mut ancestors = HashSet::new();
    let mut current = obj_idx;
    loop {
        let parent = objs[current]
            .as_ref()
            .ok_or_else(|| format!("object {current} was removed from the data file"))?
            .parent_index;
        if parent < 0 {
            break;
        }
        let parent_idx = parent as usize;
        if parent_idx >= objs.len() {
            return Err(format!(
                "parent object index {parent_idx} is out of range ({} objects)",
                objs.len()
            ));
        }
        if !ancestors.insert(parent_idx) {
            return Err(format!("parent chain of object {obj_idx} is cyclic"));
        }
        current = parent_idx;
    }
    Ok(ancestors)
}

/// Produce an event handler name that matches the runtime dispatch convention.
///
/// The runtime dispatches events via string-keyed method lookup:
/// - Alarms: `"alarm" + i` → `alarm0`, `alarm1`, …
/// - Key press: `"keypress" + keyCode` → `keypress13`, `keypress32`, …
/// - Keyboard: `"keyboard" + keyCode` → `keyboard13`, `keyboard32`, …
/// - Key release: `"keyrelease" + keyCode` → `keyrelease13`, …
/// - Collision: `"collision" + objectIndex` → `collision0`, `collision5`, …
/// - User events: `"user" + i` → `user0`, `user1`, …
/// - Step variants: `beginstep`, `endstep` (no underscore)
/// - Draw variants: `drawgui`, `drawbegin`, `drawend`, etc.
/// - Mouse: `mouseenter`, `mouseleave`
/// - Other: `roomstart`, `roomend`, `gamestart`, `gameend`, etc.
///
/// An event type or subtype with no name in the runtime's dispatch convention
/// cannot be dispatched, so it is an error.
fn make_event_name(event_type_idx: usize, subtype: u32) -> Result<String, String> {
    let unmapped =
        || format!("event type {event_type_idx} subtype {subtype} has no runtime handler name");
    Ok(match event_type_idx {
        event_type::CREATE => "create".into(),
        event_type::DESTROY => "destroy".into(),
        event_type::ALARM => format!("alarm{subtype}"),
        event_type::STEP => match subtype {
            0 => "step".into(),
            1 => "beginstep".into(),
            2 => "endstep".into(),
            _ => return Err(unmapped()),
        },
        event_type::COLLISION => format!("collision{subtype}"),
        event_type::KEYBOARD => format!("keyboard{subtype}"),
        event_type::MOUSE => mouse_event_name(subtype).ok_or_else(unmapped)?,
        event_type::OTHER => other_event_name(subtype).ok_or_else(unmapped)?,
        event_type::DRAW => match subtype {
            0 => "draw".into(),
            64 => "drawgui".into(),
            65 => "drawresize".into(),
            72 => "drawbegin".into(),
            73 => "drawend".into(),
            74 => "drawguibegin".into(),
            75 => "drawguiend".into(),
            76 => "drawpre".into(),
            77 => "drawpost".into(),
            _ => return Err(unmapped()),
        },
        event_type::KEY_PRESS => format!("keypress{subtype}"),
        event_type::KEY_RELEASE => format!("keyrelease{subtype}"),
        event_type::TRIGGER => format!("trigger{subtype}"),
        _ => return Err(unmapped()),
    })
}

/// Map mouse event subtypes to runtime-compatible method names.
fn mouse_event_name(subtype: u32) -> Option<String> {
    Some(match subtype {
        0 => "mouseleftbutton".into(),
        1 => "mouserightbutton".into(),
        2 => "mousemiddlebutton".into(),
        3 => "mousenobutton".into(),
        4 => "mouseleftpressed".into(),
        5 => "mouserightpressed".into(),
        6 => "mousemiddlepressed".into(),
        7 => "mouseleftreleased".into(),
        8 => "mouserightreleased".into(),
        9 => "mousemiddlereleased".into(),
        10 => "mouseenter".into(),
        11 => "mouseleave".into(),
        60 => "globalleftbutton".into(),
        61 => "globalrightbutton".into(),
        62 => "globalmiddlebutton".into(),
        63 => "globalleftpressed".into(),
        64 => "globalrightpressed".into(),
        65 => "globalmiddlepressed".into(),
        66 => "globalleftreleased".into(),
        67 => "globalrightreleased".into(),
        68 => "globalmiddlereleased".into(),
        _ => return None,
    })
}

/// Map "Other" event subtypes to runtime-compatible method names.
fn other_event_name(subtype: u32) -> Option<String> {
    Some(match subtype {
        0 => "outsideroom".into(),
        1 => "intersectboundary".into(),
        2 => "gamestart".into(),
        3 => "gameend".into(),
        4 => "roomstart".into(),
        5 => "roomend".into(),
        6 => "nomorelives".into(),
        7 => "animationend".into(),
        8 => "endofpath".into(),
        9 => "nomorehealth".into(),
        10..=25 => format!("user{}", subtype - 10),
        30 => "closebutton".into(),
        40..=47 => format!("outsideview{}", subtype - 40),
        50..=57 => format!("boundaryview{}", subtype - 50),
        58 => "animationupdate".into(),
        59 => "animationevent".into(),
        60 => "asyncimageloaded".into(),
        62 => "asynchttp".into(),
        63 => "asyncdialog".into(),
        66 => "asynciap".into(),
        67 => "asynccloud".into(),
        68 => "asyncnetworking".into(),
        69 => "asyncsteam".into(),
        70 => "asyncsocial".into(),
        71 => "asyncpushnotification".into(),
        72 => "asyncsaveload".into(),
        73 => "asyncaudiorecording".into(),
        74 => "asyncaudioplayback".into(),
        75 => "asyncsystem".into(),
        _ => return None,
    })
}
