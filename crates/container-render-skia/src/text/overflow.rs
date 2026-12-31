//! Text overflow is a paint decision. Keep source offsets, intrinsic width,
//! line breaks and the validated glyph plan available to queries and replay.
use super::{GlyphPosition, TextLayout};
use unicode_segmentation::GraphemeCursor;

impl TextLayout {
    pub(crate) fn paint_glyphs(
        &self,
        source: &str,
        ellipsis: Option<(f32, f32)>,
        mut draw: impl FnMut(&GlyphPosition),
    ) {
        let (Some((edge, advance)), Some(flow)) = (ellipsis, &self.flow) else {
            self.glyphs.iter().for_each(draw);
            return;
        };
        for line in &flow.lines {
            let range = line.glyph_start..line.glyph_end;
            let glyphs = &self.glyphs[range.clone()];
            if glyphs.is_empty() || line.x + line.advance_width <= edge {
                glyphs.iter().for_each(&mut draw);
                continue;
            }
            // The first omitted glyph starts at the advance of the visible
            // prefix. Never cut a combining, flag or joined emoji sequence.
            let spans = &flow.glyph_sources[range];
            let count = glyphs.partition_point(|g| g.x + advance <= edge);
            // If even the marker exceeds the box, the same overflow clip
            // that hides the omitted text also clips the marker.
            let mut cut = count.saturating_sub(1);
            let at = spans[cut].start;
            let mut cursor = GraphemeCursor::new(at, source.len(), true);
            if !cursor.is_boundary(source, 0).unwrap_or(false) {
                let start = cursor.prev_boundary(source, 0).ok().flatten().unwrap_or(0);
                cut = spans[..cut].partition_point(|s| s.start < start);
            }
            glyphs[..cut].iter().for_each(&mut draw);
            draw(&GlyphPosition {
                character: '…',
                x: glyphs[cut].x,
                baseline_y: line.baseline_y,
            });
        }
    }
}