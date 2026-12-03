impl ViewExecution {
    pub(crate) fn new(engine: EngineKind) -> Result<Self, ViewEngineError> {
        if engine == EngineKind::V8 && !cfg!(feature = "v8-native") {
            return Err(ViewEngineError::new(
                ViewEngineErrorCode::Unavailable,
                "V8 native View provider is unavailable in this build",
            ));
        }
        let provider_available = match engine {
            EngineKind::Quickjs => cfg!(feature = "quickjs-native"),
            EngineKind::V8 => cfg!(feature = "v8-native"),
        };
        Ok(Self {
            engine: None,
            modern_engine: None,
            pending_empty_legacy: false,
            #[cfg(test)]
            provider_factory: None,
            engine_kind: engine,
            provider_available,
            source_maps: Default::default(),
            module_digest: None,
            compiled_documents: BTreeMap::new(),
            scope_leases: BTreeSet::new(),
            poisoned: None,
            first_fault: None,
            operation_sequence: 0,
            created_at: Instant::now(),
            fault_authority_retired: false,
            verified_program: None,
            encoded_documents: None,
            registered_documents: [None, None],
            metrics: ViewExecutionMetrics::default(),
        })
    }

    pub(crate) fn is_available(&self) -> bool {
        self.provider_available
    }

    pub(crate) fn metrics(&self) -> ViewExecutionMetrics {
        self.metrics.clone()
    }

    pub(crate) fn first_fault(&self) -> Option<&ViewFirstFaultWitness> {
        self.first_fault.as_ref()
    }

    fn begin_measured_operation(&mut self) -> (u64, bool) {
        // Diagnostic sequence never wraps or changes an execution result.
        self.operation_sequence = self.operation_sequence.saturating_add(1);
        (self.operation_sequence, self.poisoned.is_none())
    }

    fn capture_first_fault(
        &mut self,
        was_healthy: bool,
        operation_sequence: u64,
        operation: impl FnOnce() -> ViewFaultOperationMetrics,
    ) {
        if !was_healthy || self.poisoned.is_none() || self.first_fault.is_some() {
            return;
        }
        let operation = operation();
        let stages = operation.provider_stages();
        let provider = ViewFaultProviderWitness {
            last_batch: stages.and_then(|stages| stages.last_batch.clone()),
            last_batch_breakdown: stages.and_then(|stages| stages.last_batch_breakdown.clone()),
        };
        self.first_fault = Some(ViewFirstFaultWitness {
            fault_sequence: 1,
            operation_sequence,
            monotonic_elapsed_ns: elapsed_ns(self.created_at),
            operation,
            provider,
        });
    }

    pub(crate) fn is_faulted(&self) -> bool {
        self.poisoned.is_some()
    }

    /// Final session retirement is invalidation, not a guest acknowledgement.
    /// A poisoned realm cannot execute another release batch. Consume its
    /// native owners exactly once, while retaining the original fault and
    /// first-fault witness for diagnostics on this old Session.
    pub(crate) fn retire_poisoned(&mut self) -> bool {
        if !self.is_faulted() {
            return false;
        }
        for mut engine in [self.engine.take(), self.modern_engine.take()]
            .into_iter()
            .flatten()
        {
            engine.dispose();
        }
        self.scope_leases.clear();
        self.compiled_documents.clear();
        self.verified_program = None;
        self.encoded_documents = None;
        self.registered_documents = [None, None];
        self.pending_empty_legacy = false;
        true
    }

    /// Preserve the original interruption as typed data. A subsequent attempt
    /// reports RequiresReset, but must not overwrite the first fault or stack.
    pub(crate) fn fault(&self) -> Option<ViewEngineError> {
        self.poisoned.as_ref().map(|error| {
            let mut mapped = error.clone();
            if let Some(stack) = &error.stack {
                mapped.stack = Some(self.source_maps.map_stack(stack, 3));
            }
            mapped
        })
    }

    pub(crate) fn take_unretired_fault(&mut self) -> bool {
        if self.poisoned.is_none() || self.fault_authority_retired {
            return false;
        }
        self.fault_authority_retired = true;
        true
    }

    #[cfg(test)]
    pub(crate) fn inject_fault_for_test(&mut self, error: ViewEngineError) {
        self.poisoned = Some(error);
        self.fault_authority_retired = false;
    }

    /// Verify every source again even for an unchanged program. Reusing the
    /// digest avoids resetting stateful per-occurrence module caches on each
    /// frame, while altered or missing content still fails before execution.
    pub(crate) fn prepare_modules(
        &mut self,
        manifest: &ContainerManifestV1,
        blobs: &BTreeMap<String, Vec<u8>>,
        budget: &ViewExecutionBudget,
    ) -> Result<(), BridgeError> {
        self.prepare_modules_measured(manifest, blobs, None, budget)
    }

    /// Only Session's accepted immutable resource lease may use this path.
    /// Cache identity includes the entire manifest value, not just its claimed
    /// integrity root. The first use still verifies all executable bytes.
    pub(crate) fn prepare_verified_modules(
        &mut self,
        manifest: &ContainerManifestV1,
        resources: &crate::RenderResources,
        budget: &ViewExecutionBudget,
    ) -> Result<(), BridgeError> {
        self.prepare_modules_measured(manifest, resources, Some(resources), budget)
    }

    fn prepare_modules_measured(
        &mut self,
        manifest: &ContainerManifestV1,
        blobs: &BTreeMap<String, Vec<u8>>,
        trusted: Option<&crate::RenderResources>,
        budget: &ViewExecutionBudget,
    ) -> Result<(), BridgeError> {
        let started = Instant::now();
        let (operation_sequence, was_healthy) = self.begin_measured_operation();
        let mut metrics = ViewPreparationMetrics::default();
        let result = (|| {
            // Even an exact immutable cache hit cannot revive an interrupted
            // heap, or bypass the caller's cancellation/outer deadline.
            self.ensure_healthy()?;
            remaining_budget(started, budget)?;
            if trusted.is_some_and(|resources| {
                self.verified_program.as_ref().is_some_and(|program| {
                    &program.manifest == manifest
                        && std::sync::Arc::ptr_eq(resources, &program.resources)
                })
            }) {
                remaining_budget(started, budget)?;
                metrics.cache_hit = true;
                return Ok(());
            }
            self.verified_program = None;
            self.encoded_documents = None;
            self.prepare_modules_inner(manifest, blobs, budget, started, &mut metrics)?;
            if let Some(resources) = trusted {
                self.verified_program = Some(VerifiedProgram {
                    manifest: manifest.clone(),
                    resources: std::sync::Arc::clone(resources),
                });
            }
            Ok(())
        })();
        metrics.elapsed_ns = elapsed_ns(started);
        metrics.succeeded = result.is_ok();
        // Failed validation can return before the provider boundary.
        metrics.validation_encoding_ns = metrics
            .elapsed_ns
            .saturating_sub(metrics.provider_ns)
            .saturating_sub(metrics.provider_initialization_ns);
        self.capture_first_fault(was_healthy, operation_sequence, || {
            ViewFaultOperationMetrics::Prepare(metrics.clone())
        });
        self.metrics.preparation = metrics;
        result
    }

    fn prepare_modules_inner(
        &mut self,
        manifest: &ContainerManifestV1,
        blobs: &BTreeMap<String, Vec<u8>>,
        budget: &ViewExecutionBudget,
        started: Instant,
        metrics: &mut ViewPreparationMetrics,
    ) -> Result<(), BridgeError> {
        self.ensure_healthy()?;
        validate_manifest(manifest)?;
        let modern_modules = modern_modules(manifest, blobs)?;
        let mut modules = Vec::with_capacity(manifest.view_scripts.len());
        for module in &manifest.view_scripts {
            let pointer = format!("sha256:{}", module.sha256);
            let bytes = crate::lookup_render_blob(blobs, &pointer)?;
            if container_ir::hex_digest(bytes) != module.sha256 {
                return Err(BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("view script {} SHA-256 mismatch", module.id),
                ));
            }
            let source = std::str::from_utf8(bytes).map_err(|error| {
                BridgeError::new(
                    BridgeErrorCode::Render,
                    format!("view script {} is not UTF-8: {error}", module.id),
                )
            })?;
            let mut dependencies = module.dependencies.clone();
            dependencies.sort();
            modules.push(ViewModuleSource {
                id: module.id.clone(),
                source: source.into(),
                dependencies,
                compilation: manifest
                    .view_compilation
                    .as_ref()
                    .map(|compiled| {
                        let declaration = compiled
                            .modules
                            .iter()
                            .find(|item| item.id == module.id)
                            .expect("validated compilation module mapping");
                        compiled_source(
                            blobs,
                            &declaration.executable_sha256,
                            &declaration.helper,
                            &compiled.abi,
                        )
                    })
                    .transpose()?,
            });
        }
        let mut compiled_documents = BTreeMap::new();
        if let Some(compiled) = &manifest.view_compilation {
            for document in &compiled.documents {
                let expressions = document
                    .expressions
                    .iter()
                    .map(|expression| {
                        Ok(ViewCompiledExpression {
                            source: expression.source.clone(),
                            shorthand: expression.shorthand,
                            compilation: compiled_source(
                                blobs,
                                &expression.executable_sha256,
                                &expression.helper,
                                &compiled.abi,
                            )?,
                        })
                    })
                    .collect::<Result<Vec<_>, BridgeError>>()?;
                compiled_documents.insert(document.document_id.clone(), expressions);
            }
        }
        modules.sort_by(|left, right| left.id.cmp(&right.id));
        let digest = program_digest(manifest)?;
        if self.module_digest.as_deref() == Some(digest.as_str()) {
            return Ok(());
        }
        let source_maps = crate::modern_source_map::ModernSourceMaps::load(manifest, blobs)
            .map_err(invalid_batch)?;
        if !self.is_available() {
            if !modules.is_empty()
                || !modern_modules.is_empty()
                || manifest.view_compilation.is_some()
            {
                return Err(view_error(&unavailable()));
            }
            self.module_digest = Some(digest);
            self.compiled_documents = compiled_documents;
            return Ok(());
        }
        self.registered_documents = [None, None];
        let mut registry_changed = false;
        let needs_legacy = !modules.is_empty()
            || manifest
                .templates
                .iter()
                .any(|template| !manifest.is_modern_document(&template.id));
        let defer_empty_legacy = needs_legacy
            && self.engine.is_none()
            && modules.is_empty()
            && manifest.view_compilation.is_none();
        let prepared = (|| {
            if needs_legacy && self.engine.is_none() && !defer_empty_legacy {
                let initialization_started = Instant::now();
                let engine = self.create_provider(false);
                metrics.provider_initialization_ns = metrics
                    .provider_initialization_ns
                    .saturating_add(elapsed_ns(initialization_started));
                self.engine = Some(engine?);
            }
            if let Some(engine) = self.engine.as_mut() {
                let remaining = remaining_budget(started, budget)?;
                let provider_started = Instant::now();
                let loaded = engine.load_modules(&modules, &remaining);
                collect_provider_timings(&mut metrics.provider_stages, engine.last_timings());
                metrics.provider_ns = metrics
                    .provider_ns
                    .saturating_add(elapsed_ns(provider_started));
                if let Err(error) = loaded {
                    self.record_interruption(&error);
                    return Err(self.mapped_error(&error));
                }
                registry_changed = true;
            }
            if !modern_modules.is_empty() {
                if self.modern_engine.is_none() {
                    let initialization_started = Instant::now();
                    let engine = self.create_provider(true);
                    metrics.provider_initialization_ns = metrics
                        .provider_initialization_ns
                        .saturating_add(elapsed_ns(initialization_started));
                    self.modern_engine = Some(engine?);
                }
                let remaining = remaining_budget(started, budget)?;
                let provider_started = Instant::now();
                let loaded = self
                    .modern_engine
                    .as_mut()
                    .expect("modern provider")
                    .load_modules(&modern_modules, &remaining);
                collect_provider_timings(
                    &mut metrics.provider_stages,
                    self.modern_engine
                        .as_ref()
                        .expect("modern provider")
                        .last_timings(),
                );
                metrics.provider_ns = metrics
                    .provider_ns
                    .saturating_add(elapsed_ns(provider_started));
                if let Err(error) = loaded {
                    self.record_interruption(&error);
                    return Err(self.mapped_error(&error));
                }
                registry_changed = true;
            } else if let Some(mut engine) = self.modern_engine.take() {
                engine.dispose();
                registry_changed = true;
            }
            remaining_budget(started, budget)?;
            Ok(())
        })();
        if let Err(error) = prepared {
            if registry_changed {
                self.poison_partial_operation(&error);
            }
            return Err(error);
        }
        self.pending_empty_legacy = defer_empty_legacy;
        self.source_maps = source_maps;
        self.module_digest = Some(digest);
        self.compiled_documents = compiled_documents;
        self.scope_leases.clear();
        Ok(())
    }

    fn create_provider(&mut self, modern: bool) -> Result<Box<dyn ViewEngine>, BridgeError> {
        #[cfg(test)]
        if let Some(factory) = self.provider_factory.as_mut() {
            return factory(self.engine_kind, modern);
        }
        native_provider(self.engine_kind, modern)
    }

    /// First use stays inside the frontier's existing clock and cancellation
    /// allowance. Verification/cache hits never prewarm a realm outside it.
    fn initialize_deferred_legacy(
        &mut self,
        started: Instant,
        budget: &ViewExecutionBudget,
        metrics: &mut ViewFrontierMetrics,
    ) -> Result<(), BridgeError> {
        if !self.pending_empty_legacy {
            return Ok(());
        }
        remaining_budget(started, budget)?;
        let provider_started = Instant::now();
        let initialized = (|| {
            if self.engine.is_none() {
                self.engine = Some(self.create_provider(false)?);
            }
            let remaining = remaining_budget(started, budget)?;
            let engine = self.engine.as_mut().expect("created legacy provider");
            let loaded = engine.load_modules(&[], &remaining);
            collect_provider_timings(&mut metrics.provider_stages, engine.last_timings());
            if let Err(error) = loaded {
                self.record_interruption(&error);
                return Err(self.mapped_error(&error));
            }
            remaining_budget(started, budget)?;
            self.pending_empty_legacy = false;
            self.registered_documents[0] = None;
            Ok(())
        })();
        metrics.provider_ns = metrics
            .provider_ns
            .saturating_add(elapsed_ns(provider_started));
        initialized
    }

    /// Validate and transport one complete render frontier. No AST is exposed
    /// until every task receipt, lexical origin and decoded IR is valid.
    pub(crate) fn render_documents(
        &mut self,
        manifest: &ContainerManifestV1,
        templates: &BTreeMap<String, WxmlAst>,
        tasks: &[ViewRenderTask],
        budget: &ViewExecutionBudget,
    ) -> Result<Vec<(String, WxmlAst)>, BridgeError> {
        self.render_documents_with_sources(manifest, templates, tasks, budget)
            .map(|results| {
                results
                    .into_iter()
                    .map(|(id, result)| (id, result.ast))
                    .collect()
            })
    }

    pub(crate) fn render_documents_with_sources(
        &mut self,
        manifest: &ContainerManifestV1,
        templates: &BTreeMap<String, WxmlAst>,
        tasks: &[ViewRenderTask],
        budget: &ViewExecutionBudget,
    ) -> Result<Vec<(String, container_ir::EvaluatedWxml)>, BridgeError> {
        let started = Instant::now();
        let (operation_sequence, was_healthy) = self.begin_measured_operation();
        let mut metrics = ViewFrontierMetrics::default();
        let result =
            self.render_documents_inner(manifest, templates, tasks, budget, started, &mut metrics);
        metrics.elapsed_ns = elapsed_ns(started);
        metrics.succeeded = result.is_ok();
        if metrics.document_validation_encoding_ns == 0 {
            metrics.document_validation_encoding_ns = metrics
                .elapsed_ns
                .saturating_sub(metrics.provider_ns)
                .saturating_sub(metrics.receipt_validation_ns);
        }
        self.capture_first_fault(was_healthy, operation_sequence, || {
            ViewFaultOperationMetrics::Render(metrics.clone())
        });
        self.metrics.frontier = metrics;
        result
    }

    fn render_documents_inner(
        &mut self,
        manifest: &ContainerManifestV1,
        templates: &BTreeMap<String, WxmlAst>,
        tasks: &[ViewRenderTask],
        budget: &ViewExecutionBudget,
        started: Instant,
        metrics: &mut ViewFrontierMetrics,
    ) -> Result<Vec<(String, container_ir::EvaluatedWxml)>, BridgeError> {
        self.ensure_healthy()?;
        if !self.is_available() {
            return Err(view_error(&unavailable()));
        }
        let trusted = self
            .verified_program
            .as_ref()
            .is_some_and(|program| &program.manifest == manifest);
        if !trusted {
            validate_manifest(manifest)?;
            let expected_digest = program_digest(manifest)?;
            if self.module_digest.as_deref() != Some(expected_digest.as_str()) {
                return Err(view_error(&ViewEngineError::new(
                    ViewEngineErrorCode::Module,
                    "the current View module program must be prepared before rendering",
                )));
            }
        }

        let (programs, document_ids) = if let Some(encoded) = self
            .encoded_documents
            .as_ref()
            .filter(|encoded| trusted && &encoded.templates == templates)
        {
            metrics.document_cache_hit = true;
            (encoded.programs.clone(), encoded.document_ids.clone())
        } else {
            let mut documents = Vec::with_capacity(manifest.templates.len());
            let mut document_ids = BTreeSet::new();
            for template in &manifest.templates {
                let document_id = canonical_document(&template.id)?;
                if !document_ids.insert(document_id.to_owned()) {
                    return Err(invalid_batch("duplicate canonical View document"));
                }
                let by_id = templates.get(&template.id);
                let by_path = templates.get(document_id);
                if by_id
                    .zip(by_path)
                    .is_some_and(|(left, right)| left != right)
                {
                    return Err(invalid_batch(format!(
                        "View document aliases disagree for {document_id}"
                    )));
                }
                let ast = by_id.or(by_path).ok_or_else(|| {
                    invalid_batch(format!("View document {document_id} was not supplied"))
                })?;
                validate_wxml(ast).map_err(|error| {
                    invalid_batch(format!("View document {document_id} is invalid: {error}"))
                })?;
                documents.push(ViewRenderDocument {
                    document_id: document_id.into(),
                    ast: serde_json::to_value(ast).map_err(|error| {
                        invalid_batch(format!(
                            "cannot encode View document {document_id}: {error}"
                        ))
                    })?,
                    bindings: modern_bindings(manifest, document_id)
                        .unwrap_or_else(|| template.wxs_modules.clone()),
                    compilation: self.compiled_documents.get(document_id).cloned(),
                });
            }
            // Caller maps may contain both template:<path> and <path> aliases.
            // Extra undeclared documents cannot become a second lexical registry.
            for supplied in templates.keys() {
                let document_id = canonical_document(supplied)?;
                if !document_ids.contains(document_id) {
                    return Err(invalid_batch(format!(
                        "View document {document_id} is not declared in the manifest"
                    )));
                }
            }
            validate_document_profiles(manifest, templates)?;
            let mut grouped: [Vec<ViewRenderDocument>; 2] = [Vec::new(), Vec::new()];
            for document in documents {
                let profile = usize::from(manifest.is_modern_document(&document.document_id));
                grouped[profile].push(document);
            }
            let programs = grouped.map(|documents| {
                (!documents.is_empty())
                    .then(|| std::sync::Arc::new(ViewDocumentProgram::new(documents)))
            });
            if trusted {
                self.encoded_documents = Some(EncodedDocuments {
                    templates: templates.clone(),
                    programs: programs.clone(),
                    document_ids: document_ids.clone(),
                });
            }
            (programs, document_ids)
        };
        let mut task_ids = BTreeSet::new();
        for task in tasks {
            if task.task_id.is_empty()
                || task.scope_id.is_empty()
                || !task.data.is_object()
                || !task_ids.insert(task.task_id.clone())
                || !document_ids.contains(&task.document_id)
            {
                return Err(invalid_batch(
                    "invalid View task, duplicate task id or undeclared document",
                ));
            }
        }
        metrics.document_validation_encoding_ns = elapsed_ns(started);
        self.scope_leases
            .extend(tasks.iter().map(|task| task.scope_id.clone()));
        let mut groups = Vec::new();
        // Every profile is fully registered before any stateful task executes.
        // These Arc leases originate only after full static/graph validation.
        // A matching claimed root without matching actual bytes cannot hit.
        for (profile, program) in programs.into_iter().enumerate() {
            let Some(program) = program else {
                continue;
            };
            let modern = profile == 1;
            let profile_tasks = tasks
                .iter()
                .filter(|task| manifest.is_modern_document(&task.document_id) == modern)
                .cloned()
                .collect::<Vec<_>>();
            if let Err(error) = remaining_budget(started, budget) {
                self.poison_partial_operation(&error);
                return Err(error);
            }
            if !modern {
                if let Err(error) = self.initialize_deferred_legacy(started, budget, metrics) {
                    self.poison_partial_operation(&error);
                    return Err(error);
                }
            }
            let cached = self.registered_documents[profile]
                .as_ref()
                .filter(|registered| {
                    std::sync::Arc::ptr_eq(&registered.program, &program)
                        || registered.program == program
                });
            let handle = if let Some(registered) = cached {
                metrics.registration_cache_hits += 1;
                registered.handle.clone()
            } else {
                let remaining = match remaining_budget(started, budget) {
                    Ok(remaining) => remaining,
                    Err(error) => {
                        self.poison_partial_operation(&error);
                        return Err(error);
                    }
                };
                let provider = if modern {
                    self.modern_engine.as_mut()
                } else {
                    self.engine.as_mut()
                }
                .ok_or_else(|| view_error(&unavailable()))?;
                let provider_started = Instant::now();
                let registered = provider.register_documents(&program, &remaining);
                collect_provider_timings(&mut metrics.provider_stages, provider.last_timings());
                metrics.provider_ns = metrics
                    .provider_ns
                    .saturating_add(elapsed_ns(provider_started));
                let handle = match registered {
                    Ok(handle) => handle,
                    Err(error) => {
                        if !error.is_document_program_rejection() {
                            self.poisoned = Some(error.clone());
                        }
                        return Err(self.mapped_error(&error));
                    }
                };
                metrics.document_registrations += 1;
                self.registered_documents[profile] = Some(RegisteredDocuments {
                    program,
                    handle: handle.clone(),
                });
                handle
            };
            groups.push((modern, handle, profile_tasks));
        }
        // A startup frontier may intentionally contain no tasks. Cancellation
        // after the final registration still invalidates that incomplete turn.
        if let Err(error) = remaining_budget(started, budget) {
            self.poison_partial_operation(&error);
            return Err(error);
        }
        let mut by_id = BTreeMap::new();
        for (modern, handle, profile_tasks) in &groups {
            if profile_tasks.is_empty() {
                continue;
            }
            let remaining = match remaining_budget(started, budget) {
                Ok(remaining) => remaining,
                Err(error) => {
                    self.poisoned = Some(ViewEngineError::new(
                        if error.code == BridgeErrorCode::Cancelled {
                            ViewEngineErrorCode::Cancelled
                        } else {
                            ViewEngineErrorCode::Timeout
                        },
                        error.message.clone(),
                    ));
                    return Err(error);
                }
            };
            let provider = if *modern {
                self.modern_engine.as_mut()
            } else {
                self.engine.as_mut()
            }
            .expect("validated profile provider");
            let provider_started = Instant::now();
            let rendered = provider.render_registered_batch(handle, profile_tasks, &remaining);
            collect_provider_timings(&mut metrics.provider_stages, provider.last_timings());
            metrics.provider_ns = metrics
                .provider_ns
                .saturating_add(elapsed_ns(provider_started));
            match rendered {
                Ok(results) => {
                    if results.len() != profile_tasks.len()
                        || results
                            .iter()
                            .zip(profile_tasks)
                            .any(|(result, task)| result.task_id != task.task_id)
                    {
                        let error = invalid_view_receipt(
                            "View profile receipt does not match submitted tasks",
                        );
                        self.poisoned = Some(error.clone());
                        return Err(self.mapped_error(&error));
                    }
                    for result in results {
                        if by_id.insert(result.task_id.clone(), result).is_some() {
                            return Err(invalid_batch("duplicate profile receipt"));
                        }
                    }
                }
                Err(error) => {
                    self.record_interruption(&error);
                    return Err(self.mapped_error(&error));
                }
            }
        }
        let results = tasks
            .iter()
            .filter_map(|task| by_id.remove(&task.task_id))
            .collect::<Vec<_>>();
        let receipt_started = Instant::now();
        let decoded = (|| {
            if results.len() != tasks.len() {
                return Err(invalid_view_receipt("View render receipt count mismatch"));
            }
            let mut received = BTreeSet::new();
            let mut decoded = Vec::with_capacity(results.len());
            for (result, task) in results.into_iter().zip(tasks) {
                if result.task_id != task.task_id || !received.insert(result.task_id.clone()) {
                    return Err(invalid_view_receipt(
                        "View render receipts do not exactly match submitted task order",
                    ));
                }
                validate_view_render_provenance(&result.ast, &document_ids)?;
                let ast: WxmlAst = serde_json::from_value(result.ast).map_err(|error| {
                    invalid_view_receipt(format!(
                        "View task {} returned an invalid WXML AST: {error}",
                        task.task_id
                    ))
                })?;
                validate_wxml(&ast).map_err(|error| {
                    invalid_view_receipt(format!(
                        "View task {} returned an invalid WXML AST: {error}",
                        task.task_id
                    ))
                })?;
                let attribute_sources: Vec<container_ir::WxmlAttributeSource> =
                    serde_json::from_value(serde_json::Value::Array(result.attribute_sources))
                        .map_err(|error| {
                            invalid_view_receipt(format!(
                                "View task {} returned invalid attribute provenance: {error}",
                                task.task_id
                            ))
                        })?;
                validate_attribute_sources(&ast, &attribute_sources)?;
                decoded.push((
                    result.task_id,
                    container_ir::EvaluatedWxml {
                        ast,
                        attribute_sources,
                    },
                ));
            }
            Ok(decoded)
        })();
        metrics.receipt_validation_ns = elapsed_ns(receipt_started);
        match decoded {
            Ok(decoded) => {
                // Result decoding and final acceptance share the same deadline.
                if let Err(error) = remaining_budget(started, budget) {
                    self.poison_partial_operation(&error);
                    return Err(error);
                }
                Ok(decoded)
            }
            Err(error) => {
                // The native turn may already have mutated state. A malformed
                // or incomplete acknowledgement cannot establish a checkpoint.
                self.poisoned = Some(error.clone());
                Err(self.mapped_error(&error))
            }
        }
    }

    /// Native release is one validated batch. Ownership changes only after a
    /// complete acknowledgement; failed cleanup poisons further rendering.
    pub(crate) fn release_scopes(
        &mut self,
        scopes: &[String],
        budget: &ViewExecutionBudget,
    ) -> Result<(), BridgeError> {
        let started = Instant::now();
        let (operation_sequence, was_healthy) = self.begin_measured_operation();
        let mut metrics = ViewScopeReleaseMetrics::default();
        let result = self.release_scopes_inner(scopes, budget, started, &mut metrics);
        metrics.elapsed_ns = elapsed_ns(started);
        metrics.succeeded = result.is_ok();
        self.capture_first_fault(was_healthy, operation_sequence, || {
            ViewFaultOperationMetrics::Release(metrics.clone())
        });
        self.metrics.scope_release = metrics;
        result
    }

    fn release_scopes_inner(
        &mut self,
        scopes: &[String],
        budget: &ViewExecutionBudget,
        started: Instant,
        metrics: &mut ViewScopeReleaseMetrics,
    ) -> Result<(), BridgeError> {
        self.ensure_healthy()?;
        let mut requested = BTreeSet::new();
        if scopes
            .iter()
            .any(|scope| scope.is_empty() || !requested.insert(scope.clone()))
        {
            return Err(invalid_batch("invalid or duplicate View release scope"));
        }
        if scopes.is_empty() {
            return Ok(());
        }
        let mut cleanup_started = false;
        let released = (|| {
            for modern in [false, true] {
                let engine = if modern {
                    self.modern_engine.as_mut()
                } else {
                    self.engine.as_mut()
                };
                if let Some(engine) = engine {
                    let remaining = remaining_budget(started, budget)?;
                    cleanup_started = true;
                    let provider_started = Instant::now();
                    let released = engine.release_scopes(scopes, &remaining);
                    collect_provider_timings(&mut metrics.provider_stages, engine.last_timings());
                    metrics.provider_ns = metrics
                        .provider_ns
                        .saturating_add(elapsed_ns(provider_started));
                    if let Err(error) = released {
                        self.poisoned = Some(error.clone());
                        return Err(self.mapped_error(&error));
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = released {
            if cleanup_started {
                self.poison_partial_operation(&error);
            }
            return Err(error);
        }
        for scope in scopes {
            self.scope_leases.remove(scope);
        }
        Ok(())
    }

    pub(crate) fn ensure_healthy(&self) -> Result<(), BridgeError> {
        if let Some(error) = &self.poisoned {
            let mut reset = ViewEngineError::new(
                ViewEngineErrorCode::RequiresReset,
                format!(
                    "View execution requires session restart after {}: {}",
                    error.code.as_str(),
                    error.message
                ),
            );
            reset.stack.clone_from(&error.stack);
            return Err(self.mapped_error(&reset));
        }
        Ok(())
    }

    fn poison_partial_operation(&mut self, error: &BridgeError) {
        if self.poisoned.is_none() {
            self.poisoned = Some(ViewEngineError::new(
                ViewEngineErrorCode::RequiresReset,
                format!("partial View operation: {error}"),
            ));
        }
    }

    fn mapped_error(&self, error: &ViewEngineError) -> BridgeError {
        let mut mapped = error.clone();
        if let Some(stack) = &error.stack {
            let offset = match self.engine_kind {
                EngineKind::Quickjs => 3,
                EngineKind::V8 => 3,
            };
            mapped.stack = Some(self.source_maps.map_stack(stack, offset));
        }
        view_error(&mapped)
    }

    fn record_interruption(&mut self, error: &ViewEngineError) {
        if matches!(
            error.code,
            ViewEngineErrorCode::Timeout
                | ViewEngineErrorCode::Cancelled
                | ViewEngineErrorCode::RequiresReset
                | ViewEngineErrorCode::Unavailable
                // Native adapters use InvalidBatch for malformed receipts as
                // well as input validation. Once the native boundary has been
                // crossed we cannot prove that no user code ran.
                | ViewEngineErrorCode::InvalidBatch
        ) {
            self.poisoned = Some(error.clone());
        }
    }
}

