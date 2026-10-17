pub mod extract;
pub(crate) mod harlowe;
pub(crate) mod html_util;
pub mod sugarcube;

use std::fs;
use std::path::PathBuf;

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::{
    EntryPoint, Function, FunctionBuilder, FunctionSig, ModuleBuilder, Type, Visibility,
};
use reincarnate_core::pipeline::{Frontend, FrontendInput, FrontendOutput};
use reincarnate_core::project::{Asset, AssetCatalog, AssetKind, EngineOrigin};

use sugarcube::translate;

/// Extract a single line of source context around `[start..end]`, truncated to 80 chars.
fn source_context_snippet(source: &str, start: usize, end: usize) -> String {
    let src = source.as_bytes();
    let len = src.len();
    let line_start = src[..start.min(len)]
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let line_end = src[end.min(len)..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|i| end + i)
        .unwrap_or(len);
    let line = source[line_start..line_end.min(len)].trim();
    if line.chars().count() > 80 {
        format!("{}…", line.chars().take(80).collect::<String>())
    } else {
        line.to_string()
    }
}

/// The error for a function whose translation hit constructs this frontend does not
/// implement. `location` names the function; `errors` names each unhandled construct.
pub(crate) fn translation_error(location: &str, errors: &[String]) -> CoreError {
    CoreError::Translate {
        file: PathBuf::from(location),
        message: errors.join("; "),
    }
}

fn parse_error(input: &FrontendInput, errors: &[String]) -> CoreError {
    CoreError::Parse {
        file: input.source.clone(),
        message: errors.join("\n"),
    }
}

fn option_error(input: &FrontendInput, key: &str, what: &str) -> CoreError {
    CoreError::Parse {
        file: input.source.clone(),
        message: format!("option `{key}` {what}"),
    }
}

fn hal_error(input: &FrontendInput, passage: &str, what: &str) -> CoreError {
    CoreError::Parse {
        file: input.source.clone(),
        message: format!("passage '{passage}': {what}"),
    }
}

/// Passages are registered by name, so a repeated name would silently shadow another
/// passage.
fn check_unique_passage_names(
    story: &extract::Story,
    input: &FrontendInput,
) -> Result<(), CoreError> {
    let mut seen = std::collections::HashSet::new();
    for p in &story.passages {
        if !seen.insert(p.name.as_str()) {
            return Err(CoreError::Parse {
                file: input.source.clone(),
                message: format!("passage '{}' is defined more than once", p.name),
            });
        }
    }
    Ok(())
}

/// The name of the passage `startnode` refers to. A story whose start passage does
/// not exist cannot be translated.
fn find_start_passage(story: &extract::Story, input: &FrontendInput) -> Result<String, CoreError> {
    story
        .passages
        .iter()
        .find(|p| p.pid == story.start_pid)
        .map(|p| p.name.clone())
        .ok_or_else(|| CoreError::Parse {
            file: input.source.clone(),
            message: format!("startnode {} matches no passage", story.start_pid),
        })
}

/// Twine frontend — extracts stories from compiled Twine HTML files.
///
/// Supports SugarCube and Harlowe story formats. The story format is
/// auto-detected from the `format` attribute of `<tw-storydata>`.
pub struct TwineFrontend;

impl Frontend for TwineFrontend {
    fn supported_engines(&self) -> &[EngineOrigin] {
        &[EngineOrigin::Twine]
    }

    fn extract(&self, input: FrontendInput) -> Result<FrontendOutput, CoreError> {
        let html = fs::read_to_string(&input.source)?;

        let story = extract::extract_story(&html).map_err(|e| CoreError::Parse {
            file: input.source.clone(),
            message: e.to_string(),
        })?;

        match story.format.as_str() {
            "SugarCube" => self.extract_sugarcube(&story, &input),
            "Harlowe" => self.extract_harlowe(&story, &input),
            other => Err(CoreError::Parse {
                file: Default::default(),
                message: format!(
                    "unsupported Twine story format: {other:?} \
                     (supported: SugarCube, Harlowe)"
                ),
            }),
        }
    }
}

