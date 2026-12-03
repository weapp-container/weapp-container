//! Parsers and stable, runtime-independent IR for WXML and WXSS.
//!
//! The manifest keeps pointers to these documents in content-addressed blobs.
//! This module describes the bytes stored behind those pointers.  It is kept
//! deliberately small and lossless for the parts which are needed by a host:
//! element names/attributes, text and mustache expressions for WXML, and
//! selectors/declarations for WXSS.  Unknown WXML tags and CSS properties are
//! preserved instead of being interpreted by the container.

use crate::{
    parse_wxss_font_size, parse_wxss_line_height, parse_wxss_text_align, parse_wxss_text_direction,
    parse_wxss_unicode_bidi, parse_wxss_white_space, parse_wxss_word_break,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

#[path = "binding_provenance.rs"]
mod binding_provenance;
use binding_provenance::{source_origin, BindingOrigin};
pub use binding_provenance::{BindingDataPath, BindingPathSegment, WxmlAttributeSource};

include!("markup/types.rs");
include!("markup/codec.rs");
include!("markup/wxss_selectors.rs");
include!("markup/wxss_expand.rs");
include!("markup/wxss_color.rs");
include!("markup/wxml.rs");
include!("markup/wxml_templates.rs");
include!("markup/wxml_evaluation.rs");
include!("markup/expression.rs");
include!("markup/expression_values.rs");
include!("markup/expression_evaluation.rs");
include!("markup/parsers.rs");
include!("markup/tests.rs");
include!("markup/expression_tests.rs");
include!("markup/template_tests.rs");
