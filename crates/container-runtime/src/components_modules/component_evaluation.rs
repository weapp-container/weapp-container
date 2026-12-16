impl Session {
    pub(super) fn set_animation_root_snapshot(
        &mut self,
        page: PageId,
        snapshot: Arc<AnimationScope>,
    ) {
        self.component_pages
            .entry(page)
            .or_default()
            .render_work
            .set_input_snapshot(&format!("page:{}", page.0), snapshot);
    }

    /// Collect from the exact evaluated tree and its clone-time scope cache.
    /// No live ledger sampling occurs here or during presentation ACK.
    pub(super) fn collect_animation_bindings(
        &self,
        page: PageId,
        ast: &WxmlAst,
        ownership: &BTreeMap<String, RenderOwnership>,
    ) -> Result<Vec<crate::animation_bindings::BindingInput>, BridgeError> {
        fn visit<'a>(
            nodes: &'a [WxmlNode],
            parent: &str,
            output: &mut Vec<(String, String, &'a Value)>,
        ) -> Result<(), BridgeError> {
            for (index, node) in nodes.iter().enumerate() {
                let path = node_path(node, parent, index);
                if let WxmlNode::Element {
                    tag,
                    attrs,
                    bound_values,
                    source_site,
                    children,
                    ..
                } = node
                {
                    if tag != "block" && attrs.contains_key("animation") {
                        let payload = bound_values.get("animation").ok_or_else(|| {
                            BridgeError::new(
                                BridgeErrorCode::UnsupportedCapability,
                                "animation requires a typed evaluator binding",
                            )
                        })?;
                        if !payload.is_null() && payload.as_str() != Some("") {
                            let site = source_site.clone().ok_or_else(|| {
                                BridgeError::new(
                                    BridgeErrorCode::Render,
                                    "animation source occurrence unavailable",
                                )
                            })?;
                            output.push((path.clone(), site, payload));
                        }
                    }
                    visit(children, &path, output)?;
                }
            }
            Ok(())
        }
        let mut borrowed = Vec::new();
        visit(&ast.nodes, "", &mut borrowed)?;
        crate::animation_bindings::preflight_payloads(
            borrowed.iter().map(|(_, _, payload)| *payload),
        )?;
        let work = self
            .component_pages
            .get(&page)
            .map(|graph| &graph.render_work);
        let root = format!("page:{}", page.0);
        let mut output = Vec::new();
        for (path, site, payload) in borrowed {
            let scope = ownership
                .get(&path)
                .and_then(|owner| owner.event_owner.as_deref())
                .unwrap_or(&root);
            let work = work.ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    "animation input scope cache unavailable",
                )
            })?;
            let snapshot = work.input_snapshot(scope).ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    "animation clone-time owner snapshot unavailable",
                )
            })?;
            let source = work
                .attribute_sources(scope)
                .iter()
                .find(|source| source.source_site == site && source.attribute == "animation")
                .cloned()
                .ok_or_else(|| {
                    BridgeError::new(
                        BridgeErrorCode::UnsupportedCapability,
                        "animation evaluator provenance unavailable",
                    )
                })?;
            output.push(crate::animation_bindings::BindingInput {
                occurrence: format!("event:{path}"),
                source_site: site,
                scope_snapshot: snapshot,
                source,
                payload: payload.clone(),
            });
        }
        Ok(output)
    }

    #[cfg(not(any(feature = "quickjs-native", feature = "v8-native")))]
    fn authenticate_component_receipt(
        &mut self,
        _page: PageId,
        receipt: ComponentReceipt,
    ) -> Result<ComponentReceipt, BridgeError> {
        Ok(receipt)
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    fn authenticate_component_receipt(
        &mut self,
        page: PageId,
        mut receipt: ComponentReceipt,
    ) -> Result<ComponentReceipt, BridgeError> {
        if receipt.snapshots.is_empty() {
            return Ok(receipt);
        }
        let scopes = receipt.snapshots.keys().cloned().collect::<Vec<_>>();
        #[allow(unused_variables)]
        let proofs = match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    self.quickjs_engine
                        .as_mut()
                        .ok_or_else(|| {
                            BridgeError::new(BridgeErrorCode::Engine, "QuickJS unavailable")
                        })?
                        .capture_component_snapshot_receipts(page.0, &scopes)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })?
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    return Ok(receipt);
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    self.v8_engine
                        .as_mut()
                        .ok_or_else(|| BridgeError::new(BridgeErrorCode::Engine, "V8 unavailable"))?
                        .capture_component_snapshot_receipts(page.0, &scopes)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })?
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    return Ok(receipt);
                }
            }
        };
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        for (scope, snapshot) in &receipt.snapshots {
            let proof = &proofs["scopes"][scope];
            let Some(json) = proof["snapshotJson"].as_str() else {
                continue;
            };
            let Ok(authentic) = serde_json::from_str::<Value>(json) else {
                continue;
            };
            if authentic == *snapshot {
                if let Some(identity) = ComponentInputIdentity::parse(&proof["identity"]) {
                    let page_token = proofs["pageToken"]
                        .as_str()
                        .and_then(|text| text.parse::<u64>().ok())
                        .filter(|token| *token != 0)
                        .ok_or_else(|| {
                            BridgeError::new(
                                BridgeErrorCode::Engine,
                                "animation Page incarnation unavailable",
                            )
                        })?;
                    let owner = AnimationOwner {
                        page_id: page.0,
                        page_incarnation: page_token,
                        scope_id: Some(scope.clone()),
                        scope_incarnation: Some(identity.token),
                    };
                    let writes = AnimationWrites::from_private(owner, &proof["writeSnapshot"])?;
                    receipt.animation_writes.insert(scope.clone(), writes);
                    receipt.component_inputs.insert(scope.clone(), identity);
                }
            }
        }
        Ok(receipt)
    }

    /// A retained sample carries the same consumed component prefix; it must
    /// never resample a newer graph or live receiver after presentation.
    pub(super) fn carry_consumed_component_inputs(
        &mut self,
        previous_revision: u64,
        next_revision: u64,
    ) {
        if let Some(receipt) = self
            .consumed_component_inputs
            .as_mut()
            .filter(|receipt| receipt.render_revision == previous_revision)
        {
            receipt.render_revision = next_revision;
        }
    }

    /// Called only after a normal generated frame and all its materialization
    /// checks were accepted. The final graph contains the exact component
    /// snapshots used by that frame, not live samples taken after ready/ACK.
    pub(super) fn capture_consumed_component_inputs(&mut self) {
        self.consumed_component_inputs = self.committed_frame_input.as_ref().and_then(|input| {
            let graph = self.component_pages.get(&input.input.page_id)?;
            Some(ConsumedComponentInputs {
                render_revision: input.revision,
                page: input.input.page_id,
                scopes: graph.component_inputs.clone(),
            })
        });
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn component_mutation_was_consumed(
        &self,
        scope: &str,
        event: &Map<String, Value>,
    ) -> bool {
        let Some(receipt) = &self.consumed_component_inputs else {
            return false;
        };
        let Some(input) = self.committed_frame_input.as_ref() else {
            return false;
        };
        if !self.accepted_skia_scene
            || self.browser_route_active()
            || receipt.render_revision != self.skia_backend.renderer.snapshot_revision()
            || input.revision != receipt.render_revision
            || input.input.page_id != receipt.page
            || !self
                .app_service
                .pages()
                .current()
                .is_some_and(|page| page.id == receipt.page)
        {
            return false;
        }
        let Some(accepted) = receipt.scopes.get(scope) else {
            return false;
        };
        if event.get("pageId").and_then(Value::as_str) != Some(receipt.page.0.to_string().as_str())
        {
            return false;
        }
        let identity = json!({"instanceToken":event.get("instanceToken"),"mutationRevision":event.get("mutationRevision")});
        let Some(event_identity) = ComponentInputIdentity::parse(&identity) else {
            return false;
        };
        event_identity.revision != 0
            && event_identity.token == accepted.token
            && event_identity.revision <= accepted.revision
    }

    fn evaluate_view_frontier(
        &self,
        work: &mut RenderWork,
        pending: Vec<PendingViewRender>,
        templates: &BTreeMap<String, WxmlAst>,
        preview: bool,
    ) -> Result<(), BridgeError> {
        if self.engine_execution_is_faulted() {
            return Err(BridgeError::new(
                BridgeErrorCode::Engine,
                "AppService requires a new session",
            ));
        }
        if pending.is_empty() {
            return Ok(());
        }
        fn declares_wxs(nodes: &[WxmlNode]) -> bool {
            nodes.iter().any(|node| match node {
                WxmlNode::Element { tag, children, .. } => tag == "wxs" || declares_wxs(children),
                _ => false,
            })
        }
        let has_view_modules = self.manifest.modern_view.is_some()
            || !self.manifest.view_scripts.is_empty()
            || self
                .manifest
                .templates
                .iter()
                .any(|template| !template.wxs_modules.is_empty())
            || self
                .manifest
                .assets
                .iter()
                .any(|asset| asset.path.ends_with(".wxs"))
            || templates
                .values()
                .any(|template| declares_wxs(&template.nodes));
        if preview && has_view_modules && self.view_execution.borrow().is_available() {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "native View preview has uncached executable work; an isolated restart is required",
            ));
        }
        let tasks = pending
            .iter()
            .map(|job| job.task.clone())
            .collect::<Vec<_>>();
        let result = if self.view_execution.borrow().is_available() {
            self.view_execution
                .borrow_mut()
                .render_documents_with_sources(
                    &self.manifest,
                    templates,
                    &tasks,
                    &self.view_execution_budget(),
                )
        } else {
            tasks
                .iter()
                .map(|task| {
                    let source = templates
                        .get(&task.document_id)
                        .or_else(|| templates.get(&format!("template:{}", task.document_id)))
                        .ok_or_else(|| {
                            BridgeError::new(
                                BridgeErrorCode::Render,
                                "View document is unavailable",
                            )
                        })?;
                    container_ir::evaluate_wxml_with_templates_and_provenance(
                        source,
                        &task.data,
                        templates,
                        Some(&task.document_id),
                    )
                    .map(|ast| (task.task_id.clone(), ast))
                    .map_err(|error| {
                        BridgeError::new(
                            BridgeErrorCode::Render,
                            format!(
                                "template template:{} data evaluation failed: {error}",
                                task.document_id,
                            ),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let decoded = result.and_then(|results| {
            let mut by_id = BTreeMap::new();
            for (id, ast) in results {
                if by_id.insert(id, ast).is_some() {
                    return Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        "duplicate View render result",
                    ));
                }
            }
            if by_id.len() != tasks.len()
                || tasks.iter().any(|task| !by_id.contains_key(&task.task_id))
            {
                return Err(BridgeError::new(
                    BridgeErrorCode::Engine,
                    "incomplete View render result batch",
                ));
            }
            Ok(by_id)
        });
        match decoded {
            Ok(mut results) => work.commit_batch_with_sources(
                pending
                    .into_iter()
                    .map(|job| {
                        (
                            job.ticket,
                            Ok(results.remove(&job.task.task_id).expect("validated task")),
                        )
                    })
                    .collect(),
            ),
            Err(error) => {
                // A later task can fail after earlier WXS calls changed state.
                // Cache the failed batch in full so discovery cannot replay it.
                work.commit_batch(
                    pending
                        .into_iter()
                        .map(|job| (job.ticket, Err(error.clone())))
                        .collect(),
                )?;
                Err(error)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_cached_scope(
        &self,
        work: &mut RenderWork,
        scope: &str,
        template: &str,
        data: &Value,
        templates: &BTreeMap<String, WxmlAst>,
        preview: bool,
    ) -> Result<WxmlAst, BridgeError> {
        let mut pending = Vec::new();
        if let Some(ast) = read_scope_template(work, scope, template, data, &mut pending)? {
            return Ok(ast);
        }
        self.evaluate_view_frontier(work, pending, templates, preview)?;
        read_scope_template(work, scope, template, data, &mut Vec::new())?.ok_or_else(|| {
            BridgeError::new(
                BridgeErrorCode::Engine,
                "View render work was not committed",
            )
        })
    }

    fn release_view_scopes(&self, scopes: &[String]) -> Result<(), BridgeError> {
        self.cleanup_view_scopes(scopes, ViewScopeCleanup::AcknowledgedRelease)
    }

    fn cleanup_view_scopes(
        &self,
        scopes: &[String],
        cleanup: ViewScopeCleanup,
    ) -> Result<(), BridgeError> {
        if self.engine_execution_is_faulted() {
            return Err(BridgeError::new(
                BridgeErrorCode::Engine,
                "AppService requires a new session",
            ));
        }
        // Acknowledged release still needs a successful View-side
        // acknowledgement. Once the View has been poisoned, treating an
        // unavailable provider (or an empty scope set) as a successful
        // release would silently drop native ownership and make the next
        // session observe a stale component graph. Final retirement is the
        // explicit escape hatch: it invalidates the poisoned View without
        // asking it to execute another release batch.
        if matches!(cleanup, ViewScopeCleanup::AcknowledgedRelease)
            && self.view_execution.borrow().is_faulted()
        {
            return Err(BridgeError::new(
                BridgeErrorCode::Engine,
                "AppService requires a new session",
            ));
        }
        self.observers.borrow_mut().release_scopes(scopes);
        if matches!(cleanup, ViewScopeCleanup::FinalSessionRetirement)
            && self.view_execution.borrow_mut().retire_poisoned()
        {
            return Ok(());
        }
        if scopes.is_empty() || !self.view_execution.borrow().is_available() {
            return Ok(());
        }
        self.view_execution
            .borrow_mut()
            .release_scopes(scopes, &self.view_execution_budget())
    }

    /// Terminal app unload only. A healthy View still acknowledges release;
    /// a known-poisoned View relinquishes native ownership without guest JS.
    pub(super) fn retire_standalone_view_scopes(&mut self) -> Result<(), BridgeError> {
        let scopes = self
            .standalone_render_work
            .scope_ids()
            .into_iter()
            .collect::<Vec<_>>();
        self.cleanup_view_scopes(&scopes, ViewScopeCleanup::FinalSessionRetirement)?;
        self.standalone_render_work = RenderWork::default();
        Ok(())
    }

    pub(super) fn ensure_component_page_reusable(&self, page: PageId) -> Result<(), BridgeError> {
        if let Some(error) = self
            .component_pages
            .get(&page)
            .and_then(|graph| graph.reconciliation_failure.as_ref())
        {
            return Err(error.clone());
        }
        Ok(())
    }

    /// Share the initial component preparation's page evaluation with its
    /// first committed frame. Data changes in onLoad/onShow reserve new work;
    /// lifecycle metadata alone does not replay document evaluation.
    pub(super) fn evaluate_page_template(
        &mut self,
        page: PageId,
        template: &str,
        _source: &WxmlAst,
        data: &Value,
        templates: &BTreeMap<String, WxmlAst>,
    ) -> Result<WxmlAst, BridgeError> {
        self.ensure_component_page_reusable(page)?;
        let fingerprint = render_program_fingerprint(&self.manifest, templates)?;
        let mut work = self
            .component_pages
            .entry(page)
            .or_default()
            .render_work
            .clone();
        work.begin_program(fingerprint);
        let result = self.evaluate_cached_scope(
            &mut work,
            &format!("page:{}", page.0),
            template,
            data,
            templates,
            false,
        );
        self.component_pages.entry(page).or_default().render_work = work;
        result
    }

    /// Candidate evaluation owns a cloned work cache. It cannot publish a
    /// speculative result or error into the live page's retained work.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn preview_page_template(
        &self,
        live: &Session,
        page: PageId,
        template: &str,
        _source: &WxmlAst,
        data: &Value,
        templates: &BTreeMap<String, WxmlAst>,
    ) -> Result<WxmlAst, BridgeError> {
        live.ensure_component_page_reusable(page)?;
        let mut work = live
            .component_pages
            .get(&page)
            .map(|graph| graph.render_work.clone())
            .unwrap_or_default();
        work.begin_program(render_program_fingerprint(&self.manifest, templates)?);
        self.evaluate_cached_scope(
            &mut work,
            &format!("page:{}", page.0),
            template,
            data,
            templates,
            true,
        )
    }

    pub(super) fn evaluate_standalone_template(
        &mut self,
        live: Option<&Session>,
        template: &str,
        _source: &WxmlAst,
        data: &Value,
        templates: &BTreeMap<String, WxmlAst>,
    ) -> Result<WxmlAst, BridgeError> {
        let mut work = live
            .map(|session| session.standalone_render_work.clone())
            .unwrap_or_else(|| self.standalone_render_work.clone());
        work.begin_program(render_program_fingerprint(&self.manifest, templates)?);
        let result = self.evaluate_cached_scope(
            &mut work,
            "standalone",
            template,
            data,
            templates,
            live.is_some(),
        );
        if live.is_none() {
            self.standalone_render_work = work;
        }
        result
    }

    /// The declarative/headless path uses the same occurrence and slot planner
    /// as managed components. Preview work belongs to the candidate, never the
    /// live page; failed inputs remain cached without replacing the last frame.
    pub(super) fn declarative_component_tree(
        &mut self,
        page: Option<PageId>,
        ast: &WxmlAst,
        template: &str,
        templates: &BTreeMap<String, WxmlAst>,
        live: Option<&Session>,
    ) -> Result<(WxmlAst, BTreeMap<String, RenderOwnership>), BridgeError> {
        let source = live.unwrap_or(self);
        if let Some(page) = page {
            source.ensure_component_page_reusable(page)?;
        }
        let mut work = page
            .and_then(|page| source.component_pages.get(&page))
            .map(|graph| graph.render_work.clone())
            .unwrap_or_else(|| {
                if page.is_none() {
                    source.standalone_render_work.clone()
                } else {
                    RenderWork::default()
                }
            });
        work.begin_program(render_program_fingerprint(&self.manifest, templates)?);
        let root_scope = page
            .map(|page| format!("page:{}", page.0))
            .unwrap_or_else(|| "standalone".into());
        let mut specs = Vec::new();
        let result = self
            .settle_owned_components(
                own_nodes(&ast.nodes, template, None),
                &root_scope,
                None,
                "",
                templates,
                ComponentExpansion::Declarative,
                &mut work,
                &mut specs,
                0,
                live.is_some(),
                self,
            )
            .and_then(|owned| {
                let mut retained = BTreeSet::from([root_scope]);
                for spec in &specs {
                    let scope = spec["scopeId"].as_str().expect("planned scope").to_owned();
                    if !retained.insert(scope) {
                        return Err(BridgeError::new(
                            BridgeErrorCode::Render,
                            "duplicate keyed component identity",
                        ));
                    }
                }
                // A successful plan retires missing occurrences, including work
                // from an earlier rejected plan. Unused light content never enters
                // this set; hidden/cached pages retain their own independent work.
                if live.is_none() {
                    let removed = work
                        .scope_ids()
                        .difference(&retained)
                        .cloned()
                        .collect::<Vec<_>>();
                    self.release_view_scopes(&removed)?;
                }
                work.retain_scopes(&retained);
                let mut ownership = BTreeMap::new();
                let nodes = flatten(owned, "", &mut ownership);
                Ok((
                    WxmlAst {
                        version: ast.version,
                        nodes,
                    },
                    ownership,
                ))
            });
        if live.is_none() {
            if let Some(page) = page {
                self.component_pages.entry(page).or_default().render_work = work;
            } else {
                self.standalone_render_work = work;
            }
        }
        result
    }

    #[cfg(test)]
    pub(super) fn clone_page_render_work(
        &self,
        page: PageId,
        templates: &BTreeMap<String, WxmlAst>,
    ) -> Result<RenderWork, BridgeError> {
        let mut work = self
            .component_pages
            .get(&page)
            .map(|graph| graph.render_work.clone())
            .unwrap_or_default();
        work.begin_program(render_program_fingerprint(&self.manifest, templates)?);
        Ok(work)
    }

    #[cfg(test)]
    pub(super) fn commit_page_render_work(&mut self, page: PageId, work: RenderWork) {
        self.component_pages.entry(page).or_default().render_work = work;
    }

    /// Resolve actual entry modules, not every component-scoped helper chunk.
    pub(super) fn component_module(&self, template: &str) -> Option<String> {
        let path = template.strip_prefix("template:").unwrap_or(template);
        let stem = path.strip_suffix(".wxml")?;
        [".js", ".mjs", ".cjs", ".ts", ".mts", ".cts"]
            .into_iter()
            .find_map(|extension| {
                [
                    format!("module:{stem}{extension}"),
                    format!("{stem}{extension}"),
                ]
                .into_iter()
                .find(|id| self.manifest.modules.iter().any(|module| module.id == *id))
            })
    }

    pub(super) fn managed_module_ids(&self) -> Vec<String> {
        // Leaf components need not own a usingComponents relation table, and
        // valid entries can live outside a directory named `components`.
        // Resolve referenced template/module pairs instead of guessing from
        // module scope or configuring zero-registration shared chunks.
        let templates = self
            .manifest
            .templates
            .iter()
            .map(|template| (template.id.clone(), WxmlAst::default()))
            .collect::<BTreeMap<_, _>>();
        let mut ids = self
            .manifest
            .components
            .iter()
            .flat_map(|entry| entry.using_components.values())
            .filter_map(|target| find_component_template(target, &templates))
            .filter_map(|(template, _)| self.component_module(&template))
            .collect::<Vec<_>>();
        ids.sort();
        ids.dedup();
        ids
    }

    fn component_batch(
        &mut self,
        page: PageId,
        phase: &str,
        instances: &[Value],
        remove: &[String],
    ) -> Result<ComponentReceipt, BridgeError> {
        self.component_batch_with_selection(page, phase, instances, remove, None, None)
    }

    fn component_batch_with_selection(
        &mut self,
        page: PageId,
        phase: &str,
        instances: &[Value],
        remove: &[String],
        selection_nodes: Option<&[Value]>,
        event_nodes: Option<&[Value]>,
    ) -> Result<ComponentReceipt, BridgeError> {
        if phase == "dispose" {
            let mut scopes = component_scope_ids(instances);
            scopes.extend(remove.iter().cloned());
            self.animation_writes.retire_scopes(page.0, &scopes);
            self.animation_bindings.retire_scopes(page.0, &scopes);
            self.animation_playback.retire_scopes(page.0, &scopes);
            self.retire_native_component_owners(page, Some(&scopes));
            self.retire_owned_canvas_owners(page, Some(&scopes));
            self.cancel_touches_for_scopes(page, &scopes)?;
        }
        let mut batch = json!({"version":1,"phase":phase,"pageId":page.0,"instances":instances,"remove":remove});
        if let Some(nodes) = selection_nodes {
            batch["selectionNodes"] = json!(nodes);
        }
        if let Some(nodes) = event_nodes {
            batch["eventNodes"] = json!(nodes);
        }
        let values = self.call_engine(
            CallTarget::Global {
                name: "__container_reconcile_components".into(),
            },
            vec![batch],
        )?;
        let mut expected = component_scope_ids(instances);
        if phase == "dispose" {
            expected.extend(remove.iter().cloned());
        }
        let receipt = component_receipt(values, expected, phase, phase == "dispose")?;
        if phase == "dispose" {
            Ok(receipt)
        } else {
            self.authenticate_component_receipt(page, receipt)
        }
    }

    fn merge_component_snapshots(graph: &mut ManagedPage, result: ComponentReceipt) {
        for (scope, writes) in &result.animation_writes {
            let mut snapshot = AnimationScope::new(writes.clone());
            // Relation/lifetime receipts refresh this receiver's local write
            // prefix after planning. Preserve the parent's already cloned
            // property origins across that refresh, never across incarnations.
            if let Some(previous) = graph
                .render_work
                .input_snapshot(scope)
                .filter(|previous| previous.owner == writes.owner)
            {
                snapshot.forwarded_inputs = previous.forwarded_inputs.clone();
            }
            graph
                .render_work
                .set_input_snapshot(scope, Arc::new(snapshot));
        }
        for scope in result.snapshots.keys() {
            graph.component_inputs.remove(scope);
            graph.snapshots_dirty.remove(scope);
        }
        graph.component_inputs.extend(result.component_inputs);
        graph.snapshots.extend(result.snapshots);
    }

    fn refresh_component_snapshots(
        &mut self,
        page: PageId,
        graph: &mut ManagedPage,
    ) -> Result<(), BridgeError> {
        if graph.instances.is_empty() {
            return Ok(());
        }
        let scopes = component_scope_ids(&graph.instances);
        let values = self.call_engine(
            CallTarget::Global {
                name: "__container_snapshot_component_scopes".into(),
            },
            vec![json!({"version":1,"pageId":page.0,"scopeIds":scopes})],
        )?;
        Self::merge_component_snapshots(
            graph,
            self.authenticate_component_receipt(
                page,
                component_receipt(values, scopes, "snapshot", false)?,
            )?,
        );
        Ok(())
    }
}
