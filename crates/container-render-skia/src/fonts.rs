use crate::RenderError;
use skia_safe as skia;
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

// A session can encounter arbitrary Unicode input. Bound positive and
// negative lookups instead of retaining every scalar for the entire session.
const MAX_CACHED_CHARACTERS: usize = 8_192;

/// Host-owned bytes for one face in an installed TTF/OTF font or collection.
/// Cloning this value shares the input bytes; it does not copy a font buffer.
#[derive(Clone)]
pub struct NativeFontData {
    bytes: Arc<[u8]>,
    collection_index: u32,
}

impl NativeFontData {
    pub fn new(bytes: Arc<[u8]>, collection_index: u32) -> Self {
        Self {
            bytes,
            collection_index,
        }
    }

    fn same_source(&self, other: &Self) -> bool {
        self.collection_index == other.collection_index
            && (Arc::ptr_eq(&self.bytes, &other.bytes) || self.bytes == other.bytes)
    }

    fn valid_collection_index(&self) -> bool {
        if self.collection_index > i32::MAX as u32 || self.bytes.is_empty() {
            return false;
        }
        if !self.bytes.starts_with(b"ttcf") {
            return self.collection_index == 0;
        }
        let Some(count) = self.bytes.get(8..12) else {
            return false;
        };
        let count = u32::from_be_bytes(count.try_into().expect("four-byte TTC face count"));
        let table_end = usize::try_from(count)
            .ok()
            .and_then(|count| count.checked_mul(4))
            .and_then(|table_len| table_len.checked_add(12));
        self.collection_index < count
            && table_end.is_some_and(|table_end| table_end <= self.bytes.len())
    }
}

impl std::fmt::Debug for NativeFontData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeFontData")
            .field("byte_len", &self.bytes.len())
            .field("collection_index", &self.collection_index)
            .finish()
    }
}

/// Successfully decoded host faces, in the order used for glyph fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFontInfo {
    pub installed_faces: usize,
    pub families: Vec<String>,
}

#[derive(Clone)]
struct InstalledFont {
    source: NativeFontData,
    font: skia::Font,
}

/// An initialized manager may legitimately have no default face. Retaining
/// that state prevents repeated discovery on fontless hosts.
struct SystemFonts {
    manager: skia::FontMgr,
    default: Option<skia::Font>,
    monospace: [OnceLock<Option<skia::Typeface>>; 2],
}

impl SystemFonts {
    fn from_manager(manager: skia::FontMgr) -> Self {
        // CSS generic family names need not be exposed as system families
        // (CoreText, for example, need not have a `sans-serif` family).
        let style = skia::FontStyle::normal();
        let default = manager
            .legacy_make_typeface(None, style)
            .or_else(|| manager.match_family_style("sans-serif", style))
            .or_else(|| manager.match_family_style_character("", style, &[], 'A' as i32))
            .map(|typeface| skia::Font::new(typeface, Some(16.0)));
        Self {
            manager,
            default,
            monospace: Default::default(),
        }
    }

    fn monospace(&self, bold: bool) -> Option<&skia::Typeface> {
        self.monospace[usize::from(bold)]
            .get_or_init(|| {
                let style = if bold {
                    skia::FontStyle::bold()
                } else {
                    skia::FontStyle::normal()
                };
                // Generic aliases aren't exposed by every platform font manager.
                [
                    "Menlo",
                    "Consolas",
                    "DejaVu Sans Mono",
                    "Liberation Mono",
                    "monospace",
                ]
                .into_iter()
                .find_map(|family| self.manager.match_family_style(family, style))
            })
            .as_ref()
    }

    fn for_character(&self, character_id: i32) -> Option<skia::Font> {
        self.default
            .as_ref()
            .filter(|font| font.unichar_to_glyph(character_id) != 0)
            .cloned()
            .or_else(|| {
                self.manager
                    .match_family_style_character("", skia::FontStyle::normal(), &[], character_id)
                    .filter(|typeface| typeface.unichar_to_glyph(character_id) != 0)
                    .map(|typeface| skia::Font::new(typeface, Some(16.0)))
            })
    }
}