impl TwineFrontend {
    fn extract_sugarcube(
        &self,
        story: &extract::Story,
        input: &FrontendInput,
    ) -> Result<FrontendOutput, CoreError> {
        let mut mb = ModuleBuilder::new(&story.name);
        let mut start_func_id = None;
        let mut assets = AssetCatalog::new();

        // Find start passage name
        check_unique_passage_names(story, input)?;
        let start_passage_name = find_start_passage(story, input)?;

        // Story JavaScript runs before any passage and can redefine built-in macros,
        // `setup`, `State` and anything else the translated passages were lowered
        // against. Detecting that by name is bypassable (`window["Mac" + "ro"]`), so
        // any non-blank user script is refused.
        for (i, script) in story.user_scripts.iter().enumerate() {
            if !script.trim().is_empty() {
                return Err(CoreError::Parse {
                    file: input.source.clone(),
                    message: format!(
                        "user script {i}: story JavaScript is not supported (it can redefine \
                         the macros and globals the passages are translated against)"
                    ),
                });
            }
        }

        // Parse every translatable passage first: any parse error aborts translation.
        let mut parsed = Vec::new();
        let mut parse_errors: Vec<String> = Vec::new();
        for passage in &story.passages {
            if passage
                .tags
                .iter()
                .any(|t| matches!(t.as_str(), "stylesheet" | "Twine.private" | "annotation"))
            {
                continue;
            }
            let ast = sugarcube::parse_passage(&passage.source);
            for err in &ast.errors {
                let snippet = source_context_snippet(&passage.source, err.span.start, err.span.end);
                parse_errors.push(format!(
                    "passage '{}': {}\n  {}",
                    passage.name, err, snippet
                ));
            }
            parsed.push((passage.name.clone(), ast));
        }
        if !parse_errors.is_empty() {
            return Err(parse_error(input, &parse_errors));
        }

        // Every `<<widget>>` defined anywhere in the story.
        // Widgets are registered in the passage registry under their own name, so a
        // repeated widget name or a widget named like a passage would shadow one another.
        let mut widget_list = Vec::new();
        for (_, ast) in &parsed {
            translate::collect_widget_names(&ast.body, &mut widget_list);
        }
        let mut widget_names = std::collections::HashSet::new();
        for name in widget_list {
            if !widget_names.insert(name.clone()) {
                return Err(CoreError::Parse {
                    file: input.source.clone(),
                    message: format!("widget '{name}' is defined more than once"),
                });
            }
            if story.passages.iter().any(|p| p.name == name) {
                return Err(CoreError::Parse {
                    file: input.source.clone(),
                    message: format!("widget '{name}' has the same name as a passage"),
                });
            }
        }

        // Translate each passage → Function
        for passage in &story.passages {
            // Collect stylesheet passages as assets
            if passage.tags.iter().any(|t| t == "stylesheet") {
                if !passage.source.trim().is_empty() {
                    let safe_name = passage.name.replace(['/', '\\', ' '], "_");
                    assets.add(Asset {
                        id: format!("stylesheet:{}", passage.name),
                        kind: AssetKind::Stylesheet,
                        original_name: passage.name.clone(),
                        path: PathBuf::from(format!("assets/styles/{safe_name}.css")),
                        size: passage.source.len() as u64,
                        data: passage.source.as_bytes().to_vec(),
                    });
                }
                continue;
            }

            // Skip other special tag passages
            if passage
                .tags
                .iter()
                .any(|t| matches!(t.as_str(), "Twine.private" | "annotation"))
            {
                continue;
            }

            let Some((_, ast)) = parsed.iter().find(|(n, _)| n == &passage.name) else {
                return Err(CoreError::Parse {
                    file: input.source.clone(),
                    message: format!("passage '{}' was not parsed", passage.name),
                });
            };

            let func_name = translate::passage_func_name(&passage.name);
            let result = translate::translate_passage(&passage.name, ast, &widget_names)?;
            let func_id = mb.add_function(result.func);

            // Register passage name → function name mapping for the passage registry
            mb.add_passage_name(passage.name.clone(), func_name);
            mb.add_passage_tags(passage.name.clone(), passage.tags.clone());

            // Track start passage
            if passage.name == start_passage_name {
                start_func_id = Some(func_id);
            }

            // Add setter callback functions
            for setter_func in result.setter_callbacks {
                mb.add_function(setter_func);
            }

            // Translate extracted widgets as separate functions
            for (widget_name, widget_body, widget_source) in &result.widgets {
                let (widget_func, widget_callbacks) = translate::translate_widget(
                    widget_name,
                    widget_body,
                    widget_source,
                    &widget_names,
                )?;
                let widget_func_name = format!("widget_{widget_name}");
                mb.add_passage_name(widget_name.clone(), widget_func_name);
                mb.add_function(widget_func);
                for cb in widget_callbacks {
                    mb.add_function(cb);
                }
            }
        }

        // Collect user stylesheets as assets
        for (i, style) in story.user_styles.iter().enumerate() {
            if style.trim().is_empty() {
                continue;
            }
            assets.add(Asset {
                id: format!("user_style:{i}"),
                kind: AssetKind::Stylesheet,
                original_name: format!("user_style_{i}"),
                path: PathBuf::from(format!("assets/styles/user_{i}.css")),
                size: style.len() as u64,
                data: style.as_bytes().to_vec(),
            });
        }

        // Set entry point to the start passage
        let Some(fid) = start_func_id else {
            return Err(CoreError::Parse {
                file: input.source.clone(),
                message: format!(
                    "start passage '{start_passage_name}' is not a translatable passage"
                ),
            });
        };
        mb.set_entry_point(EntryPoint::CallFunction(fid));

        let module = mb.build();

        Ok(FrontendOutput {
            modules: vec![module],
            assets,
            runtime_variant: None,
            frontend_passes: vec![],
        })
    }

