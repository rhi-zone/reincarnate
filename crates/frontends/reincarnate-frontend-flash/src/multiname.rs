//! Multiname and namespace resolution from AVM2 constant pools.

use std::collections::HashSet;

use swf::avm2::types::{ConstantPool, Index, Multiname, Namespace};

/// A resolved name from an AVM2 multiname.
#[derive(Debug, Clone)]
pub enum ResolvedName {
    /// Fully resolved at compile time: `"ns::name"` or just `"name"`.
    Static(String),
    /// Name is known but namespace comes from the runtime stack.
    RuntimeQualified,
    /// Both name and namespace come from the runtime stack.
    RuntimeLate,
}

/// AVM2 namespace kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NsKind {
    Package,
    PackageInternal,
    Protected,
    Private,
    Explicit,
    StaticProtected,
    Namespace,
}

/// A fully resolved qualified name with structured namespace info.
#[derive(Debug, Clone)]
pub struct QualifiedName {
    /// Package segments split by `.` (e.g. `["flash", "display"]`).
    pub namespace: Vec<String>,
    /// Bare name (e.g. `"Sprite"`).
    pub name: String,
    /// What kind of AVM2 namespace this came from.
    pub ns_kind: NsKind,
}

/// Look up a string in the constant pool by index.
///
/// The ABC constant pool does not store entry 0, so index 0 and any index
/// past the pool are errors, as is a string that is not valid UTF-8.
pub fn pool_string(pool: &ConstantPool, index: &Index<String>) -> Result<String, String> {
    let i = index.0 as usize;
    let bytes = i
        .checked_sub(1)
        .and_then(|i| pool.strings.get(i))
        .ok_or_else(|| {
            format!(
                "string constant-pool index {i} is out of range ({} strings)",
                pool.strings.len()
            )
        })?;
    String::from_utf8(bytes.clone())
        .map_err(|e| format!("string constant-pool entry {i} is not valid UTF-8: {e}"))
}

/// Resolve a namespace to its string representation.
pub fn resolve_namespace(pool: &ConstantPool, ns: &Namespace) -> Result<String, String> {
    let idx = match ns {
        Namespace::Namespace(i)
        | Namespace::Package(i)
        | Namespace::PackageInternal(i)
        | Namespace::Protected(i)
        | Namespace::Explicit(i)
        | Namespace::StaticProtected(i)
        | Namespace::Private(i) => i,
    };
    pool_string(pool, idx)
}

/// Get the `NsKind` of an AVM2 namespace.
pub fn namespace_kind(ns: &Namespace) -> NsKind {
    match ns {
        Namespace::Package(_) => NsKind::Package,
        Namespace::PackageInternal(_) => NsKind::PackageInternal,
        Namespace::Protected(_) => NsKind::Protected,
        Namespace::Private(_) => NsKind::Private,
        Namespace::Explicit(_) => NsKind::Explicit,
        Namespace::StaticProtected(_) => NsKind::StaticProtected,
        Namespace::Namespace(_) => NsKind::Namespace,
    }
}

/// Look up a namespace from the constant pool by index. Index 0 is the "any
/// namespace" wildcard, which has no resolved name, so it is an error here.
fn pool_namespace<'a>(
    pool: &'a ConstantPool,
    index: &Index<Namespace>,
) -> Result<&'a Namespace, String> {
    let i = index.0 as usize;
    i.checked_sub(1)
        .and_then(|i| pool.namespaces.get(i))
        .ok_or_else(|| {
            format!(
                "namespace constant-pool index {i} is out of range ({} namespaces) or the any-namespace wildcard",
                pool.namespaces.len()
            )
        })
}

/// Look up a multiname from the constant pool by index.
pub fn pool_multiname<'a>(
    pool: &'a ConstantPool,
    index: &Index<Multiname>,
) -> Result<&'a Multiname, String> {
    let i = index.0 as usize;
    i.checked_sub(1)
        .and_then(|i| pool.multinames.get(i))
        .ok_or_else(|| {
            format!(
                "multiname constant-pool index {i} is out of range ({} multinames) or the any-name wildcard",
                pool.multinames.len()
            )
        })
}

