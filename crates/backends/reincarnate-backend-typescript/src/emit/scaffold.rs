// ---------------------------------------------------------------------------
// Scaffolding — class hierarchy metadata used during emission
// ---------------------------------------------------------------------------

use std::collections::{BTreeMap, HashMap, HashSet};

use reincarnate_core::ir::{ClassDef, MethodKind, Module};
use reincarnate_core::project::ExternalTypeDef;

use super::qualified_class_name;

/// Pre-computed class hierarchy metadata used during emission.
pub(super) struct ClassMeta {
    pub(super) ancestor_sets: HashMap<String, HashSet<String>>,
    pub(super) method_name_sets: HashMap<String, HashSet<String>>,
    /// Methods visible in the PARENT class (not the class itself).
    /// Used to determine which methods need the `override` modifier.
    pub(super) parent_method_name_sets: HashMap<String, HashSet<String>>,
    pub(super) instance_field_sets: HashMap<String, HashSet<String>>,
    pub(super) static_method_owner_map: HashMap<String, HashMap<String, String>>,
    pub(super) static_field_owner_map: HashMap<String, HashMap<String, String>>,
    /// Instance/Free method names that are bindable (excludes getters, setters, statics, constructors).
    pub(super) bindable_method_sets: HashMap<String, HashSet<String>>,
}

impl ClassMeta {
    pub(super) fn build(module: &Module, type_defs: &BTreeMap<String, ExternalTypeDef>) -> Self {
        let method_name_sets = build_method_name_sets(module, type_defs);
        let instance_field_sets = build_instance_field_sets(module, type_defs);
        let static_method_owner_map = build_static_method_owner_map(module);
        let static_field_owner_map = build_static_field_owner_map(module);
        let parent_method_name_sets = build_parent_member_sets(
            module,
            &method_name_sets,
            &instance_field_sets,
            &static_method_owner_map,
            &static_field_owner_map,
            type_defs,
        );
        Self {
            ancestor_sets: build_ancestor_sets(module, type_defs),
            parent_method_name_sets,
            method_name_sets,
            instance_field_sets,
            static_method_owner_map,
            static_field_owner_map,
            bindable_method_sets: build_bindable_method_sets(module, type_defs),
        }
    }
}

/// Resolve a super_class string to a ClassDef, trying qualified name first
/// (handles duplicate short names) then falling back to short-name lookup.
fn resolve_parent<'a>(
    sc: &str,
    class_by_qualified: &HashMap<String, &'a ClassDef>,
    class_by_short: &HashMap<&str, &'a ClassDef>,
) -> Option<&'a ClassDef> {
    // Try qualified first (e.g. "Items.Armors::GooArmor").
    if let Some(parent) = class_by_qualified.get(sc) {
        return Some(parent);
    }
    // Fall back to short name.
    let short = sc.rsplit("::").next().unwrap_or(sc);
    class_by_short.get(short).copied()
}

/// Build a map from qualified class name to the set of ancestor short names.
///
/// For each class, the set includes the class's own short name and the short
/// names of all superclasses reachable via `super_class` links within the module.
pub(super) fn build_ancestor_sets(
    module: &Module,
    type_defs: &BTreeMap<String, ExternalTypeDef>,
) -> HashMap<String, HashSet<String>> {
    let class_by_short: HashMap<&str, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let class_by_qualified: HashMap<String, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (qualified_class_name(c), c))
        .collect();

    let mut result = HashMap::new();
    for class in &module.classes {
        let mut ancestors = HashSet::new();
        ancestors.insert(class.name.clone());
        let mut current = class;
        let mut external_start: Option<&str> = None;
        while let Some(ref sc) = current.super_class {
            let short = sc.rsplit("::").next().unwrap_or(sc);
            ancestors.insert(short.to_string());
            match resolve_parent(sc, &class_by_qualified, &class_by_short) {
                Some(parent) => current = parent,
                None => {
                    external_start = Some(short);
                    break;
                }
            }
        }
        // Continue walking through external type definitions.
        let mut ext_cur = external_start;
        while let Some(ext_name) = ext_cur {
            if let Some(def) = type_defs.get(ext_name) {
                ext_cur = def.extends.as_deref();
                if let Some(parent) = ext_cur {
                    ancestors.insert(parent.to_string());
                }
            } else {
                break;
            }
        }
        result.insert(qualified_class_name(class), ancestors);
    }
    result
}