    fn extract_harlowe(
        &self,
        story: &extract::Story,
        input: &FrontendInput,
    ) -> Result<FrontendOutput, CoreError> {
        // HAL audio macro translation (default: enabled). A non-boolean value is an error.
        let hal_audio = match input.options.get("hal_audio") {
            None => true,
            Some(v) => v
                .as_bool()
                .ok_or_else(|| option_error(input, "hal_audio", "must be a boolean"))?,
        };

        // `source_strings` emission mode (default: gamewide). Unknown values are errors.
        let source_strings_mode = match input.options.get("source_strings") {
            None => SourceStringsMode::Gamewide,
            Some(v) => match (v.as_bool(), v.as_str()) {
                (Some(true), _) | (_, Some("always")) => SourceStringsMode::Always,
                (Some(false), _) | (_, Some("never")) => SourceStringsMode::Never,
                (_, Some("gamewide")) => SourceStringsMode::Gamewide,
                (_, Some("conservative")) => SourceStringsMode::Conservative,
                _ => {
                    return Err(option_error(
                        input,
                        "source_strings",
                        "must be a boolean or one of \"always\", \"gamewide\", \"conservative\", \"never\"",
                    ))
                }
            },
        };

        let mut mb = ModuleBuilder::new(&story.name);
        let mut start_func_id = None;
        let mut assets = AssetCatalog::new();
        let mut parse_errors: Vec<String> = Vec::new();

        // Collect HAL configuration from special passages (hal.tracks / hal.config).
        let mut hal_tracks: Vec<(String, Vec<String>)> = Vec::new();
        let mut hal_config: Vec<(String, String)> = Vec::new();

        // Find start passage name
        check_unique_passage_names(story, input)?;
        let start_passage_name = find_start_passage(story, input)?;

        // Translate each passage → Function
        for passage in &story.passages {
            // Parse HAL configuration passages — skip them from normal translation.
            if hal_audio && passage.name == "hal.tracks" {
                hal_tracks = parse_hal_tracks(&passage.source)
                    .map_err(|e| hal_error(input, "hal.tracks", &e))?;
                continue;
            }
            if hal_audio && passage.name == "hal.config" {
                hal_config = parse_hal_config(&passage.source)
                    .map_err(|e| hal_error(input, "hal.config", &e))?;
                continue;
            }

            // Skip special tag passages
            if passage
                .tags
                .iter()
                .any(|t| matches!(t.as_str(), "Twine.private" | "annotation"))
            {
                continue;
            }

            let ast = harlowe::parse_passage(&passage.source);

            for err in &ast.errors {
                let snippet = source_context_snippet(&passage.source, err.span.start, err.span.end);
                parse_errors.push(format!(
                    "passage '{}': {}\n  {}",
                    passage.name, err, snippet
                ));
            }
            if !parse_errors.is_empty() {
                // Keep scanning remaining passages' parse errors, but do not translate.
                continue;
            }

            let func_name = harlowe::translate::passage_func_name(&passage.name);
            let result =
                harlowe::translate::translate_passage(&passage.name, &ast, &passage.source)?;
            let func_id = mb.add_function(result.func);

            // Register passage name → function name mapping
            mb.add_passage_name(passage.name.clone(), func_name);
            mb.add_passage_tags(passage.name.clone(), passage.tags.clone());

            // Track start passage
            if passage.name == start_passage_name {
                start_func_id = Some(func_id);
            }

            // Add callback functions (link hooks, live intervals, etc.)
            for cb_func in result.callbacks {
                mb.add_function(cb_func);
            }

            // Add storylet condition function if present
            if let Some(cond_func) = result.storylet_cond {
                let cond_name = cond_func.name.clone();
                mb.add_function(cond_func);
                mb.add_passage_storylet(passage.name.clone(), cond_name);
            }
        }

        if !parse_errors.is_empty() {
            return Err(parse_error(input, &parse_errors));
        }

        // Emit passage source strings according to the configured mode.
        let emit_sources: Vec<&extract::Passage> = match source_strings_mode {
            SourceStringsMode::Always => story.passages.iter().collect(),
            SourceStringsMode::Gamewide => {
                let any_uses_source = story.passages.iter().any(|p| p.source.contains("(source:"));
                if any_uses_source {
                    story.passages.iter().collect()
                } else {
                    Vec::new()
                }
            }
            SourceStringsMode::Conservative => story
                .passages
                .iter()
                .filter(|p| p.source.contains("(source:"))
                .collect(),
            SourceStringsMode::Never => Vec::new(),
        };
        for passage in emit_sources {
            mb.add_passage_source(passage.name.clone(), passage.source.clone());
        }

        // Generate HAL audio init function if any tracks or config were found.
        if hal_audio && (!hal_tracks.is_empty() || !hal_config.is_empty()) {
            mb.add_function(generate_hal_init_function(&hal_tracks, &hal_config));
        }

        // Add format CSS (Harlowe built-in stylesheet) as an asset
        if let Some(css) = &story.format_css {
            assets.add(Asset {
                id: "format_css:harlowe".to_string(),
                kind: AssetKind::Stylesheet,
                original_name: "format_harlowe".to_string(),
                path: PathBuf::from("assets/styles/format_harlowe.css"),
                size: css.len() as u64,
                data: css.as_bytes().to_vec(),
            });
        }

        // Collect user stylesheets as assets
        for (i, style) in story.user_styles.iter().enumerate() {
            if style.trim().is_empty() {
                continue;
            }
            assets.add(Asset {
                id: format!("user_style:{i}"),
                kind: AssetKind::Stylesheet,
                original_name: format!("user_style_{i}"),
                path: PathBuf::from(format!("assets/styles/user_{i}.css")),
                size: style.len() as u64,
                data: style.as_bytes().to_vec(),
            });
        }

        // Set entry point to the start passage
        let Some(fid) = start_func_id else {
            return Err(CoreError::Parse {
                file: input.source.clone(),
                message: format!(
                    "start passage '{start_passage_name}' is not a translatable passage"
                ),
            });
        };
        mb.set_entry_point(EntryPoint::CallFunction(fid));

        let module = mb.build();

        Ok(FrontendOutput {
            modules: vec![module],
            assets,
            runtime_variant: Some("harlowe".to_string()),
            frontend_passes: vec![],
        })
    }
}

