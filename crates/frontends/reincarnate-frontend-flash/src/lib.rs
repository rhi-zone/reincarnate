//! Flash/AVM2 frontend for Reincarnate.
//!
//! Reads SWF files, extracts AVM2 (ActionScript 3) bytecode from DoABC tags,
//! and translates the stack-based AVM2 instruction set into register-based
//! reincarnate IR.

pub(crate) mod abc;
pub(crate) mod assets;
pub(crate) mod class;
pub(crate) mod multiname;
pub(crate) mod primitives;
pub(crate) mod scope;
pub(crate) mod translate;

use std::fs;

use reincarnate_core::error::CoreError;
use reincarnate_core::pipeline::{Frontend, FrontendInput, FrontendOutput};
use reincarnate_core::project::EngineOrigin;

use swf::avm2::read::Reader;

/// Flash/AVM2 frontend implementation.
pub struct FlashFrontend;

impl Frontend for FlashFrontend {
    fn supported_engines(&self) -> &[EngineOrigin] {
        &[EngineOrigin::Flash]
    }

    fn extract(&self, input: FrontendInput) -> Result<FrontendOutput, CoreError> {
        let data = fs::read(&input.source)?;

        let swf_buf = swf::decompress_swf(&data[..]).map_err(|e| CoreError::Parse {
            file: input.source.clone(),
            message: format!("SWF decompression failed: {e}"),
        })?;

        let swf = swf::parse_swf(&swf_buf).map_err(|e| CoreError::Parse {
            file: input.source.clone(),
            message: format!("SWF parsing failed: {e}"),
        })?;

        let translate_err = |message: String| CoreError::Translate {
            file: input.source.clone(),
            message,
        };
        // The header carries the stage size and frame rate, which the IR has
        // no place for. They are never dropped silently.
        header_unrepresented(&swf.header).map_err(translate_err)?;
        // Every tag is either consumed below, judged irrelevant, or an error.
        let document_class = check_tags(&swf.tags).map_err(translate_err)?;

        let mut modules = Vec::new();
        let assets = assets::extract_assets(&swf.tags).map_err(translate_err)?;

        // Extract ABC bytecode from DoAbc / DoAbc2 tags.
        let mut abcs = Vec::new();
        for (tag_idx, tag) in swf.tags.iter().enumerate() {
            let abc_data = match tag {
                swf::Tag::DoAbc(data) => Some((*data, format!("abc{tag_idx}"))),
                swf::Tag::DoAbc2(abc2) => {
                    let name = abc2.name.to_string_lossy(swf::UTF_8).to_string();
                    let name = if name.is_empty() {
                        format!("abc{tag_idx}")
                    } else {
                        name
                    };
                    Some((abc2.data, name))
                }
                _ => None,
            };

            if let Some((data, module_name)) = abc_data {
                let mut reader = Reader::new(data);
                let abc = reader.read().map_err(|e| CoreError::Parse {
                    file: input.source.clone(),
                    message: format!("ABC parsing failed in tag {tag_idx}: {e}"),
                })?;
                abcs.push((module_name, abc));
            }
        }

        let program_classes = program_classes(&abcs).map_err(translate_err)?;

        for (module_name, abc) in &abcs {
            let module = class::translate_abc_to_module(
                abc,
                module_name,
                document_class.as_deref(),
                &program_classes,
            )
            .map_err(|e| translate_err(format!("{module_name}: {e}")))?;
            modules.push(module);
        }

        if let Some(document_class) = &document_class {
            if modules.iter().all(|m| m.entry_point.is_none()) {
                return Err(translate_err(format!(
                    "document class `{document_class}` is not defined by any ABC tag"
                )));
            }
        }

        Ok(FrontendOutput {
            modules,
            assets,
            runtime_variant: None,
            frontend_passes: vec![],
        })
    }
}

/// Every class the SWF defines, by qualified name, with its bare name; a
/// reference to any other class names one outside the program. Types are
/// interned by bare name, so a second class with the same bare name, in any ABC
/// tag, is an error.
fn program_classes(
    abcs: &[(String, swf::avm2::types::AbcFile)],
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut classes = std::collections::BTreeMap::new();
    let mut first_definition: std::collections::HashMap<String, (String, String)> =
        std::collections::HashMap::new();
    for (module_name, abc) in abcs {
        let defined = class::defined_classes(abc).map_err(|e| format!("{module_name}: {e}"))?;
        for class in defined {
            if let Some((first_module, first_qualified)) = first_definition.insert(
                class.short.clone(),
                (module_name.clone(), class.qualified.clone()),
            ) {
                return Err(format!(
                    "more than one class is named `{}`: `{first_qualified}` in {first_module} and `{}` in {module_name}",
                    class.short, class.qualified
                ));
            }
            classes.insert(class.qualified, class.short);
        }
    }
    Ok(classes)
}