/// One renderer owns lazy font discovery, injected faces and positive/negative
/// character lookups across page, Canvas and native GPU drawing paths.
pub(crate) struct NativeFonts {
    system: Option<SystemFonts>,
    installed: Arc<Vec<InstalledFont>>,
    system_fallback: bool,
    pub(crate) fallback: BTreeMap<char, Option<skia::Font>>,
    rendered: bool,
    #[cfg(test)]
    decoded_faces: usize,
    #[cfg(test)]
    system_factory: fn() -> skia::FontMgr,
    #[cfg(test)]
    system_factory_calls: usize,
}

impl NativeFonts {
    pub(crate) fn new() -> Self {
        Self {
            system: None,
            installed: Arc::default(),
            system_fallback: true,
            fallback: BTreeMap::new(),
            rendered: false,
            #[cfg(test)]
            decoded_faces: 0,
            #[cfg(test)]
            system_factory: skia::FontMgr::new,
            #[cfg(test)]
            system_factory_calls: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn from_manager(manager: skia::FontMgr) -> Self {
        Self {
            system: Some(SystemFonts::from_manager(manager)),
            ..Self::new()
        }
    }

    #[cfg(test)]
    fn with_system_factory(factory: fn() -> skia::FontMgr) -> Self {
        Self {
            system_factory: factory,
            ..Self::new()
        }
    }

    #[cfg(test)]
    pub(crate) fn set_default_for_test(&mut self, font: skia::Font) {
        self.system
            .as_mut()
            .expect("explicitly injected manager")
            .default = Some(font);
    }

    fn ensure_system(&mut self) -> &SystemFonts {
        if self.system.is_none() {
            #[cfg(test)]
            let manager = {
                self.system_factory_calls += 1;
                (self.system_factory)()
            };
            #[cfg(not(test))]
            let manager = skia::FontMgr::new();
            self.system = Some(SystemFonts::from_manager(manager));
        }
        self.system.as_ref().expect("initialized system fonts")
    }

    pub(crate) fn info(&self) -> NativeFontInfo {
        NativeFontInfo {
            installed_faces: self.installed.len(),
            families: self
                .installed
                .iter()
                .map(|entry| entry.font.typeface().family_name())
                .collect(),
        }
    }

    pub(crate) fn install(
        &mut self,
        sources: &[NativeFontData],
    ) -> Result<NativeFontInfo, RenderError> {
        if sources.len() == self.installed.len()
            && sources
                .iter()
                .zip(self.installed.iter())
                .all(|(source, installed)| source.same_source(&installed.source))
        {
            return Ok(self.info());
        }
        if self.rendered {
            return Err(RenderError::InvalidFont(
                "fonts must be installed before the first native layout or render".into(),
            ));
        }

        // OpenHarmony may have no system FontMgr even though FreeType is
        // available. Decode explicit host bytes through that factory; use the
        // platform factory on systems where custom_empty is unavailable.
        // Decoding must be independent of fallback discovery: a host/test may
        // deliberately use an empty fallback manager on a CoreText platform.
        let decoder = skia::FontMgr::custom_empty().unwrap_or_default();
        let mut staged: Vec<InstalledFont> = Vec::with_capacity(sources.len());
        #[cfg(test)]
        let mut decoded_faces = 0;
        for (position, source) in sources.iter().enumerate() {
            if !source.valid_collection_index() {
                return Err(RenderError::InvalidFont(format!(
                    "face {position} has empty bytes or an invalid collection index"
                )));
            }
            let existing = self
                .installed
                .iter()
                .chain(&staged)
                .find(|entry| source.same_source(&entry.source));
            let installed = if let Some(existing) = existing {
                existing.clone()
            } else {
                // Skia owns this one decode-time copy. Its typeface/strike
                // caches can retain the data beyond this Rust provider, so
                // borrowing an Arc's bytes with Data::new_bytes is unsafe.
                // No byte copy, decode or filesystem access occurs per frame.
                let typeface = decoder
                    .new_from_data(skia::Data::new_copy(&source.bytes), source.collection_index)
                    .filter(|face| face.count_glyphs() > 0)
                    .ok_or_else(|| {
                        RenderError::InvalidFont(format!(
                            "face {position} could not be decoded at collection index {}",
                            source.collection_index
                        ))
                    })?;
                #[cfg(test)]
                {
                    decoded_faces += 1;
                }
                InstalledFont {
                    source: source.clone(),
                    font: skia::Font::new(typeface, Some(16.0)),
                }
            };
            staged.push(installed);
        }
        // Publish only after every requested face has been validated. In
        // particular a corrupt later face cannot discard the working set.
        self.installed = Arc::new(staged);
        self.fallback.clear();
        #[cfg(test)]
        {
            self.decoded_faces += decoded_faces;
        }
        Ok(self.info())
    }

    // Share only immutable decoded faces. The callback owns its own lookup
    // cache, including negative entries that must expire on a successful swap.
    pub(crate) fn sync_offscreen(&self, target: &mut Self) {
        if Arc::ptr_eq(&target.installed, &self.installed)
            && target.system_fallback == self.system_fallback
        {
            return;
        }
        target.installed = Arc::clone(&self.installed);
        target.system_fallback = self.system_fallback;
        if !self.system_fallback {
            target.system = None;
        }
        target.fallback.clear();
    }

    pub(crate) fn begin_render(&mut self) {
        self.rendered = true;
    }

    /// A self-contained host may choose an exact font set. Do this before any
    /// native work; later unsupported glyphs must not silently change layout
    /// according to fonts installed on the customer's machine.
    pub(crate) fn install_only(
        &mut self,
        sources: &[NativeFontData],
    ) -> Result<NativeFontInfo, RenderError> {
        if self.rendered && self.system_fallback {
            return Err(RenderError::InvalidFont(
                "font fallback must be configured before native layout or render".into(),
            ));
        }
        let info = self.install(sources)?;
        self.system_fallback = false;
        self.system = None;
        self.fallback.clear();
        Ok(info)
    }

    /// Page layout and painting must agree on both the face and the advance.
    /// Keep the shared Canvas fallback cache free of page-specific styling.
    pub(crate) fn page_glyph(
        &mut self,
        character: char,
        size: f32,
        face: crate::text::PageFont,
    ) -> Option<(skia::Font, Option<f32>)> {
        if face.monospace && self.system_fallback {
            if let Some(typeface) = self.ensure_system().monospace(face.bold) {
                if typeface.unichar_to_glyph(character as i32) != 0 {
                    let mut font = skia::Font::new(typeface.clone(), Some(size));
                    font.set_subpixel(true);
                    return Some((font, None));
                }
            }
        }
        // Missing CJK glyphs retain their own full-width metrics. Hosts with
        // only an injected proportional face still get uniform ASCII cells.
        let mut font = self.for_character(character, size)?;
        if face.bold {
            font.set_embolden(true);
        }
        let cell = (face.monospace && character.is_ascii()).then_some(size * 0.6);
        Some((font, cell))
    }

    pub(crate) fn for_character(&mut self, character: char, size: f32) -> Option<skia::Font> {
        let character_id = character as i32;
        let resolved = if let Some(cached) = self.fallback.get(&character) {
            // Some(None) is a completed negative lookup, not a cache miss.
            cached.clone()
        } else {
            let installed = self
                .installed
                .iter()
                .map(|entry| &entry.font)
                .find(|font| font.unichar_to_glyph(character_id) != 0)
                .cloned();
            let resolved = installed.or_else(|| {
                self.system_fallback
                    .then(|| self.ensure_system().for_character(character_id))
                    .flatten()
            });
            if self.fallback.len() >= MAX_CACHED_CHARACTERS {
                // Deterministic one-entry eviction avoids an unbounded map or a
                // large cache-clear pause. Eviction affects lookup cost only.
                self.fallback.pop_first();
            }
            self.fallback.insert(character, resolved.clone());
            resolved
        };
        let mut font = resolved?;
        font.set_size(size);
        Some(font)
    }
}

#[cfg(test)]
#[path = "font_provider_tests.rs"]
mod tests;
