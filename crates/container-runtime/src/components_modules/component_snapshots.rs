impl Session {
    /// Commit live references once the complete composed frontier has attached.
    /// Relation callbacks stay inside the isolate; return all survivor snapshots
    /// so unlinked/linked setData participates in the same convergence loop.
    fn component_relation_batch(
        &mut self,
        page: PageId,
        instances: &[Value],
        silent: bool,
    ) -> Result<ComponentReceipt, BridgeError> {
        let scopes = instances
            .iter()
            .filter_map(|instance| instance.get("scopeId").and_then(Value::as_str))
            .collect::<Vec<_>>();
        let values = self.call_engine(
            CallTarget::Global {
                name: "__container_commit_component_relations".into(),
            },
            vec![json!({"version":1,"pageId":page.0,"scopeIds":scopes,"silent":silent})],
        )?;
        self.authenticate_component_receipt(
            page,
            component_receipt(values, component_scope_ids(instances), "relations", false)?,
        )
    }

    fn component_page_lifetime_batch(
        &mut self,
        page: PageId,
        name: &str,
        args: Vec<Value>,
        instances: &[Value],
    ) -> Result<ComponentReceipt, BridgeError> {
        let scopes = instances
            .iter()
            .filter_map(|instance| instance.get("scopeId").and_then(Value::as_str))
            .collect::<Vec<_>>();
        if scopes.is_empty() {
            return Ok(ComponentReceipt {
                animation_writes: BTreeMap::new(),
                snapshots: BTreeMap::new(),
                component_inputs: BTreeMap::new(),
            });
        }
        let values = self.call_engine(
            CallTarget::Global {
                name: "__container_invoke_component_page_lifetimes".into(),
            },
            vec![json!({"version":1,"pageId":page.0,"name":name,"args":args,"scopeIds":scopes})],
        )?;
        self.authenticate_component_receipt(
            page,
            component_receipt(values, component_scope_ids(instances), name, false)?,
        )
    }

    /// Page visibility crosses the engine once, even for large component trees.
    /// The dedicated entrypoint cannot be shadowed by an ordinary method named
    /// show/hide/resize. Returned snapshots include synchronous hook setData.
    pub(super) fn dispatch_component_page_lifetime(
        &mut self,
        page: PageId,
        name: &str,
        args: Vec<Value>,
    ) -> Result<(), BridgeError> {
        self.ensure_component_page_reusable(page)?;
        let Some(instances) = self
            .component_pages
            .get(&page)
            .map(|graph| graph.instances.clone())
        else {
            return Ok(());
        };
        let result = match self.component_page_lifetime_batch(page, name, args, &instances) {
            Ok(result) => result,
            Err(error) => return Err(self.invalidate_component_page(page, error, "page lifetime")),
        };
        if let Some(graph) = self.component_pages.get_mut(&page) {
            Self::merge_component_snapshots(graph, result);
        }
        Ok(())
    }

    fn invalidate_component_page(
        &mut self,
        page: PageId,
        mut error: BridgeError,
        operation: &str,
    ) -> BridgeError {
        self.invalidate_browser_page(page);
        error.message.push_str(&format!(
            "; component {operation} returned no complete acknowledgement; managed component page invalidated; session restart required"
        ));
        if let Some(graph) = self.component_pages.get_mut(&page) {
            graph.reconciliation_failure = Some(error.clone());
        }
        error
    }

    /// Refresh a candidate's cloned graph from immutable mutation receipts.
    /// These were captured inside the completed setData turn, so this native
    /// read invokes no live serializer, application callback or job checkpoint.
    pub(super) fn prepare_dev_component_snapshots(
        &mut self,
        candidate: &mut Session,
    ) -> Result<(), BridgeError> {
        let Some(page) = self.app_service.pages().current().map(|page| page.id) else {
            return Ok(());
        };
        self.ensure_component_page_reusable(page)?;
        let Some(mut graph) = self.component_pages.get(&page).cloned() else {
            return Ok(());
        };
        if graph.snapshots_dirty.is_empty() {
            return Ok(());
        }
        let scopes = graph.snapshots_dirty.iter().cloned().collect::<Vec<_>>();
        let unavailable = || {
            BridgeError::new(
            BridgeErrorCode::Cancelled,
            "pending component data has no complete immutable snapshot; render normally before development presentation",
        )
        };
        #[allow(unused_variables)]
        let proofs = match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    self.quickjs_engine
                        .as_mut()
                        .ok_or_else(unavailable)?
                        .capture_component_data_receipts(page.0, &scopes)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })?
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    return Err(unavailable());
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    self.v8_engine
                        .as_mut()
                        .ok_or_else(unavailable)?
                        .capture_component_data_receipts(page.0, &scopes)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })?
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    return Err(unavailable());
                }
            }
        };
        #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
        {
            let page_token = proofs["pageToken"]
                .as_str()
                .and_then(|text| text.parse::<u64>().ok())
                .filter(|token| *token != 0)
                .ok_or_else(unavailable)?;
            let mut receipt = ComponentReceipt {
                snapshots: BTreeMap::new(),
                animation_writes: BTreeMap::new(),
                component_inputs: BTreeMap::new(),
            };
            for scope in scopes {
                let proof = &proofs["scopes"][&scope];
                let snapshot: Value =
                    serde_json::from_str(proof["snapshotJson"].as_str().ok_or_else(unavailable)?)
                        .map_err(|_| unavailable())?;
                if !snapshot.get("data").is_some_and(Value::is_object)
                    || !snapshot.get("properties").is_some_and(Value::is_object)
                {
                    return Err(unavailable());
                }
                let identity =
                    ComponentInputIdentity::parse(&proof["identity"]).ok_or_else(unavailable)?;
                let owner = AnimationOwner {
                    page_id: page.0,
                    page_incarnation: page_token,
                    scope_id: Some(scope.clone()),
                    scope_incarnation: Some(identity.token),
                };
                receipt.animation_writes.insert(
                    scope.clone(),
                    AnimationWrites::from_private(owner, &proof["writeSnapshot"])?,
                );
                receipt.component_inputs.insert(scope.clone(), identity);
                receipt.snapshots.insert(scope, snapshot);
            }
            Self::merge_component_snapshots(&mut graph, receipt);
            candidate.component_pages.insert(page, graph);
        }
        Ok(())
    }

    /// Evaluate a presentation candidate against the last accepted component
    /// snapshots. This path is read-only: it never prepares scopes, publishes
    /// indexes or invokes JavaScript. A changed input/topology needs isolated
    /// startup rather than speculative mutation of the live component heap.
    pub(super) fn preview_managed_component_tree(
        &self,
        executor: &Session,
        page: PageId,
        ast: &WxmlAst,
        template: &str,
        templates: &BTreeMap<String, WxmlAst>,
    ) -> Result<(WxmlAst, BTreeMap<String, RenderOwnership>, ManagedPage), BridgeError> {
        self.ensure_component_page_reusable(page)?;
        let mut graph = executor
            .component_pages
            .get(&page)
            .or_else(|| self.component_pages.get(&page))
            .cloned()
            .unwrap_or_default();
        if !graph.snapshots_dirty.is_empty() {
            return Err(BridgeError::new(
                BridgeErrorCode::Cancelled,
                "pending component data requires an ordinary render before development presentation",
            ));
        }
        graph
            .render_work
            .begin_program(render_program_fingerprint(&self.manifest, templates)?);
        let mut specs = Vec::new();
        let owned = self.settle_owned_components(
            own_nodes(&ast.nodes, template, None),
            &format!("page:{}", page.0),
            None,
            "",
            templates,
            ComponentExpansion::Managed {
                snapshots: &graph.snapshots,
                prepared_bindings: &graph.prepared_bindings,
            },
            &mut graph.render_work,
            &mut specs,
            0,
            true,
            executor,
        )?;
        let inputs = |instances: &[Value]| {
            instances
                .iter()
                .map(|instance| {
                    json!({
                        "scopeId": instance["scopeId"],
                        "moduleId": instance["moduleId"],
                        "parentScopeId": instance["parentScopeId"],
                        "ownerScopeId": instance["ownerScopeId"],
                        "properties": instance["properties"],
                    })
                })
                .collect::<Vec<_>>()
        };
        if inputs(&specs) != inputs(&graph.instances) {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "presentation preview changed managed component inputs or topology; an isolated restart is required",
            ));
        }
        graph.selection_nodes = collect_selection_nodes(&owned, &mut specs);
        graph.event_nodes = collect_event_nodes(&owned)?;
        graph.instances = specs;
        let mut ownership = BTreeMap::new();
        let nodes = flatten(owned, "", &mut ownership);
        Ok((
            WxmlAst {
                version: ast.version,
                nodes,
            },
            ownership,
            graph,
        ))
    }

    fn dev_component_presentation_transport(
        &mut self,
        payload: Value,
    ) -> Result<Value, BridgeError> {
        match self.config.engine {
            EngineKind::Quickjs => {
                #[cfg(feature = "quickjs-native")]
                {
                    self.quickjs_engine
                        .as_mut()
                        .ok_or_else(|| {
                            BridgeError::new(BridgeErrorCode::Engine, "QuickJS unavailable")
                        })?
                        .component_presentation(payload)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })
                }
                #[cfg(not(feature = "quickjs-native"))]
                {
                    Err(BridgeError::new(
                        BridgeErrorCode::Engine,
                        "QuickJS unavailable",
                    ))
                }
            }
            EngineKind::V8 => {
                #[cfg(feature = "v8-native")]
                {
                    self.v8_engine
                        .as_mut()
                        .ok_or_else(|| BridgeError::new(BridgeErrorCode::Engine, "V8 unavailable"))?
                        .component_presentation(payload)
                        .map_err(|error| {
                            engine_bridge_error(error.into_core_error(), BridgeErrorCode::Engine)
                        })
                }
                #[cfg(not(feature = "v8-native"))]
                {
                    Err(BridgeError::new(BridgeErrorCode::Engine, "V8 unavailable"))
                }
            }
        }
    }

    pub(super) fn prepare_dev_component_indexes(
        &mut self,
        candidate: &Session,
    ) -> Result<Option<(PageId, String)>, BridgeError> {
        let Some(page) = self.app_service.pages().current().map(|page| page.id) else {
            return Ok(None);
        };
        let Some(graph) = candidate.component_pages.get(&page) else {
            return Ok(None);
        };
        self.prepare_dev_component_graph_indexes(page, graph)
    }

    pub(super) fn prepare_dev_component_graph_indexes(
        &mut self,
        page: PageId,
        graph: &ManagedPage,
    ) -> Result<Option<(PageId, String)>, BridgeError> {
        if self.component_pages.get(&page).is_some_and(|previous| {
            previous.selection_nodes == graph.selection_nodes
                && previous.event_nodes == graph.event_nodes
        }) {
            return Ok(None);
        }
        let result = self.dev_component_presentation_transport(json!({
            "phase":"stage","pageId":page.0.to_string(),"scopes":component_scope_ids(&graph.instances),
            "selectionNodes":graph.selection_nodes,"eventNodes":graph.event_nodes,
        }))?;
        let ticket = result
            .get("ticket")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                BridgeError::new(
                    BridgeErrorCode::Engine,
                    "component presentation omitted its ticket",
                )
            })?;
        Ok(Some((page, ticket.into())))
    }

    pub(super) fn commit_dev_component_indexes(
        &mut self,
        prepared: Option<(PageId, String)>,
    ) -> Result<(), BridgeError> {
        let Some((page, ticket)) = prepared else {
            return Ok(());
        };
        match self.dev_component_presentation_transport(json!({"phase":"commit","ticket":ticket})) {
            Ok(Value::Bool(true)) => Ok(()),
            result => {
                let error = result.err().unwrap_or_else(|| {
                    BridgeError::new(
                        BridgeErrorCode::Engine,
                        "component presentation commit was not acknowledged",
                    )
                });
                self.retire_skia_frame_authority();
                Err(self.invalidate_component_page(page, error, "development metadata commit"))
            }
        }
    }

    /// Every frontier crosses the engine once as a batch. Nested templates
    /// require their parent's default data/observers before discovery, so the
    /// traversal converges by depth rather than issuing per-node FFI calls.
    pub(super) fn managed_component_tree(
        &mut self,
        page: PageId,
        ast: &WxmlAst,
        template: &str,
        templates: &BTreeMap<String, WxmlAst>,
    ) -> Result<(WxmlAst, BTreeMap<String, RenderOwnership>), BridgeError> {
        self.ensure_component_page_reusable(page)?;
        let mut graph = self.component_pages.get(&page).cloned().unwrap_or_default();
        graph
            .render_work
            .begin_program(render_program_fingerprint(&self.manifest, templates)?);
        // A failed frontier's cleanup retains no transient native heap. Check
        // its bounded memo against current live inputs before preparing again.
        self.refresh_component_snapshots(page, &mut graph)?;
        let input = graph.frontier_input(page, ast);
        if let Some((rejected, error)) = &graph.rejected_frontier {
            if *rejected == input {
                return Err(error.clone());
            }
        }
        graph.rejected_frontier = None;
        let mut original = graph.clone();
        // A failed engine call has no commit receipt. In particular, the JS
        // batch may have completed before serialization/microtasks failed.
        let mut uncertain_mutation = None;
        let result = (|| {
            let mut previous = Vec::new();
            let mut published_selection_nodes = graph.selection_nodes.clone();
            let mut published_event_nodes = graph.event_nodes.clone();
            for _ in 0..64 {
                let mut specs = Vec::new();
                let owned = self.expand_owned_components(
                    own_nodes(&ast.nodes, template, None),
                    &format!("page:{}", page.0),
                    None,
                    "",
                    templates,
                    ComponentExpansion::Managed {
                        snapshots: &graph.snapshots,
                        prepared_bindings: &graph.prepared_bindings,
                    },
                    &mut graph.render_work,
                    &mut specs,
                    0,
                )?;
                let selection_nodes = collect_selection_nodes(&owned, &mut specs);
                let event_nodes = collect_event_nodes(&owned)?;
                let scopes = specs
                    .iter()
                    .filter_map(|entry| entry.get("scopeId").and_then(Value::as_str))
                    .collect::<std::collections::BTreeSet<_>>();
                if scopes.len() != specs.len() {
                    return Err(BridgeError::new(
                        BridgeErrorCode::Render,
                        "duplicate keyed component identity",
                    ));
                }
                if specs == previous {
                    // Properties/observers may change ordinary nodes without
                    // changing any component record. Publish the final index
                    // before attached hooks, including native-only frontiers.
                    if graph.selection_index_active
                        && (selection_nodes != published_selection_nodes
                            || event_nodes != published_event_nodes)
                    {
                        uncertain_mutation = Some("publish frontier");
                        self.component_batch_with_selection(
                            page,
                            "publish",
                            &specs,
                            &[],
                            Some(&selection_nodes),
                            Some(&event_nodes),
                        )?;
                        uncertain_mutation = None;
                        published_selection_nodes = selection_nodes.clone();
                        published_event_nodes = event_nodes.clone();
                    }
                    // Attach only after the full pre-order graph is known.
                    // Include occurrences constructed by an earlier frontier
                    // in this render, even if an attached hook hid them before
                    // any tree was accepted.
                    let removed = graph.ordered_scopes(
                        graph
                            .snapshots
                            .keys()
                            .filter(|scope| !scopes.contains(scope.as_str()))
                            .cloned(),
                    )?;
                    let before = graph.snapshots.clone();
                    if !specs.is_empty() {
                        uncertain_mutation = Some("attach frontier");
                        let result = self.component_batch(page, "attach", &specs, &[])?;
                        uncertain_mutation = None;
                        Self::merge_component_snapshots(&mut graph, result);
                        if self.component_visible_pages.get(&page) == Some(&true) {
                            // Newly attached occurrences on a visible page need
                            // show too. Engine-side attempt flags skip survivors,
                            // including a hook that threw on an earlier frontier.
                            uncertain_mutation = Some("show frontier");
                            let result = self.component_page_lifetime_batch(
                                page,
                                "show",
                                Vec::new(),
                                &specs,
                            )?;
                            uncertain_mutation = None;
                            Self::merge_component_snapshots(&mut graph, result);
                        }
                    }
                    if graph.snapshots != before {
                        previous = Vec::new();
                        continue;
                    }
                    if !removed.is_empty() {
                        uncertain_mutation = Some("dispose removed scopes");
                        self.component_batch(page, "dispose", &[], &removed)?;
                        uncertain_mutation = None;
                        for scope in &removed {
                            graph.snapshots.remove(scope);
                            graph.snapshots_dirty.remove(scope);
                            graph.component_inputs.remove(scope);
                        }
                        graph.release_scope_leases(&removed);
                        graph.render_work.release_scopes(&removed);
                    }
                    // Successful disposal is already irreversible, even when
                    // the following relation batch fails without a receipt.
                    // Never restore an accepted graph containing dead scopes.
                    graph.instances = specs.clone();
                    graph.selection_nodes = selection_nodes.clone();
                    graph.event_nodes = event_nodes.clone();
                    original = graph.clone();
                    // AppService disposal already crossed its irreversible
                    // boundary. A failed View release must not restore it.
                    self.release_view_scopes(&removed)?;
                    uncertain_mutation = Some("commit component relations");
                    let result = self.component_relation_batch(page, &specs, false)?;
                    uncertain_mutation = None;
                    Self::merge_component_snapshots(&mut graph, result);
                    // detached/unlinked/linked have now crossed an irreversible
                    // lifecycle boundary. A later hook-driven render can fail,
                    // but must recover this live topology rather than resurrect
                    // occurrences whose detached hooks already ran and freed.
                    graph.instances = specs.clone();
                    graph.selection_nodes = selection_nodes.clone();
                    graph.event_nodes = event_nodes.clone();
                    original = graph.clone();
                    if graph.snapshots != before {
                        previous = Vec::new();
                        continue;
                    }
                    graph.instances = specs;
                    graph.selection_nodes = selection_nodes;
                    graph.event_nodes = event_nodes;
                    let mut ownership = BTreeMap::new();
                    let nodes = flatten(owned, "", &mut ownership);
                    return Ok((
                        WxmlAst {
                            version: ast.version,
                            nodes,
                        },
                        ownership,
                    ));
                }
                graph.lease_frontier(&specs)?;
                uncertain_mutation = Some("prepare frontier");
                // Publication can complete before the acknowledgement fails.
                // Own even a native-only index until explicit empty publish.
                graph.selection_index_active = true;
                let result = self.component_batch_with_selection(
                    page,
                    "prepare",
                    &specs,
                    &[],
                    Some(&selection_nodes),
                    Some(&event_nodes),
                )?;
                uncertain_mutation = None;
                graph.acknowledge_frontier(&specs);
                published_selection_nodes = selection_nodes;
                published_event_nodes = event_nodes;
                Self::merge_component_snapshots(&mut graph, result);
                previous = specs;
            }
            Err(BridgeError::new(
                BridgeErrorCode::Render,
                "component graph did not converge after 64 batched frontiers",
            ))
        })();
        if let Err(mut error) = result {
            // A rejected dynamic frontier must not leak newly constructed
            // occurrences. Existing JS effects remain ordinary runtime state;
            // dev reloads that can change topology use an isolated session.
            let mut recovery_failure = uncertain_mutation
                .map(|phase| format!("{phase} returned no mutation acknowledgement"));
            let added = match graph.ordered_scopes(
                graph
                    .snapshots
                    .keys()
                    .filter(|scope| !original.snapshots.contains_key(*scope))
                    .cloned(),
            ) {
                Ok(added) => added,
                Err(ownership) => {
                    let detail = format!("cannot order rejected frontier: {}", ownership.message);
                    if let Some(failure) = &mut recovery_failure {
                        failure.push_str(&format!("; {detail}"));
                    } else {
                        recovery_failure = Some(detail);
                    }
                    Vec::new()
                }
            };
            if recovery_failure.is_none() && !added.is_empty() {
                match self.component_batch(page, "dispose", &[], &added) {
                    Ok(_) => {
                        for scope in &added {
                            graph.snapshots.remove(scope);
                            graph.snapshots_dirty.remove(scope);
                            graph.component_inputs.remove(scope);
                        }
                        graph.release_scope_leases(&added);
                        graph.render_work.release_scopes(&added);
                        if let Err(cleanup) = self.release_view_scopes(&added) {
                            recovery_failure = Some(format!(
                                "release rejected View scopes failed: {}: {}",
                                cleanup.code, cleanup.message
                            ));
                        }
                    }
                    Err(cleanup) => {
                        recovery_failure = Some(format!(
                            "dispose rejected frontier failed: {}: {}",
                            cleanup.code, cleanup.message
                        ));
                    }
                }
            }
            // Restore the accepted reference tree without rerunning observers
            // or hooks. User JS state is not a transaction, but a rejected
            // frontier must not replace selection for the retained frame.
            if recovery_failure.is_none()
                && (graph.selection_index_active || original.selection_index_active)
            {
                match self.component_batch_with_selection(
                    page,
                    "publish",
                    &original.instances,
                    &[],
                    Some(&original.selection_nodes),
                    Some(&original.event_nodes),
                ) {
                    Ok(_) => {
                        // Restore itself can create a native-only engine index
                        // for a page that had never published one. Own cleanup
                        // even if the following relation restoration fails.
                        original.selection_index_active = true;
                        if let Err(cleanup) =
                            self.component_relation_batch(page, &original.instances, true)
                        {
                            recovery_failure = Some(format!(
                                "restore component relations failed: {}: {}",
                                cleanup.code, cleanup.message
                            ));
                        }
                    }
                    Err(cleanup) => {
                        recovery_failure = Some(format!(
                            "restore accepted selection failed: {}: {}",
                            cleanup.code, cleanup.message
                        ));
                    }
                }
            }
            if recovery_failure.is_none() {
                // Cleanup can run detached/unlinked callbacks which update a
                // survivor. Memoize those final inputs, not stale pre-failure
                // snapshots, while still owning no disposed transient scopes.
                let mut accepted = original.clone();
                accepted.prepared_bindings = graph.prepared_bindings.clone();
                match self.refresh_component_snapshots(page, &mut accepted) {
                    Ok(()) => {
                        accepted.render_work = graph.render_work.clone();
                        let rejected = accepted.frontier_input(page, ast);
                        original.snapshots = accepted.snapshots;
                        original.rejected_frontier = Some((rejected, error.clone()));
                    }
                    Err(cleanup) => {
                        recovery_failure = Some(format!(
                            "refresh recovered component inputs failed: {}: {}",
                            cleanup.code, cleanup.message
                        ));
                    }
                }
            }
            // Evaluated code is not rolled back with graph indexes. Preserve
            // survivor results/errors so a rejected input cannot execute anew
            // during the next idle attempt; transient scopes were released.
            if let Some(failure) = recovery_failure {
                // Preserve the original failure/code and expose the secondary
                // failure explicitly. No further engine operation is safe:
                // retain all still-owned scopes/work for eventual teardown,
                // and require the host to replace the session before reuse.
                error.message.push_str(&format!(
                    "; component recovery: {failure}; managed component page invalidated; session restart required"
                ));
                graph.reconciliation_failure = Some(error.clone());
                self.component_pages.insert(page, graph);
            } else {
                original.render_work = graph.render_work;
                // A recovered graph rolls back indexes, not acknowledged
                // parent inputs already applied inside the JavaScript heap.
                original.prepared_bindings = graph.prepared_bindings;
                self.component_pages.insert(page, original);
            }
            Err(error)
        } else {
            self.component_pages.insert(page, graph);
            result
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn expand_owned_components(
        &self,
        nodes: Vec<OwnedNode>,
        root_scope: &str,
        parent_scope: Option<&str>,
        path: &str,
        templates: &BTreeMap<String, WxmlAst>,
        mode: ComponentExpansion<'_>,
        work: &mut RenderWork,
        specs: &mut Vec<Value>,
        depth: usize,
    ) -> Result<Vec<OwnedNode>, BridgeError> {
        self.settle_owned_components(
            nodes,
            root_scope,
            parent_scope,
            path,
            templates,
            mode,
            work,
            specs,
            depth,
            false,
            self,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn settle_owned_components(
        &self,
        nodes: Vec<OwnedNode>,
        root_scope: &str,
        parent_scope: Option<&str>,
        path: &str,
        templates: &BTreeMap<String, WxmlAst>,
        mode: ComponentExpansion<'_>,
        work: &mut RenderWork,
        specs: &mut Vec<Value>,
        depth: usize,
        preview: bool,
        executor: &Session,
    ) -> Result<Vec<OwnedNode>, BridgeError> {
        let original_specs = specs.clone();
        for _ in 0..64 {
            *specs = original_specs.clone();
            let mut pending = Vec::new();
            let output = self.plan_owned_components(
                nodes.clone(),
                root_scope,
                parent_scope,
                path,
                templates,
                mode,
                work,
                specs,
                depth,
                &mut pending,
            )?;
            if component_scope_ids(specs).len() != specs.len() {
                return Err(BridgeError::new(
                    BridgeErrorCode::Render,
                    "duplicate keyed component identity",
                ));
            }
            if pending.is_empty() {
                return Ok(output);
            }
            executor.evaluate_view_frontier(work, pending, templates, preview)?;
        }
        Err(BridgeError::new(
            BridgeErrorCode::Render,
            "View document frontier exceeded maximum depth",
        ))
    }

}