/// Build a mapping from qualified class name → set of all method short names
/// visible through the class hierarchy (own methods + all ancestor methods).
pub(super) fn build_method_name_sets(
    module: &Module,
    type_defs: &BTreeMap<String, ExternalTypeDef>,
) -> HashMap<String, HashSet<String>> {
    let class_by_short: HashMap<&str, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let class_by_qualified: HashMap<String, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (qualified_class_name(c), c))
        .collect();

    let mut result = HashMap::new();
    for class in &module.classes {
        let mut names = HashSet::new();
        let mut current = class;
        let mut external_parent: Option<&str> = None;
        loop {
            for &fid in &current.methods {
                if let Some(f) = module.functions.get(fid) {
                    if !matches!(
                        f.method_kind,
                        MethodKind::Static | MethodKind::StaticInit | MethodKind::Closure
                    ) {
                        if let Some(short) = f.name.rsplit("::").next() {
                            names.insert(short.to_string());
                            // Getters/setters use get_/set_ prefix in their function
                            // name, but are accessed as bare property names in AVM2
                            // (via GetProperty/SetProperty, not explicit calls).
                            // Add the un-prefixed property name so resolve_field can
                            // recognise them as instance members.
                            match f.method_kind {
                                MethodKind::Getter => {
                                    if let Some(prop) = short.strip_prefix("get_") {
                                        names.insert(prop.to_string());
                                    }
                                }
                                MethodKind::Setter => {
                                    if let Some(prop) = short.strip_prefix("set_") {
                                        names.insert(prop.to_string());
                                    }
                                }
                                // Other method kinds don't contribute bare property names.
                                MethodKind::Free
                                | MethodKind::Constructor
                                | MethodKind::Instance
                                | MethodKind::Static
                                | MethodKind::StaticInit
                                | MethodKind::Closure => {}
                            }
                        }
                    }
                }
            }
            // Abstract members from interface classes (no body, emitted as abstract decls).
            for m in &current.abstract_members {
                names.insert(m.name.clone());
            }
            match current.super_class {
                Some(ref sc) => {
                    let short = sc.rsplit("::").next().unwrap_or(sc);
                    match resolve_parent(sc, &class_by_qualified, &class_by_short) {
                        Some(parent) => current = parent,
                        None => {
                            external_parent = Some(short);
                            break;
                        }
                    }
                }
                None => break,
            }
        }
        // Continue walking through external type definitions.
        let mut ext_cur = external_parent;
        while let Some(ext_name) = ext_cur {
            if let Some(def) = type_defs.get(ext_name) {
                names.extend(def.methods.keys().cloned());
                ext_cur = def.extends.as_deref();
            } else {
                break;
            }
        }
        result.insert(qualified_class_name(class), names);
    }
    result
}