/// The SWF header (stage size, frame rate) is not represented in the IR, so a
/// file carrying one cannot be translated faithfully.
fn header_unrepresented(header: &swf::HeaderExt) -> Result<(), String> {
    Err(format!(
        "the SWF header (stage {:?}, {} frames per second) has no IR representation",
        header.stage_size(),
        header.frame_rate()
    ))
}

/// The variant name of a tag, for error messages.
fn tag_name(tag: &swf::Tag) -> String {
    let debug = format!("{tag:?}");
    let end = debug.find(['(', ' ', '{']).unwrap_or(debug.len());
    debug[..end].to_string()
}

/// Classify every SWF tag and return the document class (`SymbolClass` id 0).
///
/// A tag is one of:
/// - consumed: `DoAbc`/`DoAbc2` (translated here), the asset-bearing tags
///   (`assets::extract_assets`, which errors on the ones it cannot carry),
///   `SymbolClass` id 0 (document class), `ShowFrame` (exactly one frame, so
///   the main timeline is a single empty frame), `FileAttributes` (must say
///   ActionScript 3, since only AVM2 is translated);
/// - judged irrelevant to program behaviour and output, and skipped: `End`
///   (terminator), `Metadata` (XMP packet), `ProductInfo` and `DebugId`
///   (authoring-tool identification), `EnableDebugger`/`EnableDebugger2`
///   (debugger password), `EnableTelemetry` (profiler password), `Protect`
///   (forbids import into the authoring tool), `ScriptLimits` (bounds on
///   recursion depth and timeout, which only change the outcome of a program
///   that would fault), `NameCharacter` and `DefineFontName` (names and
///   copyright strings for authoring), `JpegTables` (only used by
///   `DefineBits`, which errors);
/// - everything else (display list, timeline, shapes, text, fonts, buttons,
///   video, sound playback, AVM1 code, asset import/export, frame labels,
///   background colour, unknown tags) defines program behaviour or output the
///   IR cannot carry, so it is an error.
fn check_tags(tags: &[swf::Tag]) -> Result<Option<String>, String> {
    let mut document_class: Option<String> = None;
    let mut frames = 0usize;
    for tag in tags {
        match tag {
            swf::Tag::DoAbc(_)
            | swf::Tag::DoAbc2(_)
            | swf::Tag::DefineBits { .. }
            | swf::Tag::DefineBitsJpeg2 { .. }
            | swf::Tag::DefineBitsJpeg3(_)
            | swf::Tag::DefineBitsLossless(_)
            | swf::Tag::DefineSound(_)
            | swf::Tag::DefineBinaryData(_) => {}
            swf::Tag::SymbolClass(links) => {
                for link in links {
                    let name = link.class_name.to_string_lossy(swf::UTF_8).to_string();
                    if link.id != 0 {
                        return Err(format!(
                            "SymbolClass binds class `{name}` to character {}; class-to-character binding has no IR representation",
                            link.id
                        ));
                    }
                    if document_class.replace(name).is_some() {
                        return Err("SymbolClass names more than one document class".to_string());
                    }
                }
            }
            swf::Tag::ShowFrame => frames += 1,
            swf::Tag::FileAttributes(attrs) => {
                if !attrs.contains(swf::FileAttributes::IS_ACTION_SCRIPT_3) {
                    return Err("FileAttributes: the SWF is not ActionScript 3".to_string());
                }
            }
            swf::Tag::End
            | swf::Tag::Metadata(_)
            | swf::Tag::ProductInfo(_)
            | swf::Tag::DebugId(_)
            | swf::Tag::EnableDebugger(_)
            | swf::Tag::EnableTelemetry { .. }
            | swf::Tag::Protect(_)
            | swf::Tag::ScriptLimits { .. }
            | swf::Tag::NameCharacter(_)
            | swf::Tag::DefineFontName { .. }
            | swf::Tag::JpegTables(_) => {}
            swf::Tag::ExportAssets(_)
            | swf::Tag::ImportAssets { .. }
            | swf::Tag::CsmTextSettings(_)
            | swf::Tag::DefineButton(_)
            | swf::Tag::DefineButton2(_)
            | swf::Tag::DefineButtonColorTransform(_)
            | swf::Tag::DefineButtonSound(_)
            | swf::Tag::DefineEditText(_)
            | swf::Tag::DefineFont(_)
            | swf::Tag::DefineFont2(_)
            | swf::Tag::DefineFont4(_)
            | swf::Tag::DefineFontAlignZones { .. }
            | swf::Tag::DefineFontInfo(_)
            | swf::Tag::DefineMorphShape(_)
            | swf::Tag::DefineScalingGrid { .. }
            | swf::Tag::DefineShape(_)
            | swf::Tag::DefineSprite(_)
            | swf::Tag::DefineText(_)
            | swf::Tag::DefineText2(_)
            | swf::Tag::DefineVideoStream(_)
            | swf::Tag::DoAction(_)
            | swf::Tag::DoInitAction { .. }
            | swf::Tag::SetBackgroundColor(_)
            | swf::Tag::SetTabIndex { .. }
            | swf::Tag::SoundStreamBlock(_)
            | swf::Tag::SoundStreamHead(_)
            | swf::Tag::SoundStreamHead2(_)
            | swf::Tag::StartSound(_)
            | swf::Tag::StartSound2 { .. }
            | swf::Tag::PlaceObject(_)
            | swf::Tag::RemoveObject(_)
            | swf::Tag::VideoFrame(_)
            | swf::Tag::FrameLabel(_)
            | swf::Tag::DefineSceneAndFrameLabelData(_)
            | swf::Tag::Unknown { .. } => {
                return Err(format!(
                    "{} tag: no IR representation for this part of the SWF",
                    tag_name(tag)
                ));
            }
        }
    }
    if frames != 1 {
        return Err(format!(
            "the main timeline has {frames} frames; only a single-frame timeline is translated"
        ));
    }
    Ok(document_class)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_frame_with_irrelevant_tags_is_accepted() {
        let tags = [
            swf::Tag::FileAttributes(swf::FileAttributes::IS_ACTION_SCRIPT_3),
            swf::Tag::ScriptLimits {
                max_recursion_depth: 1000,
                timeout_in_seconds: 60,
            },
            swf::Tag::ShowFrame,
            swf::Tag::End,
        ];
        assert_eq!(check_tags(&tags).unwrap(), None);
    }

    #[test]
    fn display_list_tags_are_errors() {
        let tags = [
            swf::Tag::SetBackgroundColor(swf::Color::from_rgba(0)),
            swf::Tag::ShowFrame,
        ];
        let err = check_tags(&tags).unwrap_err();
        assert!(
            err.contains("SetBackgroundColor"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn multi_frame_timeline_is_an_error() {
        let tags = [swf::Tag::ShowFrame, swf::Tag::ShowFrame];
        assert!(check_tags(&tags).unwrap_err().contains("2 frames"));
    }

    #[test]
    fn avm1_file_is_an_error() {
        let tags = [
            swf::Tag::FileAttributes(swf::FileAttributes::empty()),
            swf::Tag::ShowFrame,
        ];
        assert!(check_tags(&tags).unwrap_err().contains("ActionScript 3"));
    }

    fn abc_defining(classes: &[(&str, &str)]) -> swf::avm2::types::AbcFile {
        use swf::avm2::types::*;
        let mut pool = ConstantPool {
            ints: vec![],
            uints: vec![],
            doubles: vec![],
            strings: vec![],
            namespaces: vec![],
            namespace_sets: vec![],
            multinames: vec![],
        };
        let mut instances = vec![];
        for (package, name) in classes {
            pool.strings.push(package.as_bytes().to_vec());
            let package_str = Index::new(pool.strings.len() as u32);
            pool.strings.push(name.as_bytes().to_vec());
            let name_str = Index::new(pool.strings.len() as u32);
            pool.namespaces.push(Namespace::Package(package_str));
            let namespace = Index::new(pool.namespaces.len() as u32);
            pool.multinames.push(Multiname::QName {
                namespace,
                name: name_str,
            });
            instances.push(Instance {
                name: Index::new(pool.multinames.len() as u32),
                super_name: Index::new(0),
                is_sealed: true,
                is_final: false,
                is_interface: false,
                protected_namespace: None,
                interfaces: vec![],
                init_method: Index::new(0),
                traits: vec![],
            });
        }
        AbcFile {
            major_version: 46,
            minor_version: 16,
            constant_pool: pool,
            methods: vec![],
            metadata: vec![],
            instances,
            classes: vec![],
            scripts: vec![],
            method_bodies: vec![],
        }
    }

    #[test]
    fn duplicate_class_names_across_abc_tags_are_errors() {
        let abcs = vec![
            ("a".to_string(), abc_defining(&[("p", "Foo")])),
            ("b".to_string(), abc_defining(&[("q", "Bar"), ("q", "Foo")])),
        ];
        let err = program_classes(&abcs).unwrap_err();
        assert!(err.contains("more than one class is named `Foo`"), "{err}");

        let distinct = vec![
            ("a".to_string(), abc_defining(&[("p", "Foo")])),
            ("b".to_string(), abc_defining(&[("q", "Bar")])),
        ];
        assert_eq!(program_classes(&distinct).unwrap().len(), 2);
    }
}
