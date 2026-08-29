use std::collections::{HashMap, HashSet};

use datawin::chunks::objt::{event_type, ObjectEntry};
use datawin::DataWin;
use reincarnate_core::ir::builder::ModuleBuilder;
use reincarnate_core::ir::func::{FuncId, MethodKind, Visibility};
use reincarnate_core::ir::module::{ClassDef, FieldDef, StructDef};
use reincarnate_core::ir::ty::TypeId;
use reincarnate_core::ir::{Constant, Type};

use crate::translate::{self, TranslateCtx};

/// Translate all objects from the OBJT chunk into ClassDefs.
#[allow(clippy::too_many_arguments)]
pub fn translate_objects(
    dw: &DataWin,
    code: &datawin::chunks::code::Code,
    function_names: &HashMap<u32, String>,
    asset_ref_names: &HashMap<u32, String>,
    variables: &[(String, i32)],
    func_ref_map: &HashMap<usize, usize>,
    vari_ref_map: &HashMap<usize, usize>,
    code_locals_map: &HashMap<String, &datawin::chunks::func::CodeLocals>,
    string_table: &[String],
    mb: &mut ModuleBuilder,
    obj_names: &[String],
    script_names: &HashSet<String>,
    gms23_constructor_names: &HashSet<String>,
    bc_version: datawin::BytecodeVersion,
    registry: &HashMap<String, FuncId>,
    user_func_names: &HashSet<String>,
    rt_ty: &Type,
) -> Result<(usize, usize), String> {
    let objt = dw.objt().map_err(|e| e.to_string())?;
    let mut translated = 0;
    let mut errors = 0;

    // Pre-intern ClassRef TypeIds for all object names so translators can emit
    // correct Type::ClassRef(TypeId) for Break -11 (GMS2.3+ pushref) instructions.
    let classref_types: HashMap<String, TypeId> = obj_names
        .iter()
        .filter_map(|name| {
            if let Type::ClassRef(id) = mb.intern_type_classref(name) {
                Some((name.clone(), id))
            } else {
                None
            }
        })
        .collect();

    // Pre-intern Instance TypeIds for all object names so translators can type
    // self/with-body parameters as Type::Instance(TypeId).
    let mut instance_types: HashMap<String, TypeId> = obj_names
        .iter()
        .map(|name| (name.clone(), mb.intern_type(name)))
        .collect();
    let gml_object_id = mb.intern_type("GMLObject");
    instance_types.insert("GMLObject".to_string(), gml_object_id);

    for (obj_idx, obj) in objt.objects.iter().enumerate() {
        let obj_name = &obj_names[obj_idx];

        // Build instance field defaults from OBJT properties.
        let mut fields = Vec::new();
        if obj.sprite_index >= 0 {
            fields.push(FieldDef {
                name: "sprite_index".into(),
                ty: Type::Int(32),
                default: Some(Constant::Int(obj.sprite_index as i64)),
            });
        }
        if obj.depth != 0 {
            fields.push(FieldDef {
                name: "depth".into(),
                ty: Type::Int(32),
                default: Some(Constant::Int(obj.depth as i64)),
            });
        }
        if obj.persistent {
            fields.push(FieldDef {
                name: "persistent".into(),
                ty: Type::Bool,
                default: Some(Constant::Bool(true)),
            });
        }
        if !obj.visible {
            fields.push(FieldDef {
                name: "visible".into(),
                ty: Type::Bool,
                default: Some(Constant::Bool(false)),
            });
        }

        let ns = vec!["objects".into()];

        let type_id = mb.add_struct(StructDef {
            name: obj_name.clone(),
            namespace: ns.clone(),
            fields,
            visibility: Visibility::Public,
        });

        let mut method_ids = Vec::new();

        // Translate event handlers.
        for (event_type_idx, event_entries) in obj.events.iter().enumerate() {
            for event in event_entries {
                for action in &event.actions {
                    let code_idx = action.code_id as usize;
                    if code_idx >= code.entries.len() {
                        continue;
                    }
                    let bytecode = match code.entry_bytecode(code_idx, dw.data()) {
                        Some(bc) => bc,
                        None => continue,
                    };

                    let event_name = make_event_name(event_type_idx, event.subtype, obj_names);
                    let func_name = format!("{obj_name}::{event_name}");

                    let code_entry = &code.entries[code_idx];
                    let code_name = dw.resolve_string(code_entry.name).unwrap_or_default();
                    let locals = code_locals_map.get(&code_name).copied();

                    let is_collision = event_type_idx == event_type::COLLISION;

                    let local_names = crate::resolve_local_names(locals, dw.data());
                    let ctx = TranslateCtx {
                        function_names,
                        asset_ref_names,
                        variables,
                        func_ref_map,
                        vari_ref_map,
                        bytecode_offset: code_entry.bytecode_offset,
                        local_names: &local_names,
                        string_table,
                        has_self: true,
                        has_other: is_collision,
                        arg_count: code_entry.args_count & 0x7FFF,
                        obj_names,
                        class_name: Some(obj_name),
                        self_object_index: Some(obj_idx),
                        ancestor_indices: build_ancestor_chain(&objt.objects, obj_idx),
                        script_names,
                        // Event handlers: GML runtime discards return value entirely.
                        is_event_handler: true,
                        is_with_body: false,
                        with_body_has_return: false,
                        bytecode_version: bc_version,
                        classref_types: &classref_types,
                        instance_types: &instance_types,
                        gml_object_type_id: gml_object_id,
                        registry,
                        user_func_names,
                        rt_ty: rt_ty.clone(),
                        stateful_runtime_names: &crate::stateful_funs::STATEFUL_RUNTIME_FUNS,
                        gms23_constructor_names,
                    };

                    match translate::translate_code_entry(bytecode, &func_name, &ctx) {
                        Ok((mut func, extra_funcs)) => {
                            func.namespace = ns.clone();
                            func.class = Some(obj_name.clone());
                            // Create events initialize instance fields and are treated as
                            // constructors for struct inference. All other event handlers
                            // are instance methods.
                            func.method_kind = if event_type_idx == event_type::CREATE {
                                MethodKind::Constructor
                            } else {
                                MethodKind::Instance
                            };
                            let fid = mb.add_function(func);
                            method_ids.push(fid);
                            // Closure functions extracted from with-bodies: same
                            // namespace/class as the event handler so that
                            // `compile_closures` finds them in the same class group.
                            for mut extra in extra_funcs {
                                extra.namespace = ns.clone();
                                extra.class = Some(obj_name.clone());
                                // method_kind = Closure already set by translate_with_body
                                let fid = mb.add_function(extra);
                                method_ids.push(fid);
                            }
                            translated += 1;
                        }
                        Err(e) => {
                            eprintln!("[gamemaker] error translating {func_name}: {e}");
                            errors += 1;
                        }
                    }
                }
            }
        }

        // Resolve parent object. Root objects extend GMLObject.
        let super_class = resolve_parent(obj, obj_names).or_else(|| Some("GMLObject".into()));

        mb.add_class(ClassDef {
            name: obj_name.clone(),
            namespace: ns,
            type_id,
            methods: method_ids,
            super_class,
            visibility: Visibility::Public,
            static_fields: Vec::new(),
            is_interface: false,
            interfaces: Vec::new(),
            abstract_members: Vec::new(),
            is_dynamic: false,
            zero_initialized: false,
            needs_index_signature: false,
        });
    }

    Ok((translated, errors))
}