/// Build a mapping from qualified class name → set of member names (fields + methods)
/// visible in the PARENT class.
///
/// For a class X extending parent P:
/// - If P is an in-module class: parent members = P's method_name_sets ∪ P's instance_field_sets
///   ∪ P's static_method_owner_map keys (so static method overrides are detected).
/// - If P is an external type (e.g. GMLObject from runtime.json): walk `type_defs` from P.
/// - If X has no parent: empty set.
///
/// Used to determine which methods and fields need the `override` modifier in TypeScript output.
pub(super) fn build_parent_member_sets(
    module: &Module,
    method_name_sets: &HashMap<String, HashSet<String>>,
    instance_field_sets: &HashMap<String, HashSet<String>>,
    static_method_owner_map: &HashMap<String, HashMap<String, String>>,
    static_field_owner_map: &HashMap<String, HashMap<String, String>>,
    type_defs: &BTreeMap<String, ExternalTypeDef>,
) -> HashMap<String, HashSet<String>> {
    let class_by_short: HashMap<&str, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let class_by_qualified: HashMap<String, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (qualified_class_name(c), c))
        .collect();

    let mut result = HashMap::new();
    for class in &module.classes {
        let qualified = qualified_class_name(class);
        let parent_members = if let Some(ref sc) = class.super_class {
            match resolve_parent(sc, &class_by_qualified, &class_by_short) {
                Some(parent) => {
                    // In-module parent: union of instance methods, instance fields,
                    // and static methods (for static override detection).
                    let parent_q = qualified_class_name(parent);
                    let mut names = method_name_sets.get(&parent_q).cloned().unwrap_or_default();
                    if let Some(fields) = instance_field_sets.get(&parent_q) {
                        names.extend(fields.iter().cloned());
                    }
                    if let Some(statics) = static_method_owner_map.get(&parent_q) {
                        names.extend(statics.keys().cloned());
                    }
                    if let Some(statics) = static_field_owner_map.get(&parent_q) {
                        names.extend(statics.keys().cloned());
                    }
                    names
                }
                None => {
                    // External parent: walk type_defs collecting methods and fields.
                    let short = sc.rsplit("::").next().unwrap_or(sc);
                    let mut names = HashSet::new();
                    let mut ext_cur: Option<&str> = Some(short);
                    while let Some(ext_name) = ext_cur {
                        if let Some(def) = type_defs.get(ext_name) {
                            names.extend(def.methods.keys().cloned());
                            names.extend(def.fields.keys().cloned());
                            ext_cur = def.extends.as_deref();
                        } else {
                            break;
                        }
                    }
                    names
                }
            }
        } else {
            HashSet::new()
        };
        result.insert(qualified, parent_members);
    }
    result
}

/// Build a mapping from qualified class name → set of bindable method short names.
/// Only includes Instance and Free methods — excludes Getter, Setter, Static,
/// and Constructor.  Does NOT include bare getter/setter property names.
pub(super) fn build_bindable_method_sets(
    module: &Module,
    type_defs: &BTreeMap<String, ExternalTypeDef>,
) -> HashMap<String, HashSet<String>> {
    let class_by_short: HashMap<&str, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let class_by_qualified: HashMap<String, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (qualified_class_name(c), c))
        .collect();

    let mut result = HashMap::new();
    for class in &module.classes {
        let mut names = HashSet::new();
        let mut current = class;
        let mut external_parent: Option<&str> = None;
        loop {
            for &fid in &current.methods {
                if let Some(f) = module.functions.get(fid) {
                    if matches!(f.method_kind, MethodKind::Instance | MethodKind::Free) {
                        if let Some(short) = f.name.rsplit("::").next() {
                            names.insert(short.to_string());
                        }
                    }
                }
            }
            match current.super_class {
                Some(ref sc) => {
                    let short = sc.rsplit("::").next().unwrap_or(sc);
                    match resolve_parent(sc, &class_by_qualified, &class_by_short) {
                        Some(parent) => current = parent,
                        None => {
                            external_parent = Some(short);
                            break;
                        }
                    }
                }
                None => break,
            }
        }
        // Continue walking through external type definitions.
        let mut ext_cur = external_parent;
        while let Some(ext_name) = ext_cur {
            if let Some(def) = type_defs.get(ext_name) {
                names.extend(def.methods.keys().cloned());
                ext_cur = def.extends.as_deref();
            } else {
                break;
            }
        }
        result.insert(qualified_class_name(class), names);
    }
    result
}

