impl Session {
    #[allow(clippy::too_many_arguments)]
    fn plan_owned_components(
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
        pending: &mut Vec<PendingViewRender>,
    ) -> Result<Vec<OwnedNode>, BridgeError> {
        if depth > 32 {
            return Err(BridgeError::new(
                BridgeErrorCode::Render,
                "component expansion exceeded maximum depth",
            ));
        }
        let mut output = Vec::new();
        for (index, mut owned) in nodes.into_iter().enumerate() {
            let path = node_path(&owned.node, path, index);
            let target = match &owned.node {
                WxmlNode::Element { tag, .. } => self
                    .manifest
                    .components
                    .iter()
                    .find(|entry| entry.owner == template_owner_config(&owned.template))
                    .and_then(|entry| entry.using_components.get(tag))
                    .or_else(|| {
                        self.manifest
                            .components
                            .iter()
                            .find(|entry| entry.owner == "app.json")
                            .and_then(|entry| entry.using_components.get(tag))
                    }),
                _ => None,
            };
            if let Some(target) =
                target.filter(|target| find_component_template(target, templates).is_none())
            {
                let code = if target.starts_with("plugin://") || target.starts_with("npm:") {
                    BridgeErrorCode::UnsupportedCapability
                } else {
                    BridgeErrorCode::ModuleLoad
                };
                return Err(BridgeError::new(
                    code,
                    format!("component target {target} has no available portable template"),
                ));
            }
            if let Some((template, _source)) =
                target.and_then(|target| find_component_template(target, templates))
            {
                let module = match mode {
                    ComponentExpansion::Managed { .. } => Some(
                        self.component_module(&template)
                            .filter(|id| self.loaded_modules.contains_key(id))
                            .ok_or_else(|| {
                                BridgeError::new(
                                    BridgeErrorCode::ModuleLoad,
                                    format!("component {template} has no loaded entry module"),
                                )
                            })?,
                    ),
                    ComponentExpansion::Declarative => None,
                };
                {
                    let site = match &owned.node {
                        WxmlNode::Element {
                            source_site: Some(site),
                            ..
                        } => site.as_str(),
                        _ => &path,
                    };
                    let parent = parent_scope.unwrap_or("");
                    let identity = module.as_deref().unwrap_or(&template);
                    let scope = format!(
                        "{root_scope}/component:{}:{}{}:{}{}:{}",
                        parent.len(),
                        parent,
                        site.len(),
                        site,
                        identity.len(),
                        identity
                    );
                    let properties = match &owned.node {
                        WxmlNode::Element {
                            attrs,
                            bound_values,
                            ..
                        } => component_properties(attrs, bound_values),
                        _ => unreachable!(),
                    };
                    let mut selection = selection_node(&owned.node).ok_or_else(|| {
                        BridgeError::new(
                            BridgeErrorCode::Render,
                            "virtual WXML block cannot be a custom component host",
                        )
                    })?;
                    selection["ancestors"] = json!(owned.selection_ancestors);
                    selection["order"] = json!(specs.len());
                    specs.push(
                        json!({"scopeId":scope,"moduleId":module,"parentScopeId":parent_scope,
                        "ownerScopeId":owned.owner,"properties":properties,"selection":selection}),
                    );
                    owned.component_scope = Some(scope.clone());
                    owned.component_document = Some(template.clone());
                    let data = match mode {
                        ComponentExpansion::Managed {
                            snapshots,
                            prepared_bindings,
                        } => {
                            // A parent binding update may hide or replace an
                            // entire subtree. Settle it in the next batched
                            // prepare before discovering descendants from a
                            // stale snapshot, otherwise recovery can recreate
                            // a disposed child for one transient frontier.
                            if prepared_bindings.get(&scope) == Some(&properties) {
                                snapshots.get(&scope).map(|snapshot| {
                                    snapshot.get("data").cloned().unwrap_or_else(|| json!({}))
                                })
                            } else {
                                None
                            }
                        }
                        ComponentExpansion::Declarative => match &owned.node {
                            WxmlNode::Element {
                                attrs,
                                bound_values,
                                ..
                            } => Some(component_scope_data(attrs, bound_values)),
                            _ => unreachable!(),
                        },
                    };
                    if let Some(data) = data {
                        if let Some(existing) = work.input_snapshot(&scope) {
                            let mut snapshot = (*existing).clone();
                            snapshot.forwarded_inputs.clear();
                            let parent = owned.owner.as_deref().unwrap_or(root_scope);
                            if let Some(parent_snapshot) = work.input_snapshot(parent) {
                                let site = match &owned.node {
                                    WxmlNode::Element {
                                        source_site: Some(site),
                                        ..
                                    } => site.as_str(),
                                    _ => "",
                                };
                                for source in work
                                    .attribute_sources(parent)
                                    .iter()
                                    .filter(|source| source.source_site == site)
                                {
                                    // Component properties normalize kebab names to camelCase.
                                    let mut property = String::new();
                                    let mut upper = false;
                                    for ch in source.attribute.chars() {
                                        if ch == '-' {
                                            upper = true;
                                        } else if upper {
                                            property.extend(ch.to_uppercase());
                                            upper = false;
                                        } else {
                                            property.push(ch);
                                        }
                                    }
                                    snapshot.forward(
                                        property,
                                        source.clone(),
                                        Arc::clone(&parent_snapshot),
                                    );
                                }
                            }
                            work.set_input_snapshot(&scope, Arc::new(snapshot));
                        }
                        let Some(evaluated) =
                            read_scope_template(work, &scope, &template, &data, pending)?
                        else {
                            owned.children.clear();
                            if !matches!(mode, ComponentExpansion::Declarative) {
                                output.push(owned);
                            }
                            continue;
                        };
                        let multiple = self
                            .manifest
                            .components
                            .iter()
                            .find(|entry| entry.owner == template_owner_config(&template))
                            .and_then(|entry| entry.multiple_slots)
                            .unwrap_or(false);
                        let projected = project_slots(
                            own_nodes(&evaluated.nodes, &template, Some(&scope)),
                            &owned.children,
                            multiple,
                        );
                        owned.children = self.plan_owned_components(
                            projected,
                            root_scope,
                            Some(&scope),
                            &path,
                            templates,
                            mode,
                            work,
                            specs,
                            depth + 1,
                            pending,
                        )?;
                    } else {
                        owned.children.clear();
                    }
                    if matches!(mode, ComponentExpansion::Declarative) {
                        output.extend(owned.children);
                    } else {
                        output.push(owned);
                    }
                    continue;
                }
            }
            owned.children = self.plan_owned_components(
                owned.children,
                root_scope,
                parent_scope,
                &path,
                templates,
                mode,
                work,
                specs,
                depth,
                pending,
            )?;
            output.push(owned);
        }
        Ok(output)
    }

