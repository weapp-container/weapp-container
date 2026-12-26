use crate::view_query::{ViewDocumentQuery, ViewQueryNode};
use crate::view_topology::ViewTopology;
use container_ir::ViewRect;

/// All three inputs belong to one accepted presentation. The browser supplies
/// only rectangles, never a selector result, dataset or callback identity.
struct BrowserObservation<'a> {
    query: ViewDocumentQuery<'a>,
    topology: &'a ViewTopology,
    receivers: Option<&'a Value>,
    viewport: Geometry,
    boxes: HashMap<&'a str, &'a ViewRect>,
}

impl Session {
    pub(super) fn browser_intersection_configured(&self) -> bool {
        self.config.capabilities.get("wx.createIntersectionObserver")
            == Some(&CapabilitySupport::Partial)
    }

    pub(super) fn browser_intersections_active(&self) -> bool {
        if !self.browser_intersection_configured()
            || !self.browser_queries_enabled()
            || !self.is_browser_view_presented()
        {
            return false;
        }
        let current = self.app_service.pages().current().map(|page| page.id);
        self.observers.borrow().subscriptions.values().any(|entry| {
            matches!(entry.kind, Observation::Intersection(_))
                && (entry.page.is_none() || entry.page == current)
        })
    }

    fn browser_observation(&self) -> Result<Option<BrowserObservation<'_>>, BridgeError> {
        if !self.browser_intersections_active()
            || self.effective_capability("wx.createIntersectionObserver")
                == CapabilitySupport::Unsupported
        {
            return Ok(None);
        }
        let (submission, topology, geometry) = self.browser_query_snapshot()?;
        let query = ViewDocumentQuery::from_document(&submission.document)
            .map_err(|error| BridgeError::invalid(error.to_string()))?;
        let boxes = geometry
            .nodes
            .iter()
            .map(|node| (node.occurrence_id.as_str(), &node.border_box))
            .collect();
        Ok(Some(BrowserObservation {
            query,
            topology,
            receivers: self.browser_observer_receivers(),
            viewport: Geometry {
                width: geometry.viewport.width,
                height: geometry.viewport.height,
                ..Default::default()
            },
            boxes,
        }))
    }

    /// ACK and geometry publication are irreversible. Report callback failures
    /// without turning accepted pixels into a rejected presentation, and drain
    /// any synchronous setData/navigation before returning to the presenter.
    pub(super) fn append_browser_observations(&mut self, messages: &mut Vec<BridgeEnvelope>) {
        if !self.browser_intersections_active() || messages.iter().any(effect_continuation_stopped) {
            return;
        }
        let before = messages.len();
        if let Err(error) = self.notify_observers(messages) {
            messages.push(self.error_envelope(&error, String::new(), op::ERROR));
        }
        if messages.len() != before {
            if let Err(error) = self.append_engine_effects(messages) {
                messages.push(self.error_envelope(&error, String::new(), op::ERROR));
            }
        }
    }
}

impl<'a> BrowserObservation<'a> {
    fn owns(&self, subscription: &Subscription) -> bool {
        let Some((owner, page, scope)) = &subscription.intersection_identity else {
            return true;
        };
        // A new receiver may have the same page/scope address. Its fresh
        // subscription must wait for a document evaluated for that incarnation.
        self.receivers.is_some_and(|snapshot| {
            snapshot["pageToken"].as_str() == Some(page.as_str())
                && scope.as_ref().is_none_or(|scope| {
                    snapshot["scopes"][scope].as_str() == Some(owner.as_str())
                })
        })
    }

    fn rect(&self, id: &str) -> Geometry {
        // Admission requires exact, unique coverage and nonempty occurrence IDs.
        // These are client rectangles: native scrolling has already moved them.
        let rect = self.boxes[id];
        Geometry {
            left: rect.x,
            top: rect.y,
            width: rect.width,
            height: rect.height,
        }
    }

    fn resolve_roots(
        &self,
        options: &Intersection,
        scope: Option<&str>,
    ) -> Result<ResolvedRoots<&'a str>, BridgeError> {
        let mut relative = None;
        let mut native_root = None;
        for root in &options.roots {
            let base = if let Some(selector) = &root.selector {
                let matched = self
                    .query
                    .query(selector, false, scope)
                    .map_err(|error| BridgeError::invalid(error.to_string()))?;
                match matched.first() {
                    Some(ViewQueryNode::Page(_)) => self.viewport,
                    Some(ViewQueryNode::Occurrence(node)) => {
                        let id = node.occurrence_id();
                        if options.native {
                            native_root = Some(id);
                        }
                        self.rect(id)
                    }
                    None => return Ok(ResolvedRoots::default()),
                }
            } else {
                self.viewport
            };
            // A hidden DOM reference has no client box. Positive margins must
            // not manufacture a visible region around the document origin.
            if base.width == 0.0 && base.height == 0.0 {
                return Ok(ResolvedRoots {
                    native_root,
                    ..Default::default()
                });
            }
            let expanded = base.expand(root.margins);
            relative = Some(relative.map_or(expanded, |rect: Geometry| rect.intersect(expanded)));
        }
        Ok(ResolvedRoots {
            relative: relative.expect("intersection has a relative root"),
            native_root,
            available: true,
        })
    }

    fn measure(
        &self,
        options: &Intersection,
        subscription: &Subscription,
        now_ns: u64,
        mut emit: impl FnMut(Value),
    ) -> Result<ObservationState, BridgeError> {
        let scope = subscription.scope.as_deref();
        let targets = self
            .query
            .query(&options.selector, options.all, scope)
            .map_err(|error| BridgeError::invalid(error.to_string()))?;
        let mut next = ObservationState::default();
        if targets.is_empty() {
            return Ok(next);
        }
        let roots = self.resolve_roots(options, scope)?;
        for target in targets {
            let (identity, bounding, metadata) = match target {
                ViewQueryNode::Page(_) => ("", self.viewport, None),
                ViewQueryNode::Occurrence(node) => {
                    let id = node.occurrence_id();
                    (id, self.rect(id), self.topology.node(id))
                }
            };
            let mut intersection = bounding.intersect(roots.relative);
            if options.native {
                let mut cursor = metadata.and_then(|node| node.parent.as_deref());
                while cursor != roots.native_root {
                    let id = cursor.ok_or_else(|| {
                        BridgeError::invalid(
                            "native observer relative node must be a target ancestor",
                        )
                    })?;
                    intersection = intersection.intersect(self.rect(id));
                    cursor = self.topology.node(id).and_then(|node| node.parent.as_deref());
                }
            }
            if !roots.available {
                intersection = Geometry::default();
            }
            let sample = IntersectionSample {
                bounding,
                relative: roots.relative,
                intersection,
            };
            let ratio = sample.ratio();
            if options.crossed(subscription.state.ratios.get(identity), ratio) {
                let value = match metadata {
                    Some(node) => sample.value(
                        node.public_id.as_deref().unwrap_or(""),
                        &node.dataset,
                        ratio,
                        now_ns,
                    ),
                    None => sample.value("", &BTreeMap::new(), ratio, now_ns),
                };
                emit(value);
            }
            next.ratios.insert(identity.to_owned(), ratio);
        }
        Ok(next)
    }
}