/// Build a mapping from qualified class name → map of static method short names
/// to the owning class short name, across the full ancestor chain.  Most-derived
/// class wins when multiple ancestors define the same static method.
pub(super) fn build_static_method_owner_map(
    module: &Module,
) -> HashMap<String, HashMap<String, String>> {
    let class_by_short: HashMap<&str, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let class_by_qualified: HashMap<String, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (qualified_class_name(c), c))
        .collect();

    let mut result = HashMap::new();
    for class in &module.classes {
        let mut owners: HashMap<String, String> = HashMap::new();
        let mut current = class;
        loop {
            for &fid in &current.methods {
                if let Some(f) = module.functions.get(fid) {
                    if f.method_kind == MethodKind::Static {
                        if let Some(short) = f.name.rsplit("::").next() {
                            owners
                                .entry(short.to_string())
                                .or_insert_with(|| current.name.clone());
                        }
                    }
                }
            }
            match current.super_class {
                Some(ref sc) => match resolve_parent(sc, &class_by_qualified, &class_by_short) {
                    Some(parent) => current = parent,
                    None => break,
                },
                None => break,
            }
        }
        result.insert(qualified_class_name(class), owners);
    }
    result
}

/// Build a mapping from qualified class name → map of static field short name →
/// owning class short name, walking the ancestor chain. This mirrors
/// `build_static_method_owner_map` but for static fields (both `readonly` with
/// values and mutable ones assigned in cinit).
pub(super) fn build_static_field_owner_map(
    module: &Module,
) -> HashMap<String, HashMap<String, String>> {
    let class_by_short: HashMap<&str, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let class_by_qualified: HashMap<String, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (qualified_class_name(c), c))
        .collect();

    let mut result = HashMap::new();
    for class in &module.classes {
        let mut owners: HashMap<String, String> = HashMap::new();
        let mut current = class;
        loop {
            for f in &current.static_fields {
                owners
                    .entry(f.name.clone())
                    .or_insert_with(|| current.name.clone());
            }
            match current.super_class {
                Some(ref sc) => match resolve_parent(sc, &class_by_qualified, &class_by_short) {
                    Some(parent) => current = parent,
                    None => break,
                },
                None => break,
            }
        }
        result.insert(qualified_class_name(class), owners);
    }
    result
}

/// Build a mapping from qualified class name → set of all instance field short
/// names visible through the class hierarchy (own fields + all ancestor fields).
pub(super) fn build_instance_field_sets(
    module: &Module,
    type_defs: &BTreeMap<String, ExternalTypeDef>,
) -> HashMap<String, HashSet<String>> {
    let class_by_short: HashMap<&str, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let class_by_qualified: HashMap<String, &ClassDef> = module
        .classes
        .iter()
        .map(|c| (qualified_class_name(c), c))
        .collect();

    let mut result = HashMap::new();
    for class in &module.classes {
        let mut fields = HashSet::new();
        let mut current = class;
        let mut external_parent: Option<&str> = None;
        loop {
            let class_fields = module
                .types
                .get(current.type_id)
                .map(|td| td.fields())
                .unwrap_or(&[]);
            for field in class_fields {
                fields.insert(field.name.clone());
            }
            match current.super_class {
                Some(ref sc) => {
                    let short = sc.rsplit("::").next().unwrap_or(sc);
                    match resolve_parent(sc, &class_by_qualified, &class_by_short) {
                        Some(parent) => current = parent,
                        None => {
                            external_parent = Some(short);
                            break;
                        }
                    }
                }
                None => break,
            }
        }
        // Continue walking through external type definitions.
        let mut ext_cur = external_parent;
        while let Some(ext_name) = ext_cur {
            if let Some(def) = type_defs.get(ext_name) {
                fields.extend(def.fields.keys().cloned());
                ext_cur = def.extends.as_deref();
            } else {
                break;
            }
        }
        result.insert(qualified_class_name(class), fields);
    }
    result
}