/// The single namespace of a multiname's namespace set.
///
/// A multiname lookup searches every namespace in the set, so only a set with
/// exactly one member is equivalent to a qualified name.
fn single_namespace<'a>(
    pool: &'a ConstantPool,
    set: &Index<swf::avm2::types::NamespaceSet>,
) -> Result<&'a Namespace, String> {
    let i = set.0 as usize;
    let members = i
        .checked_sub(1)
        .and_then(|i| pool.namespace_sets.get(i))
        .ok_or_else(|| {
            format!(
                "namespace-set constant-pool index {i} is out of range ({} sets)",
                pool.namespace_sets.len()
            )
        })?;
    match members.as_slice() {
        [only] => pool_namespace(pool, only),
        _ => Err(format!(
            "namespace set {i} has {} namespaces; a lookup across several namespaces has no single resolved name",
            members.len()
        )),
    }
}

fn qualify(ns_str: String, name_str: String) -> String {
    if ns_str.is_empty() {
        name_str
    } else {
        format!("{ns_str}::{name_str}")
    }
}

/// A class is named by a package namespace; every other namespace kind names
/// a member (private, protected, custom) or an internal-scoped binding, and
/// resolving it to a string would flatten the kind away.
fn class_namespace<'a>(ns: &'a Namespace, name: &str) -> Result<&'a Namespace, String> {
    match ns {
        Namespace::Package(_) | Namespace::PackageInternal(_) => Ok(ns),
        other => Err(format!(
            "`{name}` is in a {:?} namespace; only a package namespace names a class, and the namespace kind would be flattened into the name",
            namespace_kind(other)
        )),
    }
}

/// Resolve a class-naming multiname to a string suitable for IR names.
pub fn resolve_multiname(pool: &ConstantPool, mn: &Multiname) -> Result<ResolvedName, String> {
    match mn {
        Multiname::QName { namespace, name } => {
            let name_str = pool_string(pool, name)?;
            let ns = class_namespace(pool_namespace(pool, namespace)?, &name_str)?;
            let ns_str = resolve_namespace(pool, ns)?;
            Ok(ResolvedName::Static(qualify(ns_str, name_str)))
        }
        Multiname::QNameA { .. } | Multiname::MultinameA { .. } | Multiname::MultinameLA { .. } => {
            Err("attribute multinames (`@name`) have no IR representation".to_string())
        }
        Multiname::RTQNameA { .. } | Multiname::RTQNameLA => {
            Err("attribute multinames (`@name`) have no IR representation".to_string())
        }
        Multiname::RTQName { name } => {
            pool_string(pool, name)?;
            Ok(ResolvedName::RuntimeQualified)
        }
        Multiname::RTQNameL => Ok(ResolvedName::RuntimeLate),
        Multiname::Multiname {
            namespace_set,
            name,
        } => {
            let name_str = pool_string(pool, name)?;
            let ns = class_namespace(single_namespace(pool, namespace_set)?, &name_str)?;
            let ns_str = resolve_namespace(pool, ns)?;
            Ok(ResolvedName::Static(qualify(ns_str, name_str)))
        }
        Multiname::MultinameL { .. } => Ok(ResolvedName::RuntimeLate),
        Multiname::TypeName { .. } => {
            Err("generic type instantiations (`Vector.<T>`) have no IR representation".to_string())
        }
    }
}

/// Resolve a class-naming multiname index to a static string. A runtime
/// multiname, a non-package namespace, the any-name wildcard or a bad index is
/// an error.
pub fn resolve_class_ref(pool: &ConstantPool, index: &Index<Multiname>) -> Result<String, String> {
    match resolve_multiname(pool, pool_multiname(pool, index)?)? {
        ResolvedName::Static(s) => Ok(s),
        ResolvedName::RuntimeQualified | ResolvedName::RuntimeLate => Err(format!(
            "multiname {} has runtime name components where a static name is required",
            index.0
        )),
    }
}

/// How a multiname's runtime components should be handled.
#[derive(Debug, Clone)]
pub enum MultinameKind {
    /// Fully resolved at compile time, no extra stack pops.
    Named(String),
    /// Name is known but the namespace comes from the runtime stack.
    RuntimeNs,
    /// The property name/index comes from the runtime stack (pop 1).
    RuntimeName,
    /// Both name and namespace come from the runtime stack (pop 2: name first, then namespace).
    RuntimeBoth,
}

