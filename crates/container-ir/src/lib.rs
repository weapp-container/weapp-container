//! Portable, versioned representation of a built WeChat mini-program.
//!
//! The IR deliberately contains no runtime handles.  It can therefore be
//! emitted by a build tool, checked in CI, and consumed by all host adapters.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt};
mod compositing_values;
mod layout_values;
mod modern_view;
mod rendering;
mod styles;
mod text_values;
mod transform_values;
mod view_document;
mod view_presentation;
mod visibility_values;
mod z_index_values;
pub use modern_view::{
    ModernViewCompilation, ModernViewDocument, ModernViewSource, ModernViewUnit,
    MODERN_MANIFEST_SCHEMA_VERSION,
};
pub use rendering::{
    LayoutAuthority, RendererProfile, RendererProfiles, RENDERING_MANIFEST_SCHEMA_VERSION,
    RENDERING_PROFILE_VERSION,
};
pub use view_document::{
    ViewDocument, ViewDocumentError, ViewEventBinding, ViewEventPhase, ViewNode, ViewOwnership,
    ViewStyleSheet, VIEW_DOCUMENT_VERSION,
};
pub use view_presentation::{
    BrowserGeometryBatch, BrowserNodeGeometry, PresentationKey, ViewPoint, ViewPresentationError,
    ViewRect, ViewSize, ViewViewport, MAX_BROWSER_GEOMETRY_NODES, VIEW_PRESENTATION_VERSION,
};
pub use visibility_values::{parse_wxss_visibility, WxssVisibility};

pub use compositing_values::{parse_wxss_opacity, WxssOpacity};
pub use layout_values::{parse_wxss_layout_value, WxssLayoutValue};

pub use text_values::{
    parse_wxss_font_size, parse_wxss_line_height, parse_wxss_text_align, parse_wxss_text_direction,
    parse_wxss_unicode_bidi, parse_wxss_white_space, parse_wxss_word_break, WxssFontSize,
    WxssLineHeight, WxssTextAlign, WxssTextDirection, WxssTextLength, WxssTextLengthUnit,
    WxssTextValueError, WxssUnicodeBidi, WxssWhiteSpace, WxssWordBreak,
};
pub use transform_values::{
    parse_wxss_transform, parse_wxss_transform_origin, WxssTransform, WxssTransformOperation,
    WxssTransformOrigin,
};
pub use z_index_values::{
    parse_wxss_isolation, parse_wxss_stacking_effect, parse_wxss_z_index, WxssIsolation,
    WxssStackingEffect, WxssZIndex,
};

pub mod markup;
pub use markup::{
    decode_wxml, decode_wxss, evaluate_wxml, evaluate_wxml_with_templates,
    evaluate_wxml_with_templates_and_provenance, evaluate_wxml_with_templates_from_source,
    matches_wxss_selector, matches_wxss_selector_with_ancestors, parse_inline_wxss, parse_wxml,
    parse_wxss, parse_wxss_color, parse_wxss_length, project_wxml_slots,
    project_wxml_slots_with_options, resolve_wxss_style, resolve_wxss_style_for_node,
    resolve_wxss_style_for_node_with_inline, resolve_wxss_style_with_ancestors, validate_wxml,
    validate_wxss, wxml_bindings, BindingDataPath, BindingPathSegment, EvaluatedWxml, MarkupError,
    WxmlAst, WxmlAttributeSource, WxmlDirectives, WxmlLexicalOrigin, WxmlNode, WxssDeclaration,
    WxssIr, WxssLength, WxssLengthError, WxssLengthUnit, WxssRule, WxssSelectorNode,
    WXML_IR_VERSION, WXSS_IR_VERSION,
};

include!("lib_modules/manifest_schema_version.rs");
include!("lib_modules/container_manifest_v1_implementation_is_game.rs");