    pub(super) fn prepare_page_components(&mut self, page: PageId) -> Result<(), BridgeError> {
        self.validate_view_resources(&self.render_blobs)?;
        self.ensure_view_execution_supported()
            .map_err(|error| error.bridge_error())?;
        if self.render_blobs.is_empty() || self.managed_module_ids().is_empty() {
            return Ok(());
        }
        let Some(entry) = self.app_service.pages().get(page) else {
            return Ok(());
        };
        let template = format!("template:{}.wxml", entry.path);
        let data = entry.data.clone();
        let templates = self.component_templates(&self.render_blobs)?;
        let Some(source) = templates.get(&template) else {
            return Ok(());
        };
        self.prepare_render_view_program(&Arc::clone(&self.render_blobs))?;
        let evaluated = self.evaluate_page_template(page, &template, source, &data, &templates)?;
        self.managed_component_tree(page, &evaluated, &template, &templates)?;
        Ok(())
    }

    pub(super) fn component_templates(
        &self,
        blobs: &BTreeMap<String, Vec<u8>>,
    ) -> Result<BTreeMap<String, WxmlAst>, BridgeError> {
        let mut templates = BTreeMap::new();
        for entry in &self.manifest.templates {
            let Some(bytes) = blobs.get(&entry.wxml_ast) else {
                continue;
            };
            let ast = decode_wxml(bytes)
                .map_err(|error| BridgeError::new(BridgeErrorCode::Render, error.to_string()))?;
            ensure_wxml_view_supported(
                &ast,
                &entry.id,
                self.template_view_execution_allowed(&entry.id),
            )?;
            templates.insert(entry.id.clone(), ast.clone());
            if let Some(path) = entry.id.strip_prefix("template:") {
                templates.insert(path.into(), ast);
            }
        }
        Ok(templates)
    }

    pub(super) fn defer_component_page_ready(&mut self, page: PageId, index: usize) -> bool {
        // External/native GPU and explicit developer Raster frames can be
        // prepared before the host actually presents them. Even pages without
        // components wait for the validated acknowledgement, not page.push.
        if self.browser_route_active()
            || self.skia_backend.renderer.page_render_mode()
                != container_render_skia::PageRenderMode::Raster
            || self.dev_raster_presentation_required()
        {
            self.component_pages
                .entry(page)
                .or_default()
                .pending_page_ready = Some(index);
            return true;
        }
        if let Some(graph) = self.component_pages.get_mut(&page) {
            if graph.instances.is_empty() {
                return false;
            }
            graph.pending_page_ready = Some(index);
            true
        } else {
            false
        }
    }