/// The name of a member accessed through a multiname.
///
/// Member definitions are named without their namespace, so a reference is
/// only equivalent to the definition when its namespace is the empty package
/// namespace. Any other namespace is either a namespaced member (private,
/// protected, internal, custom), whose kind the bare name would flatten away,
/// or a package-level reference (a class or function, possibly outside the
/// program), which a member name cannot express.
fn member_name(
    pool: &ConstantPool,
    ns: &Namespace,
    name: &Index<String>,
) -> Result<String, String> {
    let name_str = pool_string(pool, name)?;
    let ns_str = resolve_namespace(pool, ns)?;
    if matches!(ns, Namespace::Package(_)) && ns_str.is_empty() {
        Ok(name_str)
    } else {
        Err(format!(
            "`{ns_str}::{name_str}` is in a {:?} namespace; members are defined by their bare name, so a namespaced reference matches no definition (and a package-qualified one may name a class outside the program)",
            namespace_kind(ns)
        ))
    }
}

/// Classify a multiname for property access: how many values to pop from the
/// runtime stack, and whether the access is named or indexed.
///
/// A runtime-name multiname (`MultinameL`) searches its namespace set for the
/// runtime name, so the set must have exactly one member for the access to be
/// equivalent to an unqualified indexed access.
pub fn classify_multiname(
    pool: &ConstantPool,
    index: &Index<Multiname>,
) -> Result<MultinameKind, String> {
    match pool_multiname(pool, index)? {
        Multiname::QName { namespace, name } => Ok(MultinameKind::Named(member_name(
            pool,
            pool_namespace(pool, namespace)?,
            name,
        )?)),
        Multiname::Multiname {
            namespace_set,
            name,
        } => Ok(MultinameKind::Named(member_name(
            pool,
            single_namespace(pool, namespace_set)?,
            name,
        )?)),
        Multiname::TypeName { .. } => {
            Err("generic type instantiations (`Vector.<T>`) have no IR representation".to_string())
        }
        Multiname::QNameA { .. }
        | Multiname::MultinameA { .. }
        | Multiname::RTQNameA { .. }
        | Multiname::RTQNameLA
        | Multiname::MultinameLA { .. } => {
            Err("attribute multinames (`@name`) have no IR representation".to_string())
        }
        Multiname::RTQName { .. } => Ok(MultinameKind::RuntimeNs),
        Multiname::RTQNameL => Ok(MultinameKind::RuntimeBoth),
        Multiname::MultinameL { namespace_set } => {
            single_namespace(pool, namespace_set)?;
            Ok(MultinameKind::RuntimeName)
        }
    }
}

/// Resolve a multiname index to a structured `QualifiedName`.
///
/// Class and trait names are always qualified names; anything else, an
/// unresolvable index or a bad pool entry is an error.
pub fn resolve_multiname_structured(
    pool: &ConstantPool,
    index: &Index<Multiname>,
) -> Result<QualifiedName, String> {
    match pool_multiname(pool, index)? {
        Multiname::QName { namespace, name } => {
            let name_str = pool_string(pool, name)?;
            let ns = pool_namespace(pool, namespace)?;
            let ns_str = resolve_namespace(pool, ns)?;
            let namespace_segments = if ns_str.is_empty() {
                Vec::new()
            } else {
                ns_str.split('.').map(String::from).collect()
            };
            Ok(QualifiedName {
                namespace: namespace_segments,
                name: name_str,
                ns_kind: namespace_kind(ns),
            })
        }
        other => Err(format!(
            "multiname {} is {other:?}, not a qualified name",
            index.0
        )),
    }
}