/// Resolve parent object index to a name.
fn resolve_parent(obj: &ObjectEntry, obj_names: &[String]) -> Option<String> {
    // parent_index < 0 means no parent (-100 in most GameMaker versions).
    if obj.parent_index < 0 {
        return None;
    }
    let idx = obj.parent_index as usize;
    obj_names.get(idx).cloned()
}

/// Walk the parent chain collecting all ancestor object indices.
fn build_ancestor_chain(objs: &[ObjectEntry], obj_idx: usize) -> HashSet<usize> {
    let mut ancestors = HashSet::new();
    let mut current = obj_idx;
    loop {
        let parent = objs[current].parent_index;
        if parent < 0 {
            break;
        }
        let parent_idx = parent as usize;
        if parent_idx >= objs.len() || !ancestors.insert(parent_idx) {
            break; // Out of bounds or cycle detected
        }
        current = parent_idx;
    }
    ancestors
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
fn make_event_name(event_type_idx: usize, subtype: u32, _obj_names: &[String]) -> String {
    match event_type_idx {
        event_type::CREATE => "create".into(),
        event_type::DESTROY => "destroy".into(),
        event_type::ALARM => format!("alarm{subtype}"),
        event_type::STEP => match subtype {
            0 => "step".into(),
            1 => "beginstep".into(),
            2 => "endstep".into(),
            _ => format!("step{subtype}"),
        },
        event_type::COLLISION => format!("collision{subtype}"),
        event_type::KEYBOARD => format!("keyboard{subtype}"),
        event_type::MOUSE => mouse_event_name(subtype),
        event_type::OTHER => other_event_name(subtype),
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
            _ => format!("draw{subtype}"),
        },
        event_type::KEY_PRESS => format!("keypress{subtype}"),
        event_type::KEY_RELEASE => format!("keyrelease{subtype}"),
        event_type::TRIGGER => format!("trigger{subtype}"),
        _ => format!("event{event_type_idx}_{subtype}"),
    }
}

/// Map mouse event subtypes to runtime-compatible method names.
fn mouse_event_name(subtype: u32) -> String {
    match subtype {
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
        _ => format!("mouse{subtype}"),
    }
}

/// Map "Other" event subtypes to runtime-compatible method names.
fn other_event_name(subtype: u32) -> String {
    match subtype {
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
        _ => format!("other{subtype}"),
    }
}