    pub(super) fn ready_page_components(&mut self) -> Result<(), BridgeError> {
        let Some(page) = self.app_service.pages().current().map(|page| page.id) else {
            return Ok(());
        };
        self.ensure_component_page_reusable(page)?;
        let Some(mut graph) = self.component_pages.get(&page).cloned() else {
            return Ok(());
        };
        if !graph.instances.is_empty() {
            let result = match self.component_batch(page, "ready", &graph.instances, &[]) {
                Ok(result) => result,
                Err(error) => return Err(self.invalidate_component_page(page, error, "ready")),
            };
            Self::merge_component_snapshots(&mut graph, result);
        }
        let pending = graph.pending_page_ready.take();
        self.component_pages.insert(page, graph);
        if let Some(index) = pending {
            self.call_engine(
                CallTarget::Global {
                    name: "__container_invoke_page_instance".into(),
                },
                vec![json!(page.0), json!(index), json!("onReady"), json!([])],
            )?;
        }
        Ok(())
    }

    pub(super) fn dispose_page_components(&mut self, page: PageId) -> Result<(), BridgeError> {
        self.cleanup_page_components(page, ViewScopeCleanup::AcknowledgedRelease)
    }

    /// Final session cleanup preserves AppService disposal acknowledgements.
    /// Only the already-poisoned View's cleanup changes to invalidation.
    pub(super) fn retire_page_components(&mut self, page: PageId) -> Result<(), BridgeError> {
        self.cleanup_page_components(page, ViewScopeCleanup::FinalSessionRetirement)
    }

    fn cleanup_page_components(
        &mut self,
        page: PageId,
        cleanup: ViewScopeCleanup,
    ) -> Result<(), BridgeError> {
        self.retire_native_component_owners(page, None);
        self.retire_owned_canvas_owners(page, None);
        let contacts = self.cancel_browser_contacts_for_page(page, "page-components-disposed");
        self.invalidate_browser_page(page);
        contacts?;
        if let Some(mut graph) = self.component_pages.get(&page).cloned() {
            let selection_index_active = graph.selection_index_active;
            let mut view_scopes = graph.render_work.scope_ids();
            view_scopes.insert(format!("page:{}", page.0));
            let result: Result<(), BridgeError> = (|| {
                let remove = graph.ordered_scopes(
                    graph
                        .instances
                        .iter()
                        .filter_map(|entry| entry.get("scopeId").and_then(Value::as_str))
                        .map(str::to_owned)
                        .chain(graph.snapshots.keys().cloned())
                        .chain(graph.scope_leases.iter().cloned()),
                )?;
                if !remove.is_empty() {
                    self.component_batch(page, "dispose", &[], &remove)?;
                    graph.render_work.release_scopes(&remove);
                    graph.release_scope_leases(&remove);
                    graph.snapshots.clear();
                    graph.component_inputs.clear();
                    graph.instances.clear();
                }
                if selection_index_active {
                    self.component_batch_with_selection(
                        page,
                        "publish",
                        &[],
                        &[],
                        Some(&[]),
                        Some(&[]),
                    )?;
                }
                // Includes the page root and declarative scopes, even when
                // there were no AppService component occurrences to dispose.
                self.cleanup_view_scopes(&view_scopes.into_iter().collect::<Vec<_>>(), cleanup)?;
                Ok(())
            })();
            if let Err(mut error) = result {
                error.message.push_str(
                    "; component page disposal returned no complete acknowledgement; managed component page invalidated; session restart required",
                );
                graph.reconciliation_failure = Some(error.clone());
                self.component_pages.insert(page, graph);
                return Err(error);
            }
            self.component_pages.remove(&page);
        } else {
            self.cleanup_view_scopes(&[format!("page:{}", page.0)], cleanup)?;
        }
        Ok(())
    }

    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    pub(super) fn invalidate_component_scope(&mut self, scope: &str) {
        let mut invalidated = false;
        for graph in self.component_pages.values_mut() {
            if graph.snapshots.contains_key(scope) {
                graph.snapshots_dirty.insert(scope.to_owned());
                invalidated = true;
            }
        }
        if invalidated {
            self.view.invalidate_template();
        }
    }
}