/// Resolve a multiname index to an IR `Type`. Index 0 is the `*` type.
///
/// Only the AS3 primitive types have an IR type of their own. `Object` and the
/// program's own classes are left untyped (`InferVar`): the declaration is not
/// evidence of the value's type, and a `TypeId` is unavailable without module
/// access. `Array` is an error, because the IR array has a uniform element
/// type and an AS3 Array does not. Any other class is defined outside the
/// program, and a reference to it has no IR representation, so it is an error.
pub fn resolve_type(
    pool: &ConstantPool,
    index: &Index<Multiname>,
    program_classes: &HashSet<String>,
) -> Result<reincarnate_core::ir::Type, String> {
    use reincarnate_core::ir::Type;

    if index.0 == 0 {
        return Ok(Type::fresh_var());
    }

    let name = resolve_class_ref(pool, index)?;
    Ok(match name.as_str() {
        "int" => Type::Int(32),
        "uint" => Type::UInt(32),
        "Number" => Type::Float(64),
        "Boolean" => Type::Bool,
        "String" => Type::String,
        "void" => Type::Void,
        "Array" => {
            return Err(
                "type `Array` has no IR type: the IR array has a uniform element type, while an AS3 Array is sparse and carries dynamic properties"
                    .to_string(),
            );
        }
        "Object" => Type::fresh_var(),
        _ if program_classes.contains(&name) => Type::fresh_var(),
        _ => {
            return Err(format!(
                "type `{name}` is a class defined outside the program; an external class reference has no IR representation"
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use swf::avm2::types::{ConstantPool, Index, Multiname, Namespace};

    fn empty_pool() -> ConstantPool {
        ConstantPool {
            ints: vec![],
            uints: vec![],
            doubles: vec![],
            strings: vec![],
            namespaces: vec![],
            namespace_sets: vec![],
            multinames: vec![],
        }
    }

    #[test]
    fn resolve_qname_public() {
        let mut pool = empty_pool();
        pool.strings.push(b"".to_vec()); // index 1: empty namespace
        pool.strings.push(b"myFunc".to_vec()); // index 2
        pool.namespaces.push(Namespace::Package(Index::new(1))); // index 1

        let mn = Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(2),
        };

        match resolve_multiname(&pool, &mn).unwrap() {
            ResolvedName::Static(s) => assert_eq!(s, "myFunc"),
            other => panic!("expected Static, got {other:?}"),
        }
    }

    #[test]
    fn resolve_qname_with_namespace() {
        let mut pool = empty_pool();
        pool.strings.push(b"flash.display".to_vec()); // index 1
        pool.strings.push(b"Sprite".to_vec()); // index 2
        pool.namespaces.push(Namespace::Package(Index::new(1))); // index 1

        let mn = Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(2),
        };

        match resolve_multiname(&pool, &mn).unwrap() {
            ResolvedName::Static(s) => assert_eq!(s, "flash.display::Sprite"),
            other => panic!("expected Static, got {other:?}"),
        }
    }

    #[test]
    fn resolve_rtqname() {
        let mut pool = empty_pool();
        pool.strings.push(b"dynProp".to_vec()); // index 1

        let mn = Multiname::RTQName {
            name: Index::new(1),
        };

        match resolve_multiname(&pool, &mn).unwrap() {
            ResolvedName::RuntimeQualified => {}
            other => panic!("expected RuntimeQualified, got {other:?}"),
        }
    }

    #[test]
    fn resolve_type_mapping() {
        use reincarnate_core::ir::Type;

        let mut pool = empty_pool();
        pool.strings.push(b"int".to_vec()); // 1
        pool.strings.push(b"Number".to_vec()); // 2
        pool.strings.push(b"Boolean".to_vec()); // 3
        pool.strings.push(b"String".to_vec()); // 4
        pool.strings.push(b"void".to_vec()); // 5
        pool.strings.push(b"MyClass".to_vec()); // 6
        pool.strings.push(b"".to_vec()); // 7: empty (public) namespace name

        // QNames with empty namespace (public)
        pool.namespaces.push(Namespace::Package(Index::new(7))); // ns 1 with empty string

        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(1),
        }); // mn 1 = int
        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(2),
        }); // mn 2 = Number
        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(3),
        }); // mn 3 = Boolean
        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(4),
        }); // mn 4 = String
        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(5),
        }); // mn 5 = void
        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(6),
        }); // mn 6 = MyClass

        let classes: HashSet<String> = ["MyClass".to_string()].into();
        let ty = |i| resolve_type(&pool, &Index::new(i), &classes).unwrap();
        // Every InferVar placeholder compares equal (id 0); this pins "untyped", not a shared variable.
        assert_eq!(ty(0), Type::fresh_var()); // index 0 = *
        assert_eq!(ty(1), Type::Int(32));
        assert_eq!(ty(2), Type::Float(64));
        assert_eq!(ty(3), Type::Bool);
        assert_eq!(ty(4), Type::String);
        assert_eq!(ty(5), Type::Void);
        // The program's own class types are left untyped.
        assert_eq!(ty(6), Type::fresh_var());
        // A class outside the program is an error, as is a bad index.
        assert!(resolve_type(&pool, &Index::new(6), &HashSet::new()).is_err());
        assert!(resolve_type(&pool, &Index::new(7), &classes).is_err());
    }

    #[test]
    fn pool_string_rejects_bad_indices() {
        let mut pool = empty_pool();
        pool.strings.push(b"a".to_vec());
        assert_eq!(pool_string(&pool, &Index::new(1)).unwrap(), "a");
        assert!(pool_string(&pool, &Index::new(0)).is_err());
        assert!(pool_string(&pool, &Index::new(2)).is_err());
        pool.strings.push(vec![0xff, 0xfe]);
        assert!(pool_string(&pool, &Index::new(2)).is_err());
    }

    #[test]
    fn namespace_set_multiname_needs_a_single_namespace() {
        let mut pool = empty_pool();
        pool.strings.push(b"".to_vec()); // 1
        pool.strings.push(b"pkg".to_vec()); // 2
        pool.strings.push(b"foo".to_vec()); // 3
        pool.namespaces.push(Namespace::Package(Index::new(1))); // ns 1
        pool.namespaces.push(Namespace::Package(Index::new(2))); // ns 2
        pool.namespace_sets.push(vec![Index::new(2)]); // set 1: one namespace
        pool.namespace_sets.push(vec![Index::new(1), Index::new(2)]); // set 2: two
        pool.namespace_sets.push(vec![]); // set 3: empty

        let mn = |set| Multiname::Multiname {
            namespace_set: Index::new(set),
            name: Index::new(3),
        };
        match resolve_multiname(&pool, &mn(1)).unwrap() {
            ResolvedName::Static(s) => assert_eq!(s, "pkg::foo"),
            other => panic!("expected Static, got {other:?}"),
        }
        assert!(resolve_multiname(&pool, &mn(2)).is_err());
        assert!(resolve_multiname(&pool, &mn(3)).is_err());
        assert!(resolve_multiname(&pool, &mn(4)).is_err());
    }

    #[test]
    fn attribute_multinames_are_rejected() {
        let mut pool = empty_pool();
        pool.strings.push(b"".to_vec());
        pool.strings.push(b"attr".to_vec());
        pool.namespaces.push(Namespace::Package(Index::new(1)));
        let mn = Multiname::QNameA {
            namespace: Index::new(1),
            name: Index::new(2),
        };
        assert!(resolve_multiname(&pool, &mn).is_err());
    }

    #[test]
    fn member_references_need_the_empty_package_namespace() {
        let mut pool = empty_pool();
        pool.strings.push(b"".to_vec()); // 1
        pool.strings.push(b"flash.utils".to_vec()); // 2
        pool.strings.push(b"foo".to_vec()); // 3
        pool.namespaces.push(Namespace::Package(Index::new(1))); // ns 1: public
        pool.namespaces.push(Namespace::Package(Index::new(2))); // ns 2: package
        pool.namespaces.push(Namespace::Private(Index::new(1))); // ns 3: private
        let qname = |ns| Multiname::QName {
            namespace: Index::new(ns),
            name: Index::new(3),
        };
        pool.multinames.push(qname(1));
        pool.multinames.push(qname(2));
        pool.multinames.push(qname(3));
        match classify_multiname(&pool, &Index::new(1)).unwrap() {
            MultinameKind::Named(n) => assert_eq!(n, "foo"),
            other => panic!("expected Named, got {other:?}"),
        }
        assert!(classify_multiname(&pool, &Index::new(2)).is_err());
        assert!(classify_multiname(&pool, &Index::new(3)).is_err());
    }
}