// ── Source strings mode ──────────────────────────────────────────────────────

/// Controls which passage source texts are embedded in the emitted output for
/// use by `(source:)` at runtime.
enum SourceStringsMode {
    /// Embed source for every passage unconditionally.
    Always,
    /// Embed source for all passages iff any passage contains `(source:)`.
    /// This is the default: no overhead if the macro is never used.
    Gamewide,
    /// Embed source only for passages whose own source contains `(source:)`.
    Conservative,
    /// Never embed source strings.
    Never,
}

// ── HAL (Harlowe Audio Library) helpers ─────────────────────────────────────

/// Parse a `hal.tracks` passage: `name: url[, url2...]` one per line.
/// Any line that is not blank, a `#` comment, or a well-formed entry is an error.
fn parse_hal_tracks(source: &str) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut tracks = Vec::new();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, urls_raw)) = line.split_once(':') else {
            return Err(format!("line without `name: url`: {line:?}"));
        };
        let name = name.trim().to_string();
        let urls: Vec<String> = urls_raw.split(',').map(|u| u.trim().to_string()).collect();
        if name.is_empty() || urls.iter().any(|u| u.is_empty()) {
            return Err(format!("track with no name or an empty url: {line:?}"));
        }
        tracks.push((name, urls));
    }
    Ok(tracks)
}

