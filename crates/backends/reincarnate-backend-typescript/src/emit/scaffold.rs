// ---------------------------------------------------------------------------
// Scaffolding — class hierarchy metadata used during emission
// ---------------------------------------------------------------------------

use std::collections::{BTreeMap, HashMap, HashSet};

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::{ClassDef, MethodKind, Module};
use reincarnate_core::project::ExternalTypeDef;

use super::qualified_class_name;

/// Pre-computed class hierarchy metadata used during emission.
pub(super) struct ClassMeta {
    /// Members visible in the PARENT class (not the class itself).
    /// Used to determine which members need the `override` modifier.
    pub(super) parent_method_name_sets: HashMap<String, HashSet<String>>,
}

impl ClassMeta {
    pub(super) fn build(
        module: &Module,
        type_defs: &BTreeMap<String, ExternalTypeDef>,
    ) -> Result<Self, CoreError> {
        let index = ClassIndex::new(module);
        let method_name_sets = build_method_name_sets(module, &index, type_defs)?;
        let instance_field_sets = build_instance_field_sets(module, &index, type_defs)?;
        let static_method_owner_map = build_static_method_owner_map(module, &index)?;
        let static_field_owner_map = build_static_field_owner_map(&index)?;
        let parent_method_name_sets = build_parent_member_sets(
            module,
            &index,
            &method_name_sets,
            &instance_field_sets,
            &static_method_owner_map,
            &static_field_owner_map,
            type_defs,
        )?;
        Ok(Self {
            parent_method_name_sets,
        })
    }
}

/// Lookup tables from a `super_class` string to the in-module `ClassDef`.
struct ClassIndex<'a> {
    classes: &'a [ClassDef],
    by_short: HashMap<&'a str, &'a ClassDef>,
    by_qualified: HashMap<String, &'a ClassDef>,
}

/// A class's ancestry: the in-module chain (the class first) plus the name of
/// the first ancestor that is not defined in the module, if any.
struct Ancestry<'a> {
    chain: Vec<&'a ClassDef>,
    external_parent: Option<&'a str>,
}

impl<'a> ClassIndex<'a> {
    fn new(module: &'a Module) -> Self {
        Self {
            classes: &module.classes,
            by_short: module
                .classes
                .iter()
                .map(|c| (c.name.as_str(), c))
                .collect(),
            by_qualified: module
                .classes
                .iter()
                .map(|c| (qualified_class_name(c), c))
                .collect(),
        }
    }

    /// Resolve a super_class string to a ClassDef, trying qualified name first
    /// (handles duplicate short names) then falling back to short-name lookup.
    fn resolve_parent(&self, sc: &str) -> Option<&'a ClassDef> {
        if let Some(parent) = self.by_qualified.get(sc) {
            return Some(parent);
        }
        let short = sc.rsplit("::").next().unwrap_or(sc);
        self.by_short.get(short).copied()
    }

    /// Walk `class`'s superclass chain. A cyclic chain is an error.
    fn ancestry(&self, class: &'a ClassDef) -> Result<Ancestry<'a>, CoreError> {
        let mut chain = vec![class];
        let mut current = class;
        let mut external_parent = None;
        while let Some(sc) = current.super_class.as_deref() {
            match self.resolve_parent(sc) {
                Some(parent) => {
                    if chain.iter().any(|c| std::ptr::eq(*c, parent)) {
                        return Err(CoreError::Project(format!(
                            "class '{}' has a cyclic superclass chain through '{}'",
                            qualified_class_name(class),
                            qualified_class_name(parent)
                        )));
                    }
                    chain.push(parent);
                    current = parent;
                }
                None => {
                    external_parent = Some(sc.rsplit("::").next().unwrap_or(sc));
                    break;
                }
            }
        }
        Ok(Ancestry {
            chain,
            external_parent,
        })
    }
}

/// Walk the external type-definition chain starting at `start`, calling `visit`
/// for each definition. Every link must be defined: a type the runtime
/// definitions do not declare is an unresolved reference. `Object` is the
/// implicit root of every class and has no definition.
fn walk_external<'a>(
    start: Option<&'a str>,
    type_defs: &'a BTreeMap<String, ExternalTypeDef>,
    mut visit: impl FnMut(&'a ExternalTypeDef),
) -> Result<(), CoreError> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut ext_cur = start;
    while let Some(ext_name) = ext_cur {
        if ext_name == "Object" {
            break;
        }
        if !seen.insert(ext_name) {
            return Err(CoreError::Project(format!(
                "external type definitions have a cyclic extends chain through '{ext_name}'"
            )));
        }
        let def = type_defs
            .get(ext_name)
            .ok_or_else(|| CoreError::UnresolvedImport {
                module: "<runtime type definitions>".to_string(),
                name: ext_name.to_string(),
            })?;
        visit(def);
        ext_cur = def.extends.as_deref();
    }
    Ok(())
}

fn class_function<'a>(
    module: &'a Module,
    class: &ClassDef,
    fid: reincarnate_core::ir::func::FuncId,
) -> Result<&'a reincarnate_core::ir::Function, CoreError> {
    module.functions.get(fid).ok_or_else(|| {
        CoreError::Project(format!(
            "class '{}' lists method {fid:?}, which is not in the module",
            qualified_class_name(class)
        ))
    })
}

