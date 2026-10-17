//! Hand-built fixtures for the "meta" chunk group: GEN8, OPTN, LANG, GLOB, GMEN,
//! AGRP, DAFL, TAGS, FEAT, EXTN, SCPT.
//!
//! For every chunk and every version family the layout has, the fixtures build
//! a typed value by hand, serialize it, and compare the bytes with a golden byte
//! sequence written down from UndertaleModTool's layout (the line numbers are in
//! each module), then parse the bytes back. They also cover every refusal path
//! and the null-slot, empty-chunk and version-probe cases. No game files are
//! needed. See `meta_fixtures/support.rs` for the fixed form the golden offsets
//! assume.

#[path = "meta_fixtures/support.rs"]
mod support;

#[path = "meta_fixtures/agrp_tags_feat.rs"]
mod agrp_tags_feat;
#[path = "meta_fixtures/extn.rs"]
mod extn;
#[path = "meta_fixtures/extn_probes.rs"]
mod extn_probes;
#[path = "meta_fixtures/gen8.rs"]
mod gen8;
#[path = "meta_fixtures/optn.rs"]
mod optn;
#[path = "meta_fixtures/small.rs"]
mod small;
