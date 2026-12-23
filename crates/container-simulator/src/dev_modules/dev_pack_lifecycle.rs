impl DevSupervisor {
    fn poll_receipts(&mut self) -> Option<DevEvent> {
        let directory = self.receipt_root.join("receipts");
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                return Some(DevEvent::Diagnostic(DevDiagnostic::new(
                    self.revision,
                    "build",
                    "BUILD_RECEIPT_INVALID",
                    error.to_string(),
                )));
            }
        };
        let mut paths = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect::<Vec<_>>();
        paths.sort_by_key(|path| {
            path.file_stem()
                .and_then(|name| name.to_str())
                .and_then(|name| name.parse::<u64>().ok())
                .unwrap_or(0)
        });
        let mut diagnostic = None;
        for path in paths {
            let result = read_receipt(&path, &self.receipt_session);
            // Receipts are immutable, single-consumer messages. The compiler
            // owns a separate increasing counter and never rewrites them.
            let _ = fs::remove_file(&path);
            let receipt = match result {
                Ok(receipt) => receipt,
                Err(error) => {
                    self.supersede_pending();
                    self.raw_build_ready = false;
                    self.portable_freshness.invalidate();
                    self.diagnostic_active = true;
                    diagnostic = Some(DevEvent::Diagnostic(DevDiagnostic::new(
                        self.revision,
                        "build",
                        "BUILD_RECEIPT_INVALID",
                        error.to_string(),
                    )));
                    continue;
                }
            };
            if receipt.sequence <= self.last_receipt_sequence {
                continue;
            }
            self.last_receipt_sequence = receipt.sequence;
            self.supersede_pending();
            self.raw_build_ready = false;
            match receipt.kind {
                ReceiptKind::Building => {
                    self.raw_build_ready = false;
                }
                ReceiptKind::Error => {
                    self.raw_build_ready = false;
                    self.portable_freshness.invalidate();
                    self.diagnostic_active = true;
                    diagnostic = Some(DevEvent::Diagnostic(DevDiagnostic::new(
                        self.revision,
                        "build",
                        "BUILD_FAILED",
                        receipt
                            .message
                            .unwrap_or_else(|| "compiler build failed".to_owned()),
                    )));
                }
                ReceiptKind::Success => {
                    let snapshot = receipt
                        .snapshot
                        .as_deref()
                        .ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::InvalidData,
                                "success receipt has no snapshot",
                            )
                        })
                        .and_then(|snapshot| receipt_snapshot_path(&self.receipt_root, snapshot));
                    match snapshot {
                        Ok(path) => {
                            let snapshot = ReadySnapshot {
                                sequence: receipt.sequence,
                                path: path.clone(),
                                compiler_commit: self
                                    .compiler_commit
                                    .clone()
                                    .or(receipt.compiler_commit)
                                    .unwrap_or_else(|| "unknown".to_owned()),
                                ready_at: Instant::now(),
                                _owner: Arc::new(SnapshotOwner(path)),
                            };
                            self.raw_build_ready = true;
                            self.raw_source_inputs = project_input_identities(
                                &self.config.project,
                                &[
                                    resolve_watch_output(&self.config.project),
                                    self.run_root.clone(),
                                ],
                            )
                            .ok();
                            self.latest_raw_snapshot = Some(snapshot.clone());
                            self.pending_snapshot = Some(snapshot);
                        }
                        Err(error) => {
                            self.portable_freshness.invalidate();
                            self.diagnostic_active = true;
                            diagnostic = Some(DevEvent::Diagnostic(DevDiagnostic::new(
                                self.revision,
                                "build",
                                "BUILD_RECEIPT_INVALID",
                                error.to_string(),
                            )));
                        }
                    }
                }
            }
        }
        diagnostic
    }

    fn start_pending_pack(&mut self) -> Result<Option<DevEvent>, DevError> {
        if self.deferred_browser_pack.is_some() {
            return Ok(None);
        }
        if self
            .pending_snapshot
            .as_ref()
            .is_none_or(|snapshot| snapshot.ready_at.elapsed() < self.config.poll_interval)
        {
            return Ok(None);
        }
        // A cached observation cannot authorize a build. Refresh at the
        // handoff boundary, then recheck because a newer receipt can replace
        // or invalidate the debounced snapshot.
        if let Some(event) = self.poll_compiler_inputs(true) {
            return Ok(Some(event));
        }
        if self.source_error_fingerprint.is_some()
            || self
                .pending_snapshot
                .as_ref()
                .is_none_or(|snapshot| snapshot.ready_at.elapsed() < self.config.poll_interval)
        {
            return Ok(None);
        }
        let snapshot = self.pending_snapshot.take().expect("pending snapshot");
        let raw_fingerprint = match tree_fingerprint(&snapshot.path) {
            Ok(value) if value != 0 => value,
            result => {
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                    self.revision,
                    "build",
                    "BUILD_RECEIPT_INVALID",
                    result.err().map_or_else(
                        || "empty compiler snapshot".to_owned(),
                        |error| error.to_string(),
                    ),
                ))));
            }
        };
        let modern_inputs = match self.modern_project_identity() {
            Ok(identity) => identity,
            Err(error) => {
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                self.modern_input_error = Some(error.to_string());
                return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                    self.revision,
                    "modern-view",
                    "BUILD_FAILED",
                    error.to_string(),
                ))));
            }
        };
        self.modern_inputs = modern_inputs;
        let fingerprint = combined_build_fingerprint(raw_fingerprint, modern_inputs);
        if self
            .last_build_identity
            .as_ref()
            .is_some_and(|(previous, compiler)| {
                *previous == fingerprint && compiler == &snapshot.compiler_commit
            })
        {
            let recovered = self.diagnostic_active;
            self.diagnostic_active = false;
            // The pack's bytes/generation remain valid, but every newly
            // accepted source success owns a fresh site-publication token.
            // A site built for the old error/pending observation stays stale.
            if self.config.pack_consumer.is_external() {
                if let Some(report) = self.accepted_portable.as_mut() {
                    report.publication_token =
                        self.portable_freshness.token(self.last_receipt_sequence);
                    return Ok(Some(DevEvent::PortableReady {
                        revision: report.revision,
                        report: report.clone(),
                    }));
                }
            } else if recovered {
                if let Some(simulator) = self.simulator.as_ref() {
                    return Ok(Some(DevEvent::PackReady {
                        revision: self.revision,
                        reload: None,
                        report: simulator.report("ready"),
                    }));
                }
            }
            return Ok(None);
        }
        self.portable_freshness.invalidate();
        self.revision = self.revision.saturating_add(1);
        let generation = self.run_root.join(format!("generation-{}", self.revision));
        let staging = self.run_root.join(format!(
            ".staging-{}-{}-{}",
            self.revision,
            std::process::id(),
            snapshot.sequence,
        ));
        let mut files = PackFiles {
            snapshot,
            staging,
            project_snapshot: None,
        };
        let _ = fs::remove_dir_all(&files.staging);
        if let Err(error) = fs::create_dir_all(&files.staging) {
            self.portable_freshness.invalidate();
            self.diagnostic_active = true;
            return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                self.revision,
                "pack",
                "STAGING_CREATE_FAILED",
                error.to_string(),
            ))));
        }
        if modern_inputs.is_some() {
            let source_snapshot = self.preparation_root.path.join(format!(
                ".source-{}-{}",
                self.revision,
                NEXT_SNAPSHOT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            files.project_snapshot = Some(source_snapshot.clone());
            let ignored = [
                resolve_watch_output(&self.config.project),
                self.run_root.clone(),
            ];
            let frozen =
                project_input_fingerprint(&self.config.project, &ignored).and_then(|expected| {
                    copy_project_inputs(&self.config.project, &source_snapshot, &ignored)?;
                    Ok((expected, project_input_fingerprint(&source_snapshot, &[])?))
                });
            match frozen {
                Ok((expected, fingerprint)) if fingerprint == expected => {}
                Ok(_) => {
                    // An edit raced the source copy. Never compile a mixture
                    // of two source revisions; retry after the debounce.
                    self.queue_latest_raw();
                    return Ok(None);
                }
                Err(error) => {
                    self.modern_recovery_watch = true;
                    self.modern_inputs = self.modern_project_identity().ok().flatten();
                    self.portable_freshness.invalidate();
                    self.diagnostic_active = true;
                    return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                        self.revision,
                        "modern-view",
                        "BUILD_FAILED",
                        error.to_string(),
                    ))));
                }
            }
        }
        let child = match spawn_pack_output(
            &self.config.node_bin,
            &self
                .config
                .toolchain
                .as_ref()
                .map(|value| value.packer.clone())
                .unwrap_or_else(|| {
                    self.workspace_root
                        .join("tools/container-manifest/bin/container-pack.mjs")
                }),
            &files.snapshot.path,
            &files.staging,
            &files.snapshot.compiler_commit,
            files.project_snapshot.as_deref(),
            &self.config.project,
        ) {
            Ok(child) => child,
            Err(error) => {
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                    self.revision,
                    "pack",
                    "BUILD_FAILED",
                    error.to_string(),
                ))));
            }
        };
        self.pending_pack = Some(PendingPack {
            child,
            files,
            generation,
            fingerprint,
            revision: self.revision,
            deadline: Instant::now() + self.config.pack_timeout,
            obsolete: false,
            modern_inputs,
        });
        Ok(None)
    }

    fn poll_pending_pack(&mut self) -> Result<Option<DevEvent>, DevError> {
        let Some(pending) = self.pending_pack.as_mut() else {
            return Ok(None);
        };
        if !pending.obsolete && Instant::now() >= pending.deadline {
            pending.obsolete = true;
            signal_owned_process(&mut pending.child);
            self.portable_freshness.invalidate();
            self.diagnostic_active = true;
            return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                pending.revision,
                "pack",
                "ERR_TIMEOUT",
                "portable pack exceeded its absolute deadline",
            ))));
        }
        let status = match pending.child.try_wait() {
            Ok(Some(status)) => status,
            Ok(None) => return Ok(None),
            Err(error) => {
                pending.obsolete = true;
                signal_owned_process(&mut pending.child);
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                    pending.revision,
                    "pack",
                    "BUILD_FAILED",
                    error.to_string(),
                ))));
            }
        };
        // A wrapper may have exited while leaving worker descendants behind.
        signal_owned_process(&mut pending.child);
        // Job termination is asynchronous. Retain staging/snapshot ownership
        // while workers exit instead of blocking the shared surface loop or
        // removing files that a descendant can still access.
        #[cfg(windows)]
        if !pending.child.poll_stopped()? {
            return Ok(None);
        }
        // Publication is an independent observation boundary. A new build
        // receipt or malformed source must supersede this completed child
        // even when the periodic compiler poll is not due yet.
        if !pending.obsolete {
            if let Some(event) = self.poll_compiler_inputs(true) {
                return Ok(Some(event));
            }
        }
        let pending = self.pending_pack.take().expect("pending pack");
        if pending.obsolete {
            return Ok(None);
        }
        if !status.success() {
            self.portable_freshness.invalidate();
            self.diagnostic_active = true;
            let mut diagnostic = DevDiagnostic::new(
                pending.revision,
                "pack",
                "BUILD_FAILED",
                format!("portable pack exited with {status}"),
            );
            enrich_pack_diagnostic(&mut diagnostic, &pending.files, &self.config.project);
            self.modern_recovery_watch = pending.modern_inputs.is_some();
            if let Some(file) = diagnostic.file.as_ref() {
                // A new imported helper can fail before a successful closure
                // receipt exists. Its source must still trigger recovery.
                self.modern_dependencies.insert(PathBuf::from(file));
            }
            self.modern_inputs = self.modern_project_identity().ok().flatten();
            return Ok(Some(DevEvent::Diagnostic(diagnostic)));
        }
        // Recheck source identity at the publication barrier, even if the
        // regular poll debounce has not elapsed yet. A completed old child
        // must not overwrite a newer source edit.
        match self.modern_project_identity() {
            Ok(identity) if identity == pending.modern_inputs => {}
            Ok(identity) => {
                self.modern_inputs = identity;
                self.queue_latest_raw();
                return Ok(None);
            }
            Err(error) => {
                self.modern_input_error = Some(error.to_string());
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                    pending.revision,
                    "modern-view",
                    "BUILD_FAILED",
                    error.to_string(),
                ))));
            }
        }
        let mut discovered = BTreeSet::new();
        let mut accepted_sources = BTreeMap::new();
        let dependencies = match read_modern_dependencies(
            &pending.files,
            &self.config.project,
            &mut discovered,
            &mut accepted_sources,
        ) {
            Ok(dependencies) => dependencies,
            Err(error) => {
                self.modern_dependencies.extend(discovered);
                self.modern_recovery_watch = pending.modern_inputs.is_some();
                self.portable_freshness.invalidate();
                self.diagnostic_active = true;
                return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                    pending.revision,
                    "modern-view",
                    "BUILD_FAILED",
                    error.to_string(),
                ))));
            }
        };
        if pending.modern_inputs.is_some() {
            let mut modern_paths = self.modern_watch_paths()?;
            modern_paths.extend(dependencies.iter().cloned());
            if !self.raw_inputs_unchanged(&modern_paths)? {
                // A successful modern candidate cannot authorize changes to
                // raw compiler-owned sources. Wait for that build's receipt.
                self.raw_build_ready = false;
                return Ok(None);
            }
        }
        let accepted_modern_inputs =
            if let Some(snapshot) = pending.files.project_snapshot.as_deref() {
                let snapshot = fs::canonicalize(snapshot)?;
                for path in modern_config_inputs(&snapshot)? {
                    let original = self
                        .config
                        .project
                        .join(path.strip_prefix(&snapshot).expect("frozen project input"));
                    accepted_sources
                        .entry(original)
                        .or_insert(input_content_identity(
                            read_tracked_input(&path)?.as_deref(),
                        ));
                }
                Some(input_identities_fingerprint(&accepted_sources))
            } else {
                None
            };
        // Browser publication validates the same immutable bytes as a local
        // runtime, but must never construct a native HostSession or execute JS.
        let portable_candidate = if self.config.pack_consumer.is_external() {
            match portable_pack_report(
                &pending.files.staging,
                &pending.generation,
                pending.revision,
                self.config.simulator.route.as_deref(),
                self.portable_freshness.token(self.last_receipt_sequence),
            ) {
                Ok(report) => Some(report),
                Err(error) => {
                    self.portable_freshness.invalidate();
                    self.diagnostic_active = true;
                    return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                        pending.revision,
                        "pack",
                        "ERR_INVALID_MANIFEST",
                        error.to_string(),
                    ))));
                }
            }
        } else {
            None
        };
        if let Err(error) = fs::rename(&pending.files.staging, &pending.generation) {
            self.portable_freshness.invalidate();
            self.diagnostic_active = true;
            return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                pending.revision,
                "pack",
                "GENERATION_PUBLISH_FAILED",
                error.to_string(),
            ))));
        }
        let mut staged_browser = None;
        let publication = if let Some(report) = portable_candidate {
            self.route_warning = portable_route_warning(&report);
            self.accepted_portable = Some(report.clone());
            DevEvent::PortableReady {
                revision: pending.revision,
                report,
            }
        } else {
            // Capture the route before applying the candidate.  A route removal
            // must be visible to the developer even though we safely fall back to
            // the configured route or the first route in the new manifest.
            let previous_route = self
                .simulator
                .as_ref()
                .and_then(|simulator| simulator.report("ready").route);
            let configured_route = self.config.simulator.route.clone();
            let mut reload = None;
            let report = if let Some(simulator) = self.simulator.as_mut() {
                match simulator.apply_dev_pack(&pending.generation) {
                    Ok((kind, report)) => {
                        reload = Some(kind);
                        report
                    }
                    Err(error) => {
                        let _ = fs::remove_dir_all(&pending.generation);
                        self.portable_freshness.invalidate();
                        self.diagnostic_active = true;
                        return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                            self.revision,
                            "reload",
                            "RELOAD_FAILED",
                            error.to_string(),
                        ))));
                    }
                }
            } else {
                let result =
                    Simulator::from_pack_dir(&pending.generation, self.config.simulator.clone())
                        .and_then(|mut simulator| {
                            simulator.set_trace_retention(self.config.trace_retention);
                            let report = simulator.run()?;
                            Ok((simulator, report))
                        });
                match result {
                    Ok((simulator, report)) => {
                        self.simulator = Some(simulator);
                        report
                    }
                    Err(error) => {
                        let _ = fs::remove_dir_all(&pending.generation);
                        self.portable_freshness.invalidate();
                        self.diagnostic_active = true;
                        return Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                            self.revision,
                            "reload",
                            "RELOAD_FAILED",
                            error.to_string(),
                        ))));
                    }
                }
            };
            if report.status == "staged"
                && self
                    .simulator
                    .as_ref()
                    .is_some_and(Simulator::browser_dev_pack_pending)
            {
                staged_browser = Some((reload, previous_route, configured_route));
                DevEvent::RuntimeUpdated {
                    revision: pending.revision,
                    batch: BridgeBatch::new(Vec::new()),
                    report,
                }
            } else {
                self.update_reload_route_warning(
                    previous_route,
                    configured_route,
                    report.route.clone(),
                );
                DevEvent::PackReady {
                    revision: pending.revision,
                    reload,
                    report,
                }
            }
        };
        let inputs = AcceptedPackInputs {
            dependencies,
            modern_inputs: accepted_modern_inputs,
            build_identity: (
                if pending.modern_inputs.is_some() {
                    combined_build_fingerprint(
                        tree_fingerprint(&pending.files.snapshot.path)?,
                        accepted_modern_inputs,
                    )
                } else {
                    pending.fingerprint
                },
                pending.files.snapshot.compiler_commit.clone(),
            ),
            raw_source_inputs: pending
                .files
                .project_snapshot
                .as_deref()
                .and_then(|snapshot| project_input_identities(snapshot, &[]).ok()),
        };
        if let Some((reload, previous_route, configured_route)) = staged_browser {
            self.deferred_browser_pack = Some(DeferredBrowserPack {
                generation: pending.generation.clone(),
                revision: pending.revision,
                reload,
                previous_route,
                configured_route,
                inputs,
            });
        } else {
            self.accept_pack_inputs(inputs);
        }
        Ok(Some(publication))
    }

    fn accept_pack_inputs(&mut self, inputs: AcceptedPackInputs) {
        self.modern_dependencies = inputs.dependencies;
        self.modern_recovery_watch = false;
        self.modern_inputs = inputs.modern_inputs;
        self.last_build_identity = Some(inputs.build_identity);
        if inputs.raw_source_inputs.is_some() {
            self.raw_source_inputs = inputs.raw_source_inputs;
        }
        // A browser ACK may follow a newer BUILDING/error receipt. Accept the
        // exact live bytes without clearing diagnostics for that newer source.
        self.diagnostic_active = !self.raw_build_ready
            || self.source_error_fingerprint.is_some()
            || self.modern_input_error.is_some();
    }

    fn update_reload_route_warning(
        &mut self,
        previous_route: Option<String>,
        configured_route: Option<String>,
        selected_route: Option<String>,
    ) {
        // Route availability belongs to the committed manifest. A staged
        // browser candidate cannot publish fallback state before its real ACK.
        let route_available = |candidate: &str| {
            let candidate = candidate.trim().trim_start_matches('/');
            let candidate = candidate
                .split_once('#')
                .map(|(path, _)| path)
                .unwrap_or(candidate);
            let candidate = candidate
                .split_once('?')
                .map(|(path, _)| path)
                .unwrap_or(candidate);
            self.simulator.as_ref().is_some_and(|simulator| {
                simulator
                    .manifest()
                    .routes
                    .iter()
                    .any(|route| route.path == candidate)
            })
        };
        let fallback_from = configured_route
            .as_deref()
            .filter(|route| !route_available(route))
            .map(str::to_owned)
            .or_else(|| {
                previous_route
                    .as_deref()
                    .filter(|route| !route_available(route))
                    .map(str::to_owned)
            });
        self.route_warning = if let (Some(from), Some(to)) = (fallback_from, selected_route) {
            let mut warning = DevDiagnostic::new(
                self.revision,
                "reload",
                "ROUTE_FALLBACK",
                format!("route {from:?} is unavailable after reload; using {to:?}"),
            );
            warning.severity = "warning".to_owned();
            Some(warning)
        } else {
            None
        };
    }

    fn reconcile_deferred_browser_pack(&mut self) -> Result<Option<DevEvent>, DevError> {
        if self.deferred_browser_pack.is_none()
            || self
                .simulator
                .as_ref()
                .is_some_and(Simulator::browser_dev_pack_pending)
        {
            return Ok(None);
        }
        let pending = self
            .deferred_browser_pack
            .take()
            .expect("deferred browser pack");
        let committed = self
            .simulator
            .as_ref()
            .is_some_and(|simulator| simulator.root() == pending.generation);
        if committed {
            let report = self
                .simulator
                .as_ref()
                .expect("committed simulator")
                .report("ready");
            self.update_reload_route_warning(
                pending.previous_route,
                pending.configured_route,
                report.route.clone(),
            );
            self.accept_pack_inputs(pending.inputs);
            Ok(Some(DevEvent::PackReady {
                revision: pending.revision,
                reload: pending.reload,
                report,
            }))
        } else {
            // No runtime candidate references these rejected immutable bytes.
            // Keep the previous accepted build identity and published route.
            remove_owned_directory(&pending.generation);
            self.modern_dependencies.extend(pending.inputs.dependencies);
            self.modern_recovery_watch = pending.inputs.modern_inputs.is_some();
            self.portable_freshness.invalidate();
            self.diagnostic_active = true;
            Ok(Some(DevEvent::Diagnostic(DevDiagnostic::new(
                pending.revision,
                "reload",
                "RELOAD_FAILED",
                "browser presentation rejected the staged generation; previous generation retained",
            ))))
        }
    }

    fn source_app_json_error(&self) -> Option<(u64, PathBuf, String)> {
        let path = resolve_source_app_json(&self.config.project);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                // A watch compiler can leave the previous generated tree in
                // place when the source entry is deleted (or becomes
                // temporarily unreadable).  Treat that as a source build
                // failure instead of silently reusing the stale output.  The
                // fingerprint is stable for the same filesystem error, so a
                // long lived watcher emits one diagnostic until the file is
                // restored or the error changes.
                let mut fingerprint_hasher = DefaultHasher::new();
                path.to_string_lossy().hash(&mut fingerprint_hasher);
                error.kind().hash(&mut fingerprint_hasher);
                let message = if error.kind() == io::ErrorKind::NotFound {
                    "source app.json is missing".to_owned()
                } else {
                    format!("cannot read source app.json: {error}")
                };
                return Some((fingerprint_hasher.finish(), path, message));
            }
        };
        let mut fingerprint_hasher = DefaultHasher::new();
        bytes.hash(&mut fingerprint_hasher);
        serde_json::from_slice::<serde_json::Value>(&bytes)
            .err()
            .map(|error| (fingerprint_hasher.finish(), path, error.to_string()))
    }

    /// Poll until `wv` exits.  The initial build and all subsequent rebuilds
    /// are surfaced through `on_event`; this is the CLI's blocking mode.
    pub fn run_until_exit<F>(&mut self, mut on_event: F) -> Result<ExitStatus, DevError>
    where
        F: FnMut(DevEvent),
    {
        if self.stopped {
            return Err(DevError::Shutdown);
        }
        loop {
            if let Some(event) = self.poll()? {
                if let DevEvent::Exited(status) = event {
                    on_event(DevEvent::Exited(status));
                    return Ok(status);
                }
                on_event(event);
            }
            std::thread::sleep(self.config.poll_interval);
        }
    }

    /// Stop and reap the owned watcher, output readers, and packer in that
    /// order, then release preparation files. This is an idempotent cleanup
    /// barrier for surface owners; a later Drop cannot signal an old process
    /// group again after its PID may have been reused. The last valid runtime
    /// remains available for final reporting, but poll/pump do no further work.
    pub fn shutdown(&mut self) {
        match self.try_shutdown() {
            Ok(true) => {},
            Ok(false) => eprintln!("weapp-simulator: browser runtime borrowers remain; drop them and retry try_shutdown"),
            Err(error) => eprintln!("weapp-simulator: browser runtime cleanup requires retry: {error}"),
        }
    }

    /// Stop compilation once, then explicitly drain the static artifact lane.
    /// False/error keeps its original owners for retry, even after stopped=true.
    /// The last valid local runtime still remains available for final reporting.
    pub fn try_shutdown(&mut self) -> Result<bool, DevError> {
        if self.managed_source.is_some() {
            self.stopped = true;
            if let Some(source) = self.managed_source.as_mut() {
                source.release_inputs();
            }
            if let Some(owner) = self.browser_runtime.as_mut() {
                if !owner
                    .stop_source_watcher()
                    .map_err(|e| DevError::BrowserRuntime(e.to_string()))?
                {
                    return Ok(false);
                }
            }
            // Actual tree barrier first, reader drain next, mutable compiler
            // output last. PreparationOwner cannot delete ahead of that barrier.
            let mut reader_panicked = false;
            for reader in self.output_readers.drain(..) {
                reader_panicked |= reader.join().is_err();
            }
            if reader_panicked {
                return Err(DevError::BrowserRuntime(
                    "compiler output reader panicked".into(),
                ));
            }
            self.preparation_root.try_release()?;
        } else {
            self.stop_compilation();
        }
        let Some(owner) = self.browser_runtime.as_mut() else {
            return Ok(true);
        };
        if !owner.try_shutdown().map_err(DevError::BrowserRuntime)? {
            return Ok(false);
        }
        self.browser_runtime = None;
        Ok(true)
    }
}