/// Parse a `hal.config` passage: `key:value` one per line.
/// Any line that is not blank, a `#` comment, or a well-formed entry is an error.
fn parse_hal_config(source: &str) -> Result<Vec<(String, String)>, String> {
    let mut config = Vec::new();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            return Err(format!("line without `key:value`: {line:?}"));
        };
        let key = key.trim().to_string();
        if key.is_empty() {
            return Err(format!("entry with an empty key: {line:?}"));
        }
        config.push((key, val.trim().to_string()));
    }
    Ok(config)
}

/// Generate a `__user_script_hal_init` IR function that calls
/// `Harlowe.Audio.configure(key, val)` and `Harlowe.Audio.define_track(name, ...urls)`
/// for each entry from the HAL configuration passages.
///
/// The backend scaffold calls this function as `__user_script_hal_init(_rt)` before
/// `_rt.start(...)`, giving the audio subsystem a chance to register tracks.
fn generate_hal_init_function(
    tracks: &[(String, Vec<String>)],
    config: &[(String, String)],
) -> Function {
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Void,
        defaults: vec![],
        has_rest_param: false,
    };
    let mut fb = FunctionBuilder::new("__user_script_hal_init", sig, Visibility::Public);

    for (key, val) in config {
        let k = fb.const_string(key);
        let v = fb.const_string(val);
        fb.system_call("Harlowe.Audio", "configure", &[k, v], Type::Void);
    }

    for (name, urls) in tracks {
        let n = fb.const_string(name);
        let mut args = vec![n];
        for url in urls {
            args.push(fb.const_string(url));
        }
        fb.system_call("Harlowe.Audio", "define_track", &args, Type::Void);
    }

    fb.ret(None);
    fb.build()
}
