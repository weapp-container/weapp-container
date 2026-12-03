//! Typed CSS flow is an opt-in addition to the portable frame. Taffy solves
//! geometry once; paint, hit testing, selectors and scrolling consume the
//! resulting absolute rectangles and the same accepted text plans.

use super::{
    layout_text, BoxSizing, DisplayMode, EdgeInsets, FlexDirection, PositionMode, Rect,
    RenderError, RenderNode, TextMeasurer, TextStyle,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use taffy::prelude::TaffyAuto;
use taffy::util::ResolveOrZero;
use taffy::{geometry as tg, style as ts, NodeId, TaffyTree};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FormattingContext {
    #[default]
    Block,
    Flex,
}

/// Percentages are fractions (0.5 means 50%), resolved by the solver against
/// the actual containing block. `Auto` remains distinct from a zero length.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LayoutLength {
    #[default]
    Auto,
    Px(f32),
    Percent(f32),
}

include!("flow_modules/layout_length_implementation_validate.rs");