/// Build a mapping from qualified class name → set of all method short names
/// visible through the class hierarchy (own methods + all ancestor methods).
fn build_method_name_sets(
    module: &Module,
    index: &ClassIndex<'_>,
    type_defs: &BTreeMap<String, ExternalTypeDef>,
) -> Result<HashMap<String, HashSet<String>>, CoreError> {
    let mut result = HashMap::new();
    for class in index.classes {
        let mut names = HashSet::new();
        let ancestry = index.ancestry(class)?;
        for current in &ancestry.chain {
            for &fid in &current.methods {
                let f = class_function(module, current, fid)?;
                if !matches!(
                    f.method_kind,
                    MethodKind::Static | MethodKind::StaticInit | MethodKind::Closure
                ) {
                    let short = f.name.rsplit("::").next().unwrap_or(&f.name);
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
            // Abstract members from interface classes (no body, emitted as abstract decls).
            for m in &current.abstract_members {
                names.insert(m.name.clone());
            }
        }
        walk_external(ancestry.external_parent, type_defs, |def| {
            names.extend(def.methods.keys().cloned());
        })?;
        result.insert(qualified_class_name(class), names);
    }
    Ok(result)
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
fn build_parent_member_sets(
    module: &Module,
    index: &ClassIndex<'_>,
    method_name_sets: &HashMap<String, HashSet<String>>,
    instance_field_sets: &HashMap<String, HashSet<String>>,
    static_method_owner_map: &HashMap<String, HashMap<String, String>>,
    static_field_owner_map: &HashMap<String, HashMap<String, String>>,
    type_defs: &BTreeMap<String, ExternalTypeDef>,
) -> Result<HashMap<String, HashSet<String>>, CoreError> {
    let missing = |what: &str, class: &str| {
        CoreError::Project(format!("no {what} computed for class '{class}'"))
    };
    let mut result = HashMap::new();
    for class in &module.classes {
        let qualified = qualified_class_name(class);
        let parent_members = if let Some(ref sc) = class.super_class {
            match index.resolve_parent(sc) {
                Some(parent) => {
                    // In-module parent: union of instance methods, instance fields,
                    // and static methods (for static override detection).
                    let parent_q = qualified_class_name(parent);
                    let mut names = method_name_sets
                        .get(&parent_q)
                        .ok_or_else(|| missing("method set", &parent_q))?
                        .clone();
                    names.extend(
                        instance_field_sets
                            .get(&parent_q)
                            .ok_or_else(|| missing("instance field set", &parent_q))?
                            .iter()
                            .cloned(),
                    );
                    names.extend(
                        static_method_owner_map
                            .get(&parent_q)
                            .ok_or_else(|| missing("static method owners", &parent_q))?
                            .keys()
                            .cloned(),
                    );
                    names.extend(
                        static_field_owner_map
                            .get(&parent_q)
                            .ok_or_else(|| missing("static field owners", &parent_q))?
                            .keys()
                            .cloned(),
                    );
                    names
                }
                None => {
                    // External parent: walk type_defs collecting methods and fields.
                    let short = sc.rsplit("::").next().unwrap_or(sc);
                    let mut names = HashSet::new();
                    walk_external(Some(short), type_defs, |def| {
                        names.extend(def.methods.keys().cloned());
                        names.extend(def.fields.keys().cloned());
                    })?;
                    names
                }
            }
        } else {
            HashSet::new()
        };
        result.insert(qualified, parent_members);
    }
    Ok(result)
}

/// Build a mapping from qualified class name → map of static method short names
/// to the owning class short name, across the full ancestor chain.  Most-derived
/// class wins when multiple ancestors define the same static method.
fn build_static_method_owner_map(
    module: &Module,
    index: &ClassIndex<'_>,
) -> Result<HashMap<String, HashMap<String, String>>, CoreError> {
    let mut result = HashMap::new();
    for class in index.classes {
        let mut owners: HashMap<String, String> = HashMap::new();
        for current in index.ancestry(class)?.chain {
            for &fid in &current.methods {
                let f = class_function(module, current, fid)?;
                if f.method_kind == MethodKind::Static {
                    let short = f.name.rsplit("::").next().unwrap_or(&f.name);
                    owners
                        .entry(short.to_string())
                        .or_insert_with(|| current.name.clone());
                }
            }
        }
        result.insert(qualified_class_name(class), owners);
    }
    Ok(result)
}

/// Build a mapping from qualified class name → map of static field short name →
/// owning class short name, walking the ancestor chain. This mirrors
/// `build_static_method_owner_map` but for static fields (both `readonly` with
/// values and mutable ones assigned in cinit).
fn build_static_field_owner_map(
    index: &ClassIndex<'_>,
) -> Result<HashMap<String, HashMap<String, String>>, CoreError> {
    let mut result = HashMap::new();
    for class in index.classes {
        let mut owners: HashMap<String, String> = HashMap::new();
        for current in index.ancestry(class)?.chain {
            for f in &current.static_fields {
                owners
                    .entry(f.name.clone())
                    .or_insert_with(|| current.name.clone());
            }
        }
        result.insert(qualified_class_name(class), owners);
    }
    Ok(result)
}

/// Build a mapping from qualified class name → set of all instance field short
/// names visible through the class hierarchy (own fields + all ancestor fields).
fn build_instance_field_sets(
    module: &Module,
    index: &ClassIndex<'_>,
    type_defs: &BTreeMap<String, ExternalTypeDef>,
) -> Result<HashMap<String, HashSet<String>>, CoreError> {
    let mut result = HashMap::new();
    for class in index.classes {
        let mut fields = HashSet::new();
        let ancestry = index.ancestry(class)?;
        for current in &ancestry.chain {
            let decl = module.types.get(current.type_id).ok_or_else(|| {
                CoreError::Project(format!(
                    "class '{}' has type id {:?}, which is not in the module type table",
                    qualified_class_name(current),
                    current.type_id
                ))
            })?;
            for field in decl.fields() {
                fields.insert(field.name.clone());
            }
        }
        walk_external(ancestry.external_parent, type_defs, |def| {
            fields.extend(def.fields.keys().cloned());
        })?;
        result.insert(qualified_class_name(class), fields);
    }
    Ok(result)
}
