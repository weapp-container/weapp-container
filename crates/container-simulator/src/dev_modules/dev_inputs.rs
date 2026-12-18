impl DevSupervisor {
    pub fn spawn(mut config: DevConfig) -> Result<(Self, DevEvent), DevError> {
        if config.pack_consumer == DevPackConsumer::BrowserWorker
            && config.engine != EngineKind::Quickjs
        {
            return Err(DevError::BrowserEngineUnavailable);
        }
        if let Some(input) = &config.browser_runtime {
            if config.pack_consumer != DevPackConsumer::BrowserWorker {
                return Err(DevError::BrowserRuntime(
                    "static browser runtime requires BrowserWorker consumer".into(),
                ));
            }
            input.validate().map_err(DevError::BrowserRuntime)?;
        }
        if config.managed_browser_sources
            && (config.pack_consumer != DevPackConsumer::BrowserWorker
                || config.browser_runtime.is_none()
                || config.wv_bin != Path::new("wv"))
        {
            return Err(DevError::BrowserRuntime("managed sources require BrowserWorker, independent runtime pins and the fixed vendor compiler".into()));
        }
        if config.managed_browser_stages && !config.managed_browser_sources {
            return Err(DevError::BrowserRuntime(
                "consuming browser stages require the actual managed source pipeline".into(),
            ));
        }
        // `DevConfig` exposes the selected engine for surface diagnostics,
        // while `SimulatorConfig` carries the runtime startup options. Keep
        // the two public configuration views consistent for embedders that
        // construct `DevConfig` directly instead of going through the CLI.
        config.simulator.engine = config.engine;
        // Command::current_dir changes how relative executable paths are
        // resolved. Normalize explicit tool paths against the caller's cwd
        // first, while retaining bare `wv`/`node` so PATH discovery keeps
        // working and the pinned vendor `wv` lookup remains available.
        if config.wv_bin == Path::new("wv") {
            if let Some(toolchain) = &config.toolchain {
                config.wv_bin = toolchain.compiler.clone();
            }
        }
        let launch_dir = std::env::current_dir()?;
        if config.wv_bin != Path::new("wv") && !config.wv_bin.is_absolute() {
            config.wv_bin = launch_dir.join(&config.wv_bin);
        }
        if config.node_bin != Path::new("node") && !config.node_bin.is_absolute() {
            config.node_bin = launch_dir.join(&config.node_bin);
        }
        let project = fs::canonicalize(&config.project)
            .map_err(|_| DevError::InvalidProject(config.project.clone()))?;
        if !project.is_dir() {
            return Err(DevError::InvalidProject(project));
        }
        config.project = project.clone();
        let executable = std::env::current_exe().ok();
        let workspace_root = if let Some(toolchain) = &config.toolchain {
            toolchain.root().to_path_buf()
        } else {
            resolve_workspace_root(
                config.workspace_root.as_deref(),
                &launch_dir,
                executable.as_deref(),
                &project,
            )
            .ok_or(DevError::PackerNotFound)?
        };
        if config.managed_browser_sources {
            let pin = managed_source::fixed_compiler(&workspace_root)?;
            if config
                .compiler_commit
                .as_ref()
                .filter(|claim| !claim.trim().is_empty())
                .is_some_and(|claim| claim != &pin)
            {
                return Err(DevError::BrowserRuntime(
                    "managed compiler claim differs from fixed submodule".into(),
                ));
            }
            config.compiler_commit = Some(pin);
            if project.join("container.config.json").try_exists()? {
                return Err(DevError::BrowserRuntime(
                    "managed source profile does not yet admit modern View inputs".into(),
                ));
            }
        }
        let compiler_commit = config
            .compiler_commit
            .clone()
            .filter(|value| !value.trim().is_empty());
        let output_root = if config.output_dir.is_absolute() {
            config.output_dir.clone()
        } else {
            std::env::current_dir()?.join(&config.output_dir)
        };
        // The adapter uses the pinned compiler's public API and freezes each
        // successful END before publishing its receipt. Filesystem quietness
        // is never evidence that a mutable dist tree is a complete build.
        let project_output = resolve_watch_output(&project);
        if paths_overlap(&project_output, &output_root) {
            return Err(DevError::InvalidOutputDir(output_root));
        }
        if let Some(input) = &config.browser_runtime {
            input
                .validate_locations(&project, &lexical_normalize(&output_root))
                .map_err(DevError::BrowserRuntime)?;
        }
        fs::create_dir_all(&output_root)?;
        let (receipt_session, run_root) = allocate_run_namespace(&output_root)?;
        let mut preparation_root = PreparationOwner::new(allocate_preparation_namespace(&project)?);
        // The public compiler adapter receives its own mutable output tree.
        // Neither another supervisor's output nor the project's ordinary
        // DevTools dist directory is owned by this invocation.
        let build_output = preparation_root.path.join(".build-output");
        fs::create_dir(&build_output)?;
        // Runtime input and compiler receipts both need a new identity across
        // process restarts, even when the same project/out-dir is reused.
        config.simulator.session_id =
            format!("{}-dev-{receipt_session}", config.simulator.session_id);
        let receipt_root = preparation_root.path.join(".compiler");
        fs::create_dir_all(receipt_root.join("receipts"))?;
        fs::create_dir_all(receipt_root.join("snapshots"))?;
        // Tooling reads this ownership record instead of inferring that raw
        // compiler bytes share the publication directory. No input-tree
        // symlink or copy is created for disposable preparation artifacts.
        fs::write(
            run_root.join("dev-session.json"),
            serde_json::to_vec(&serde_json::json!({
                "schemaVersion": 1,
                "sessionId": receipt_session,
                "ownerPid": std::process::id(),
                "publicationRoot": fs::canonicalize(&run_root)?,
                "preparationRoot": preparation_root.path,
                "compilerOutput": fs::canonicalize(&build_output)?,
            }))
            .map_err(io::Error::other)?,
        )?;
        // Allocate the metadata-only owner before spawning the watcher. Its
        // first poll creates the input/tools/job namespace, so a later watcher
        // spawn failure cannot discard any live artifact recovery owner.
        let browser_runtime = config
            .browser_runtime
            .take()
            .map(|input| {
                let root = fs::canonicalize(&run_root)
                    .map_err(|e| e.to_string())?
                    .join("browser-artifacts");
                if config.managed_browser_stages {
                    BrowserRuntimePreparationOwner::new_with_stages(
                        input,
                        config.node_bin.clone(),
                        config.pack_timeout,
                        root,
                    )
                } else if config.managed_browser_sources {
                    BrowserRuntimePreparationOwner::new_with_sources(
                        input,
                        config.node_bin.clone(),
                        config.pack_timeout,
                        root,
                        true,
                    )
                } else {
                    BrowserRuntimePreparationOwner::new(
                        input,
                        config.node_bin.clone(),
                        config.pack_timeout,
                        root,
                    )
                }
            })
            .transpose()
            .map_err(DevError::BrowserRuntime)?;
        let mut child_command = watch_adapter_command(
            &config.node_bin,
            &config.wv_bin,
            &workspace_root,
            &project,
            &build_output,
            config.toolchain.as_ref(),
        );
        child_command
            .current_dir(&project)
            // The simulator owns its Web listener and does not need the
            // compiler's separate MCP/DevTools listener. The env boundary is
            // also understood by pinned CLI builds whose default command
            // does not forward the --no-mcp option.
            .env("WEAPP_VITE_MCP", "0")
            .env("WEAPP_CONTAINER_SIMULATOR_RECEIPT_DIR", &receipt_root)
            .env("WEAPP_CONTAINER_SIMULATOR_SESSION_ID", &receipt_session)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The owner establishes Unix process-group or Windows suspended
        // Job Object ownership before a compiler wrapper can start workers.
        let (build_output_tx, build_output_rx) = mpsc::channel();
        let mut output_readers = Vec::new();
        let (child, managed_source) = if config.managed_browser_sources {
            // No watcher can run until the full supervisor owns all startup
            // recovery state. The actual bound owner starts on its first turn.
            (
                None,
                Some(ManagedSourceBuild::new(child_command, build_output_tx)),
            )
        } else {
            let mut child = OwnedProcess::spawn(&mut child_command).inspect_err(|_| {
                let _ = fs::remove_dir_all(&receipt_root);
                remove_owned_directory(&build_output);
            })?;
            if let Some(stdout) = child.take_stdout() {
                output_readers.push(spawn_output_reader(stdout, build_output_tx.clone()));
            }
            if let Some(stderr) = child.take_stderr() {
                output_readers.push(spawn_output_reader(stderr, build_output_tx.clone()));
            }
            (Some(child), None)
        };

        preparation_root.preserve_on_drop = config.managed_browser_sources;
        let supervisor = Self {
            config,
            browser_runtime,
            child,
            managed_source,
            build_output_rx,
            output_readers,
            output_drained: false,
            watcher_exit_observed: false,
            last_compiler_poll: None,
            simulator: None,
            accepted_portable: None,
            portable_freshness: PortablePublicationFreshness::default(),
            revision: 0,
            last_build_identity: None,
            pending_snapshot: None,
            latest_raw_snapshot: None,
            raw_build_ready: false,
            modern_inputs: None,
            modern_input_error: None,
            modern_dependencies: BTreeSet::new(),
            modern_recovery_watch: false,
            raw_source_inputs: None,
            last_modern_poll: Instant::now(),
            pending_pack: None,
            deferred_browser_pack: None,
            workspace_root,
            run_root,
            preparation_root,
            build_output,
            compiler_commit,
            receipt_root,
            receipt_session,
            last_receipt_sequence: 0,
            receipt_required_reported: false,
            diagnostic_active: false,
            source_error_fingerprint: None,
            route_warning: None,
            stopped: false,
        };
        Ok((supervisor, DevEvent::BuildStarted))
    }

    pub fn simulator(&self) -> Option<&Simulator> {
        self.simulator.as_ref()
    }

    pub fn simulator_mut(&mut self) -> Option<&mut Simulator> {
        self.simulator.as_mut()
    }

    /// Latest pack-only publication. Its existence says nothing about a
    /// browser Worker, accepted pixels, input readiness, or GPU availability.
    pub fn portable_pack(&self) -> Option<&PortablePackReport> {
        self.accepted_portable.as_ref()
    }

    /// Latest verified static runtime. Application source publication and
    /// browser execution must independently succeed before using it in a site.
    pub fn browser_runtime(&self) -> Option<&BrowserRuntimePrepared> {
        self.browser_runtime
            .as_ref()
            .and_then(|owner| owner.report())
    }

    /// Borrow original verified runtime bytes. A live borrower deliberately
    /// makes try_shutdown return false; release it and retry on this owner.
    pub fn browser_runtime_resource(
        &mut self,
        path: &str,
    ) -> Result<Option<BrowserRuntimeResource>, DevError> {
        match self.browser_runtime.as_mut() {
            Some(owner) => owner.resource(path).map_err(DevError::BrowserRuntime),
            None => Ok(None),
        }
    }

    /// Observe receipts, source configuration and modern View dependencies
    /// without the ordinary watch debounce before offering/activating a site.
    /// A last valid pack remains readable/runnable while publication authority
    /// expires. This never creates, pauses or retires an AppService. Diagnostic
    /// events belong to the caller's existing source overlay/history pipeline.
    pub fn check_portable_publication(
        &mut self,
        report: &PortablePackReport,
    ) -> PortablePublicationCheck {
        let mut events = Vec::new();
        if !self.stopped && self.config.pack_consumer.is_external() {
            if self.managed_source.is_some() {
                match self.poll_managed_source() {
                    Ok(Some(event)) => events.push(event),
                    Err(error) => {
                        self.portable_freshness.invalidate();
                        self.diagnostic_active = true;
                        events.push(DevEvent::Diagnostic(DevDiagnostic::new(
                            self.revision,
                            "build",
                            "ERR_BROWSER_DEV_ARTIFACT",
                            error.to_string(),
                        )));
                    }
                    _ => {}
                }
            } else {
                if let Some(event) = self.poll_compiler_inputs(true) {
                    events.push(event);
                }
                if let Some(event) = self.observe_modern_inputs() {
                    events.push(event);
                }
            }
            // The compiler's BUILDING receipt can lag behind a valid raw edit.
            // Check the accepted source identities as well. Pending modern work
            // discovers its full closure before classifying new helpers as raw;
            // it already prevents publication and must remain packable without
            // a new upstream receipt.
            if self.raw_build_ready
                && self.pending_snapshot.is_none()
                && self.pending_pack.is_none()
                && self.source_error_fingerprint.is_none()
                && self.modern_input_error.is_none()
            {
                match self
                    .modern_watch_paths()
                    .and_then(|paths| self.raw_inputs_unchanged(&paths))
                {
                    Ok(true) => {}
                    result => {
                        self.supersede_pending();
                        self.raw_build_ready = false;
                        if let Err(error) = result {
                            self.diagnostic_active = true;
                            events.push(DevEvent::Diagnostic(DevDiagnostic::new(
                                self.revision,
                                "build",
                                "BUILD_FAILED",
                                error.to_string(),
                            )));
                        }
                    }
                }
            }
        }
        PortablePublicationCheck {
            authorized: self.portable_publication_matches(report),
            events,
        }
    }

    fn portable_publication_matches(&self, report: &PortablePackReport) -> bool {
        self.config.pack_consumer.is_external()
            && !self.stopped
            && !self.portable_freshness.exhausted
            && self.accepted_portable.as_ref() == Some(report)
            && report.publication_token == self.portable_freshness.token(self.last_receipt_sequence)
            && !self.diagnostic_active
            && self.source_error_fingerprint.is_none()
            && self.modern_input_error.is_none()
            && self.raw_build_ready
            && self.pending_snapshot.is_none()
            && self.pending_pack.is_none()
            && self.managed_source.as_ref().map_or_else(
                || {
                    fs::read_dir(self.receipt_root.join("receipts")).is_ok_and(|mut entries| {
                        !entries.any(|entry| {
                            entry.map_or(true, |entry| {
                                entry
                                    .path()
                                    .extension()
                                    .is_some_and(|extension| extension == "json")
                            })
                        })
                    })
                },
                |source| source.publication_current(self),
            )
    }

    /// Advance timers and frame invalidation independently from the compiler
    /// watcher. A failed build must leave the last valid app interactive.
    pub fn pump_runtime(&mut self, now_ns: u64) -> Result<Option<DevEvent>, DevError> {
        self.pump_runtime_with_render(now_ns, true)
    }

    /// FPS throttles automatic redraw only; host timers still advance on every tick.
    pub fn pump_runtime_with_render(
        &mut self,
        now_ns: u64,
        allow_render: bool,
    ) -> Result<Option<DevEvent>, DevError> {
        if self.stopped {
            return Ok(None);
        }
        let Some(simulator) = self.simulator.as_mut() else {
            return Ok(None);
        };
        let previous_browser_request = simulator
            .browser_render_request()
            .map(|request| request.revision.clone());
        let batch = simulator.pump_with_render(now_ns, allow_render)?;
        // DOM preparation is deferred to the browser owner and deliberately
        // emits no render.commit response. Its queued request is nevertheless
        // a presentation update that the supervisor must publish to surfaces.
        let browser_request_changed = simulator
            .browser_render_request()
            .map(|request| request.revision.as_str())
            != previous_browser_request.as_deref();
        if batch.messages.is_empty() && !browser_request_changed {
            return self.reconcile_deferred_browser_pack();
        }
        Ok(Some(DevEvent::RuntimeUpdated {
            revision: self.revision,
            batch,
            report: simulator.report("ready"),
        }))
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn engine(&self) -> EngineKind {
        self.config.engine
    }

    /// Logical viewport requested for the development session.  Desktop
    /// surfaces use this for their initial window size; subsequent resizes are
    /// owned by the native window event loop and do not mutate the runtime
    /// viewport.
    pub fn viewport_size(&self) -> (u32, u32) {
        (
            self.config.simulator.viewport.width.max(1.0) as u32,
            self.config.simulator.viewport.height.max(1.0) as u32,
        )
    }

    pub fn project(&self) -> &Path {
        &self.config.project
    }

    /// Commit development presentation values for future full pack reloads.
    pub fn set_presentation_config(&mut self, viewport: container_render_skia::Rect, scale: f64) {
        self.config.simulator.viewport = viewport;
        self.config.simulator.render_scale = scale;
    }

    /// Consume the warning generated when a valid pack no longer contains the
    /// configured or currently visible route.  The warning is consumed by a
    /// surface after the corresponding `PackReady` event so it is emitted
    /// after the successful reload has cleared stale build overlays.
    pub fn take_route_warning(&mut self) -> Option<DevDiagnostic> {
        self.route_warning.take()
    }

    /// Poll receipts, subprocesses and output without waiting for a build.
    /// Only the compiler adapter's immutable success snapshots are packable.
    pub fn poll(&mut self) -> Result<Option<DevEvent>, DevError> {
        if self.stopped {
            return Ok(None);
        }
        if let Some(event) = self.reconcile_deferred_browser_pack()? {
            return Ok(Some(event));
        }
        // Give the finite artifact lane one bounded process step before any
        // source-event early return. It never borrows the local AppService.
        if let Some(cause) = self
            .browser_runtime
            .as_mut()
            .and_then(|owner| owner.advance_stages())
        {
            return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                self.revision,
                "browser-stage",
                "ERR_BROWSER_DEV_ARTIFACT",
                cause,
            ))));
        }
        if let Some(update) = self.browser_runtime.as_mut().and_then(|owner| owner.poll()) {
            return Ok(Some(match update {
                PreparationUpdate::Prepared(report) => DevEvent::BrowserRuntimePrepared { report },
                PreparationUpdate::Failed(cause) => DevEvent::Diagnostic(DevDiagnostic::new(
                    self.revision,
                    "browser-runtime",
                    "ERR_BROWSER_DEV_ARTIFACT",
                    cause,
                )),
            }));
        }
        if self.managed_source.is_some() {
            return self.poll_managed_source();
        }
        let output_just_drained = self.poll_build_output();
        let status = self.child.as_mut().expect("legacy watcher").try_wait()?;
        let watcher_just_exited = status.is_some() && !self.watcher_exit_observed;
        self.watcher_exit_observed |= status.is_some();
        // Reader disconnection and process exit are separate boundaries: a
        // final receipt can arrive after observing exit but before EOF.
        if let Some(event) = self.poll_compiler_inputs(output_just_drained || watcher_just_exited) {
            return Ok(Some(event));
        }
        if let Some(event) = self.poll_modern_inputs() {
            return Ok(Some(event));
        }
        if let Some(event) = self.poll_pending_pack()? {
            return Ok(Some(event));
        }
        if self.source_error_fingerprint.is_none()
            && self.modern_input_error.is_none()
            && self.pending_pack.is_none()
        {
            if let Some(event) = self.start_pending_pack()? {
                return Ok(Some(event));
            }
        }
        if status.is_some() && self.last_receipt_sequence == 0 && !self.receipt_required_reported {
            self.receipt_required_reported = true;
            self.portable_freshness.invalidate();
            self.diagnostic_active = true;
            return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                self.revision,
                "build",
                "BUILD_RECEIPT_REQUIRED",
                "builder exited without a versioned build receipt",
            ))));
        }
        // Drain reader threads and final receipts before exposing watcher exit.
        // This also preserves the final success from a short-lived fake wv.
        if self.pending_pack.is_none()
            && self.deferred_browser_pack.is_none()
            && self.pending_snapshot.is_none()
            && self.output_drained
            && self
                .browser_runtime
                .as_ref()
                .is_none_or(|owner| owner.is_settled())
        {
            return Ok(status.map(DevEvent::Exited));
        }
        Ok(None)
    }

    fn poll_build_output(&mut self) -> bool {
        let was_drained = self.output_drained;
        // Bound terminal traffic per tick so a noisy compiler cannot starve
        // HTTP, input or the runtime pump. Logs carry no completion semantics.
        for _ in 0..256 {
            match self.build_output_rx.try_recv() {
                Ok(output) => {
                    if !output.line.trim().is_empty() {
                        eprintln!("wv: {}", output.line.trim());
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.output_drained = true;
                    break;
                }
            }
        }
        !was_drained && self.output_drained
    }

    fn poll_compiler_inputs(&mut self, force: bool) -> Option<DevEvent> {
        if !force
            && self
                .last_compiler_poll
                .is_some_and(|last| last.elapsed() < self.config.poll_interval)
        {
            return None;
        }
        self.last_compiler_poll = Some(Instant::now());
        let receipt_diagnostic = self.poll_receipts();
        if let Some((fingerprint, path, message)) = self.source_app_json_error() {
            self.supersede_pending();
            if self.source_error_fingerprint != Some(fingerprint) {
                self.source_error_fingerprint = Some(fingerprint);
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                let mut diagnostic =
                    DevDiagnostic::new(self.revision, "build", "BUILD_FAILED", message);
                diagnostic.file = Some(path.to_string_lossy().into_owned());
                return Some(DevEvent::Diagnostic(diagnostic));
            }
        } else {
            self.source_error_fingerprint = None;
        }
        if receipt_diagnostic.is_some() {
            return receipt_diagnostic;
        }
        // A custom builder must explicitly implement the receipt protocol.
        // A packable or quiet dist tree never substitutes for that handshake.
        // Inspecting legacy output belongs to the same compiler cadence.
        if self.last_receipt_sequence == 0
            && !self.receipt_required_reported
            && self.build_output.join("app.json").is_file()
        {
            self.receipt_required_reported = true;
            self.portable_freshness.invalidate();
            self.diagnostic_active = true;
            return Some(DevEvent::Diagnostic(DevDiagnostic::new(
                self.revision,
                "build",
                "BUILD_RECEIPT_REQUIRED",
                "builder has no versioned success receipt; custom --wv-bin must implement WEAPP_CONTAINER_SIMULATOR_RECEIPT_DIR / WEAPP_CONTAINER_SIMULATOR_SESSION_ID protocol 1.0",
            )));
        }
        None
    }

    fn supersede_pending(&mut self) {
        // Source observations revoke permission to publish a newly completed
        // browser site, not the lifetime of the previously running instance.
        self.portable_freshness.invalidate();
        self.pending_snapshot = None;
        if let Some(pending) = self.pending_pack.as_mut() {
            if !pending.obsolete {
                pending.obsolete = true;
                signal_owned_process(&mut pending.child);
            }
        }
    }

    fn modern_project_identity(&self) -> io::Result<Option<u64>> {
        // Once a project has enabled modern View, removing its config is also
        // an input change and must produce a candidate rather than leaving a
        // stale modern generation running indefinitely.
        let config = self.config.project.join("container.config.json");
        if !config.try_exists()? && self.modern_inputs.is_none() {
            return Ok(None);
        }
        let tracked = tracked_input_fingerprint(&self.modern_watch_paths()?)?;
        if self.modern_recovery_watch {
            // Failed resolution can leave unknown transitive imports or
            // missing extension candidates. Temporarily observe local source
            // changes, then narrow back to the successful compiler closure.
            let all = project_input_fingerprint(
                &self.config.project,
                &[
                    resolve_watch_output(&self.config.project),
                    self.run_root.clone(),
                ],
            )?;
            Ok(Some(combined_build_fingerprint(all, Some(tracked))))
        } else {
            Ok(Some(tracked))
        }
    }

    fn modern_watch_paths(&self) -> io::Result<BTreeSet<PathBuf>> {
        let mut paths = self.modern_dependencies.clone();
        paths.extend(modern_config_inputs(&self.config.project)?);
        if let Some(compilation) = self
            .simulator
            .as_ref()
            .and_then(|simulator| simulator.manifest().modern_view.as_ref())
        {
            for source in compilation.units.iter().flat_map(|unit| &unit.sources) {
                if !source.path.starts_with("npm:") {
                    if let Some(path) = safe_project_child(&self.config.project, &source.path) {
                        paths.insert(path);
                    }
                }
            }
        }
        Ok(paths)
    }

    fn raw_inputs_unchanged(&self, modern_paths: &BTreeSet<PathBuf>) -> io::Result<bool> {
        let Some(previous) = self.raw_source_inputs.as_ref() else {
            return Ok(false);
        };
        let current = project_input_identities(
            &self.config.project,
            &[
                resolve_watch_output(&self.config.project),
                self.run_root.clone(),
            ],
        )?;
        let shared_inputs = [
            "package.json",
            "pnpm-lock.yaml",
            "package-lock.json",
            "yarn.lock",
            "bun.lock",
            "bun.lockb",
        ];
        let is_raw = |path: &&PathBuf| {
            shared_inputs
                .iter()
                .any(|shared| path.as_path() == Path::new(shared))
                || !modern_paths.contains(&self.config.project.join(path))
        };
        Ok(previous
            .iter()
            .filter(|(path, _)| is_raw(path))
            .eq(current.iter().filter(|(path, _)| is_raw(path))))
    }

    fn queue_latest_raw(&mut self) {
        if self.raw_build_ready {
            // Compile a candidate to discover newly imported helpers. Its
            // complete dependency receipt must still prove that every local
            // source change belongs to modern View before publication.
            self.pending_snapshot = self.latest_raw_snapshot.clone().map(|mut snapshot| {
                snapshot.ready_at = Instant::now();
                snapshot
            });
        }
    }

    fn poll_modern_inputs(&mut self) -> Option<DevEvent> {
        if self.last_modern_poll.elapsed() < self.config.poll_interval {
            return None;
        }
        self.observe_modern_inputs()
    }

    fn observe_modern_inputs(&mut self) -> Option<DevEvent> {
        self.last_modern_poll = Instant::now();
        match self.modern_project_identity() {
            Ok(identity) => {
                let recovered = self.modern_input_error.take().is_some();
                if identity != self.modern_inputs || recovered {
                    self.modern_inputs = identity;
                    self.supersede_pending();
                    self.queue_latest_raw();
                }
                None
            }
            Err(error) => {
                self.supersede_pending();
                let message = error.to_string();
                if self.modern_input_error.as_ref() == Some(&message) {
                    return None;
                }
                self.modern_input_error = Some(message.clone());
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                Some(DevEvent::Diagnostic(DevDiagnostic::new(
                    self.revision,
                    "modern-view",
                    "BUILD_FAILED",
                    message,
                )))
            }
        }
    }
}
