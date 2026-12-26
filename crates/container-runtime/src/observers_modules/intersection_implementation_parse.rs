impl Intersection {
    fn parse(
        payload: &Map<String, Value>,
        options: &Map<String, Value>,
    ) -> Result<Self, BridgeError> {
        let selector = required_string(payload, "selector")?.to_owned();
        validate_selector(&selector)?;
        let thresholds = if let Some(value) = options.get("thresholds") {
            value
                .as_array()
                .ok_or_else(|| BridgeError::invalid("observer thresholds must be an array"))?
                .iter()
                .map(|value| ratio(value, "threshold"))
                .collect::<Result<Vec<_>, _>>()?
        } else {
            vec![0.0]
        };
        let mut thresholds = thresholds;
        if thresholds.is_empty() {
            thresholds.push(0.0);
        }
        thresholds.sort_by(f64::total_cmp);
        thresholds.dedup();
        let initial_ratio = options
            .get("initialRatio")
            .map(|value| ratio(value, "initialRatio"))
            .transpose()?
            .unwrap_or(0.0);
        let native = boolean(options, "nativeMode")?;
        let all = boolean(options, "observeAll")?;
        let mut roots = Vec::new();
        if let Some(value) = options.get("relativeRoots") {
            for root in value
                .as_array()
                .ok_or_else(|| BridgeError::invalid("observer relativeRoots must be an array"))?
            {
                let object = object_payload(root)?;
                roots.push(RelativeRoot::parse(
                    required_string(object, "kind")?,
                    object,
                )?);
            }
        } else {
            if let Some(value) = options.get("relativeTo") {
                roots.push(RelativeRoot::parse("node", object_payload(value)?)?);
            }
            if let Some(value) = options.get("relativeToViewport") {
                roots.push(RelativeRoot::parse(
                    "viewport",
                    &Map::from_iter([("margins".into(), value.clone())]),
                )?);
            }
        }
        if native && roots.len() > 1 {
            return Err(BridgeError::invalid(
                "native observer permits only one relative root",
            ));
        }
        if roots.is_empty() {
            roots.push(RelativeRoot {
                selector: None,
                margins: [0.0; 4],
            });
        }
        Ok(Self {
            selector,
            roots,
            thresholds,
            initial_ratio,
            all,
            native,
        })
    }

    fn crossed(&self, previous: Option<&f64>, next: f64) -> bool {
        let previous = previous.copied().unwrap_or(self.initial_ratio);
        if previous == next {
            return false;
        }
        let band = |value| {
            self.thresholds
                .partition_point(|threshold| *threshold <= value)
        };
        band(previous) != band(next)
            || (self.thresholds.contains(&0.0) && (previous > 0.0) != (next > 0.0))
    }

    fn resolve_roots(
        &self,
        frame: &RenderFrame,
        geometries: &[RenderNodeGeometry<'_>],
        indexes: &GeometryIndex,
        scope: Option<&str>,
    ) -> Result<ResolvedRoots, BridgeError> {
        let mut relative = None;
        let mut native_root = None;
        let mut available = true;
        for root in &self.roots {
            let base = if let Some(selector) = &root.selector {
                let Some(node) = frame
                    .query_scoped(selector, false, scope)
                    .map_err(|error| BridgeError::invalid(error.to_string()))?
                    .first()
                    .copied()
                else {
                    // An absent reference has no layout region. Do not let
                    // positive margins manufacture a region at the origin.
                    available = false;
                    continue;
                };
                let index = *indexes
                    .get(&(node as *const RenderNode))
                    .expect("relative node geometry exists");
                if self.native {
                    native_root = Some(index);
                }
                if !geometries[index].displayed {
                    available = false;
                    continue;
                }
                if self.native {
                    native_clip_geometry(&geometries[index])?
                } else {
                    Geometry::from(geometries[index].bounds)
                }
            } else {
                Geometry::from(frame.viewport)
            };
            let expanded = base.expand(root.margins);
            relative = Some(relative.map_or(expanded, |rect: Geometry| rect.intersect(expanded)));
        }
        Ok(ResolvedRoots {
            relative: if available {
                relative.unwrap_or_default()
            } else {
                Geometry::default()
            },
            native_root,
            available,
        })
    }

    fn measure(
        &self,
        geometries: &[RenderNodeGeometry<'_>],
        target: usize,
        roots: &ResolvedRoots,
        now_ns: u64,
    ) -> Result<(f64, Value), BridgeError> {
        let geometry = &geometries[target];
        let bounding = Geometry::from(geometry.bounds);
        if self.native {
            if let Some(root) = roots.native_root {
                let mut cursor = geometry.parent;
                while cursor.is_some() && cursor != Some(root) {
                    cursor = cursor.and_then(|index| geometries[index].parent);
                }
                if cursor.is_none() {
                    return Err(BridgeError::invalid(
                        "native observer relative node must be a target ancestor",
                    ));
                }
            }
        }
        let mut intersection = bounding.intersect(roots.relative);
        if self.native {
            let mut cursor = geometry.parent;
            while let Some(index) = cursor {
                if Some(index) == roots.native_root {
                    break;
                }
                // The scrolling viewport clips at its fixed padding edge;
                // its offset has moved descendants, never this rectangle.
                if index != 0 || geometries[index].node.scroll_container {
                    intersection =
                        intersection.intersect(native_clip_geometry(&geometries[index])?);
                }
                cursor = geometries[index].parent;
            }
        }
        if !geometry.displayed || !roots.available {
            intersection = Geometry::default();
        }
        let sample = IntersectionSample {
            bounding,
            relative: roots.relative,
            intersection,
        };
        let ratio = sample.ratio();
        let id = geometry.node.attributes.get("id").map_or("", String::as_str);
        Ok((ratio, sample.value(id, &geometry.node.dataset, ratio, now_ns)))
    }
}

struct IntersectionSample {
    bounding: Geometry,
    relative: Geometry,
    intersection: Geometry,
}

impl IntersectionSample {
    fn ratio(&self) -> f64 {
        let area = self.bounding.width * self.bounding.height;
        if area > 0.0 {
            (self.intersection.width * self.intersection.height / area).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn value(
        &self,
        id: &str,
        dataset: &BTreeMap<String, Value>,
        ratio: f64,
        now_ns: u64,
    ) -> Value {
        json!({"id":id,"dataset":dataset,"intersectionRatio":ratio,
            "boundingClientRect":self.bounding.json(),"relativeRect":self.relative.json(),
            "intersectionRect":self.intersection.json(),"time":now_ns/1_000_000})
    }
}

/// Rectangular intersection geometry, not a rounded pixel-mask area. Only
/// axis-aligned transforms preserve the scrolling viewport as a rectangle.
fn native_clip_geometry(geometry: &RenderNodeGeometry<'_>) -> Result<Geometry, BridgeError> {
    if !geometry.node.scroll_container {
        return Ok(Geometry::from(geometry.bounds));
    }
    let transform = geometry.world_transform;
    if transform.b != 0.0 || transform.c != 0.0 {
        return Err(BridgeError::new(
            BridgeErrorCode::UnsupportedCapability,
            "native intersection observer with a rotated or sheared scroll viewport is not implemented",
        ));
    }
    let bounds = geometry.node.scroll_viewport();
    let corners = [
        (bounds.x, bounds.y),
        (bounds.x + bounds.width, bounds.y),
        (bounds.x, bounds.y + bounds.height),
        (bounds.x + bounds.width, bounds.y + bounds.height),
    ]
    .map(|point| transform.apply(point));
    if corners
        .iter()
        .any(|(x, y)| !x.is_finite() || !y.is_finite())
    {
        return Err(BridgeError::new(
            BridgeErrorCode::Render,
            "scroll observer geometry exceeds finite coordinates",
        ));
    }
    let left = corners
        .iter()
        .map(|point| f64::from(point.0))
        .fold(f64::INFINITY, f64::min);
    let right = corners
        .iter()
        .map(|point| f64::from(point.0))
        .fold(f64::NEG_INFINITY, f64::max);
    let top = corners
        .iter()
        .map(|point| f64::from(point.1))
        .fold(f64::INFINITY, f64::min);
    let bottom = corners
        .iter()
        .map(|point| f64::from(point.1))
        .fold(f64::NEG_INFINITY, f64::max);
    Ok(Geometry {
        left,
        top,
        width: right - left,
        height: bottom - top,
    })
}

#[derive(Clone, Copy, Default)]
struct Geometry {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}
impl From<Rect> for Geometry {
    fn from(rect: Rect) -> Self {
        Self {
            left: rect.x.into(),
            top: rect.y.into(),
            width: rect.width.into(),
            height: rect.height.into(),
        }
    }
}
impl Geometry {
    fn expand(self, margins: [f64; 4]) -> Self {
        Self {
            left: self.left - margins[3],
            top: self.top - margins[0],
            width: (self.width + margins[1] + margins[3]).max(0.0),
            height: (self.height + margins[0] + margins[2]).max(0.0),
        }
    }
    fn intersect(self, other: Self) -> Self {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        Self {
            left,
            top,
            width: ((self.left + self.width).min(other.left + other.width) - left).max(0.0),
            height: ((self.top + self.height).min(other.top + other.height) - top).max(0.0),
        }
    }
    fn json(self) -> Value {
        json!({"left":self.left,"top":self.top,"right":self.left+self.width,"bottom":self.top+self.height,"width":self.width,"height":self.height})
    }
}

impl MediaQuery {
    fn parse(object: &Map<String, Value>) -> Result<Self, BridgeError> {
        let mut dimensions = [None; 6];
        for (index, key) in [
            "width",
            "minWidth",
            "maxWidth",
            "height",
            "minHeight",
            "maxHeight",
        ]
        .iter()
        .enumerate()
        {
            if let Some(value) = object.get(*key) {
                let value = number(value, key)?;
                if value < 0.0 {
                    return Err(BridgeError::invalid(format!(
                        "media observer {key} must be non-negative"
                    )));
                }
                dimensions[index] = Some(value);
            }
        }
        let landscape = object
            .get("orientation")
            .map(|value| match value.as_str() {
                Some("landscape") => Ok(true),
                Some("portrait") => Ok(false),
                _ => Err(BridgeError::invalid(
                    "media observer orientation must be portrait or landscape",
                )),
            })
            .transpose()?;
        Ok(Self {
            dimensions,
            landscape,
        })
    }
    fn matches(&self, viewport: (f64, f64)) -> bool {
        let (width, height) = viewport;
        let [exact_width, min_width, max_width, exact_height, min_height, max_height] =
            self.dimensions;
        exact_width.is_none_or(|value| width == value)
            && min_width.is_none_or(|value| width >= value)
            && max_width.is_none_or(|value| width <= value)
            && exact_height.is_none_or(|value| height == value)
            && min_height.is_none_or(|value| height >= value)
            && max_height.is_none_or(|value| height <= value)
            && self.landscape.is_none_or(|value| value == (width > height))
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "../observer_lifecycle_tests.rs"]
mod tests;

#[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
mod media_retry_tests {
    use super::*;
    include!("../media-query-retry-tests.rs");
}

