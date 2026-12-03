impl BrowserDevCoordinator {
    pub fn new(run_id: String, runtime: RuntimePins, startup: StartupIntentPin) -> Result<Self> {
        identifier(&run_id)?;
        runtime.validate()?;
        startup.validate()?;
        Ok(Self {
            run_id,
            runtime,
            startup,
            control_revision: WireU64(0),
            terminal_cleanup_revision: WireU64(0),
            source_epoch: WireU64(0),
            configuration_epoch: WireU64(0),
            stopped: false,
            portable: None,
            portable_current: false,
            stage: None,
            offer: None,
            site_phase: SitePhase::Absent,
            preview: None,
            activation: None,
            owner: None,
            close: None,
            source_diagnostic: None,
            site_diagnostic: None,
            owner_diagnostic: None,
            previous_owner_closed: false,
        })
    }
    pub fn control_revision(&self) -> WireU64 {
        self.control_revision
    }
    pub fn terminal_cleanup_revision(&self) -> WireU64 {
        self.terminal_cleanup_revision
    }
    fn expected(&self, expected: WireU64) -> Result<()> {
        if self.stopped {
            return Err(CoordinatorError::Stopped);
        }
        if self.control_revision != expected {
            return Err(CoordinatorError::Stale("control revision"));
        }
        Ok(())
    }
    fn bump(&mut self) -> Result<WireU64> {
        if self.stopped {
            return Err(CoordinatorError::Stopped);
        }
        let Some(next) = self.control_revision.get().checked_add(1) else {
            self.stopped = true;
            self.portable_current = false;
            self.stage = None;
            self.offer = None;
            self.site_phase = SitePhase::Absent;
            // Entering the terminal state is itself observable. No cleanup
            // revision has been used while normal authority was still live.
            self.terminal_cleanup_revision = WireU64(1);
            if self
                .activation
                .as_ref()
                .is_some_and(|a| a.phase != ActivationPhase::Closing)
            {
                self.activation = None;
            }
            return Err(CoordinatorError::Stopped);
        };
        self.control_revision = WireU64(next);
        Ok(self.control_revision)
    }
    fn cleanup_bump(&mut self) -> Result<()> {
        if !self.stopped {
            if let Some(next) = self.control_revision.get().checked_add(1) {
                self.control_revision = WireU64(next);
                return Ok(());
            }
            // This sequence can grant no more authority. Keep a separate,
            // ordered terminal lane for cleanup of the exact existing owner.
            self.stopped = true;
            self.portable_current = false;
            self.invalidate_work();
        }
        let next = self
            .terminal_cleanup_revision
            .get()
            .checked_add(1)
            .ok_or(CoordinatorError::Stopped)?;
        self.terminal_cleanup_revision = WireU64(next);
        Ok(())
    }
    fn approval(&self, approval: &PublicationApproval, report: &PortablePackReport) -> Result<()> {
        self.expected(approval.expected_control_revision)?;
        if approval.report != *report {
            return Err(CoordinatorError::Unauthorized);
        }
        Ok(())
    }
    fn lease(&self, lease: &PreviewLease) -> Result<()> {
        if self.preview.as_ref() == Some(lease) {
            Ok(())
        } else {
            Err(CoordinatorError::Stale("preview lease"))
        }
    }
    fn current_site(&self, site: &StagedSite) -> bool {
        !self.stopped
            && self.portable_current
            && self.portable.as_ref() == Some(&site.ticket.report)
            && self.source_epoch == site.ticket.source_epoch
            && self.configuration_epoch == site.ticket.configuration_epoch
            && self.runtime == site.ticket.runtime
            && self.startup == site.ticket.startup
    }
    fn invalidate_work(&mut self) {
        self.stage = None;
        self.offer = None;
        self.site_phase = SitePhase::Absent;
        // Closing is irreversible external work; retain its exact correlation.
        if self
            .activation
            .as_ref()
            .is_some_and(|a| a.phase != ActivationPhase::Closing)
        {
            self.activation = None;
        }
    }
    fn diagnostic(&self, code: &str, text: &str) -> CoordinatorDiagnostic {
        CoordinatorDiagnostic {
            version: BROWSER_DEV_VERSION,
            control_revision: self.control_revision,
            terminal_cleanup_revision: self.terminal_cleanup_revision,
            code: code.to_owned(),
            message: text.to_owned(),
        }
    }
    /// Source observation invalidates new publication; never closes/pauses owner.
    pub fn source_building(&mut self) -> Result<()> {
        self.bump()?;
        self.source_epoch = self.control_revision;
        self.portable_current = false;
        self.invalidate_work();
        Ok(())
    }
    pub fn source_error(&mut self, code: &str, text: &str) -> Result<()> {
        // Revoke publication even if the caller's diagnostic projection is
        // malformed/oversized; reporting failure cannot revive source authority.
        self.source_building()?;
        identifier(code)?;
        message(text)?;
        self.source_diagnostic = Some(self.diagnostic(code, text));
        Ok(())
    }
    /// The only operation that can clear a source diagnostic. A recovery after
    /// invalidation must have a fresh supervisor token, even for identical bytes.
    pub fn accept_portable(&mut self, approval: PublicationApproval) -> Result<()> {
        self.approval(&approval, &approval.report)?;
        let report = approval.report;
        valid_pack(&report)?;
        if let Some(previous) = &self.portable {
            if report.revision < previous.revision
                || report.publication_token.source_revision
                    < previous.publication_token.source_revision
                || report.publication_token.compiler_receipt_sequence
                    < previous.publication_token.compiler_receipt_sequence
                || (!self.portable_current
                    && report.publication_token == previous.publication_token)
            {
                return Err(CoordinatorError::Stale("portable token"));
            }
            if report.revision == previous.revision {
                let mut same_generation = previous.clone();
                same_generation.publication_token = report.publication_token.clone();
                if same_generation != report {
                    return Err(CoordinatorError::Invalid(
                        "immutable pack generation reused",
                    ));
                }
            }
            if previous != &report && report.publication_token == previous.publication_token {
                return Err(CoordinatorError::Stale("portable authorization reused"));
            }
            if previous == &report && self.portable_current {
                return Ok(());
            }
        }
        self.bump()?;
        self.source_epoch = self.control_revision;
        self.invalidate_work();
        self.portable = Some(report);
        self.portable_current = true;
        self.source_diagnostic = None;
        self.site_diagnostic = None;
        Ok(())
    }
    pub fn update_configuration(
        &mut self,
        expected: WireU64,
        runtime: RuntimePins,
        startup: StartupIntentPin,
    ) -> Result<()> {
        self.expected(expected)?;
        runtime.validate()?;
        startup.validate()?;
        if runtime == self.runtime && startup == self.startup {
            return Ok(());
        }
        if startup != self.startup && startup.revision <= self.startup.revision {
            return Err(CoordinatorError::Stale("startup revision"));
        }
        self.bump()?;
        self.configuration_epoch = self.control_revision;
        self.runtime = runtime;
        self.startup = startup;
        self.invalidate_work();
        Ok(())
    }
    /// No owner/live transaction may be transferred to another preview silently.
    pub fn claim_preview(&mut self, expected: WireU64, preview_id: String) -> Result<PreviewLease> {
        self.expected(expected)?;
        identifier(&preview_id)?;
        if self.owner.is_some() || self.activation.is_some() || self.close.is_some() {
            return Err(CoordinatorError::Busy);
        }
        let revision = self.bump()?;
        let lease = PreviewLease {
            version: BROWSER_DEV_VERSION.to_owned(),
            run_id: self.run_id.clone(),
            preview_id,
            lease_revision: revision,
        };
        self.preview = Some(lease.clone());
        Ok(lease)
    }
    pub fn begin_stage(&mut self, expected: WireU64) -> Result<StageTicket> {
        self.expected(expected)?;
        if !self.portable_current {
            return Err(CoordinatorError::Unauthorized);
        }
        let report = self
            .portable
            .clone()
            .ok_or(CoordinatorError::Unauthorized)?;
        let site_id = self.bump()?;
        let input_binding_sha256 = digest(&(
            BROWSER_DEV_VERSION,
            &self.run_id,
            site_id,
            self.source_epoch,
            self.configuration_epoch,
            &report,
            &self.runtime,
            &self.startup,
        ))?;
        let ticket = StageTicket {
            run_id: self.run_id.clone(),
            site_id,
            input_binding_sha256,
            source_epoch: self.source_epoch,
            configuration_epoch: self.configuration_epoch,
            report,
            runtime: self.runtime.clone(),
            startup: self.startup.clone(),
        };
        if self
            .activation
            .as_ref()
            .is_some_and(|a| a.phase == ActivationPhase::Granted)
        {
            self.activation = None;
        }
        self.stage = Some(ticket.clone());
        self.offer = None;
        self.site_phase = SitePhase::Staging;
        self.site_diagnostic = None;
        Ok(ticket)
    }
    pub fn finish_stage(
        &mut self,
        ticket: StageTicket,
        artifact: StageArtifact,
        approval: PublicationApproval,
    ) -> Result<SiteDescriptor> {
        if self.stage.as_ref() != Some(&ticket) {
            return Err(CoordinatorError::Stale("stage completion"));
        }
        self.approval(&approval, &ticket.report)?;
        if !self.portable_current
            || self.portable.as_ref() != Some(&ticket.report)
            || self.source_epoch != ticket.source_epoch
            || self.configuration_epoch != ticket.configuration_epoch
            || self.runtime != ticket.runtime
            || self.startup != ticket.startup
        {
            return Err(CoordinatorError::Stale("stage source/configuration"));
        }
        version(&artifact.version)?;
        artifact.index.validate()?;
        hash(&artifact.descriptor_sha256)?;
        hash(&artifact.startup_sha256)?;
        if artifact.site_id != ticket.site_id
            || artifact.input_binding_sha256 != ticket.input_binding_sha256
            || artifact.manifest_sha256 != ticket.report.manifest_sha256
            || artifact.integrity_root != ticket.report.integrity_root
            || artifact.runtime_bundle_sha256 != ticket.runtime.bundle_sha256
            || artifact.startup_intent_sha256 != ticket.startup.sha256
        {
            return Err(CoordinatorError::Invalid("stage artifact binding"));
        }
        // Internal serialization may include the path; only this digest leaves
        // Rust. The wire projection never emits that full report or ticket.
        let token_id = digest(&(
            BROWSER_DEV_VERSION,
            &self.run_id,
            ticket.site_id,
            ticket.source_epoch,
            ticket.configuration_epoch,
            &ticket.report,
            &ticket.runtime,
            &ticket.startup,
            &artifact,
        ))?;
        let descriptor = SiteDescriptor {
            version: BROWSER_DEV_VERSION,
            run_id: self.run_id.clone(),
            site_id: ticket.site_id,
            token_id,
            portable: PortableDescriptor::from(&ticket.report),
            runtime: ticket.runtime.clone(),
            startup: StartupPin {
                revision: ticket.startup.revision,
                sha256: artifact.startup_sha256,
                metrics_revision: ticket.startup.metrics_revision,
            },
            index: artifact.index,
            descriptor_sha256: artifact.descriptor_sha256,
            transport_backend: artifact.transport_backend,
            runtime_base_url: format!("/__weapp/runtime/{}/", ticket.runtime.bundle_sha256),
            index_url: format!(
                "/__weapp/pack/{}/{}/pack-index.json",
                self.run_id,
                ticket.site_id.get()
            ),
            descriptor_url: format!(
                "/__weapp/site/{}/{}/site.json",
                self.run_id,
                ticket.site_id.get()
            ),
        };
        self.bump()?;
        self.stage = None;
        self.site_phase = SitePhase::Ready;
        self.offer = Some(StagedSite {
            ticket,
            descriptor: descriptor.clone(),
        });
        self.site_diagnostic = None;
        Ok(descriptor)
    }
    pub fn fail_stage(&mut self, ticket: &StageTicket, code: &str, text: &str) -> Result<()> {
        if self.stage.as_ref() != Some(ticket) {
            return Err(CoordinatorError::Stale("stage failure"));
        }
        identifier(code)?;
        message(text)?;
        self.bump()?;
        self.stage = None;
        self.offer = None;
        self.site_phase = SitePhase::Failed;
        self.site_diagnostic = Some(self.diagnostic(code, text));
        Ok(())
    }
    /// An offer/preflight is never permission to create another AppService.
    pub fn issue_activation(
        &mut self,
        lease: &PreviewLease,
        site_id: WireU64,
        approval: PublicationApproval,
    ) -> Result<ActivationPermit> {
        self.lease(lease)?;
        let site = self
            .offer
            .clone()
            .ok_or(CoordinatorError::Stale("site offer"))?;
        self.approval(&approval, &site.ticket.report)?;
        if site.descriptor.site_id != site_id || !self.current_site(&site) {
            return Err(CoordinatorError::Stale("site offer"));
        }
        if self.close.is_some()
            || self
                .owner
                .as_ref()
                .is_some_and(|owner| owner.phase == OwnerPhase::CloseUncertain)
        {
            return Err(CoordinatorError::CloseUncertain);
        }
        if self.activation.is_some() {
            return Err(CoordinatorError::Busy);
        }
        let activation_id = self.bump()?;
        let binding = ActivationBinding {
            version: BROWSER_DEV_VERSION.to_owned(),
            run_id: self.run_id.clone(),
            site_id,
            token_id: site.descriptor.token_id.clone(),
            activation_id,
            preview: lease.clone(),
            startup_revision: site.ticket.startup.revision,
            runtime_bundle_sha256: site.ticket.runtime.bundle_sha256.clone(),
            index_sha256: site.descriptor.index.sha256.clone(),
        };
        let permit = ActivationPermit {
            binding,
            control_revision: self.control_revision,
        };
        self.activation = Some(Activation {
            permit: permit.clone(),
            site,
            previous_owner: self.owner.as_ref().map(|owner| owner.key.clone()),
            phase: ActivationPhase::Granted,
        });
        Ok(permit)
    }
    /// Cancel an unconsumed permit even if another owner receipt advanced the
    /// control revision. A consumed/closing permit cannot be cancelled as though
    /// its old owner were still runnable.
    pub fn cancel_activation(
        &mut self,
        lease: &PreviewLease,
        permit: &ActivationPermit,
    ) -> Result<()> {
        self.lease(lease)?;
        let activation = self
            .activation
            .as_ref()
            .ok_or(CoordinatorError::Stale("activation cancellation"))?;
        if &activation.permit != permit || activation.phase != ActivationPhase::Granted {
            return Err(CoordinatorError::Stale("activation cancellation"));
        }
        self.bump()?;
        self.activation = None;
        Ok(())
    }
    /// Release an exact unused start instruction, before registering any
    /// possibly executing wrapper. This is neither an owner-close receipt nor
    /// rollback of a previously closed heap. Source/control advancement must
    /// not strand unused authority, but no other/newer ticket may release it.
    pub fn abandon_start(&mut self, ticket: &StartTicket) -> Result<()> {
        self.lease(&ticket.binding.preview)?;
        if self.owner.is_some() || self.close.is_some() {
            return Err(CoordinatorError::Busy);
        }
        let activation = self
            .activation
            .as_ref()
            .ok_or(CoordinatorError::Stale("start abandonment"))?;
        if activation.phase != ActivationPhase::StartAllowed(ticket.start_revision)
            || activation.permit.binding != ticket.binding
        {
            return Err(CoordinatorError::Stale("start abandonment"));
        }
        // Deliberately no expected(current control revision)/current_site gate:
        // this operation only relinquishes exact still-unused authority. A
        // source invalidation may already have removed it, which stays stale.
        self.bump()?;
        self.activation = None;
        Ok(())
    }
    pub fn begin_activation(&mut self, permit: ActivationPermit) -> Result<BeginActivation> {
        self.expected(permit.control_revision)?;
        self.lease(&permit.binding.preview)?;
        let mut activation = self
            .activation
            .clone()
            .ok_or(CoordinatorError::Stale("activation permit"))?;
        if activation.permit != permit
            || activation.phase != ActivationPhase::Granted
            || !self.current_site(&activation.site)
            || activation.previous_owner != self.owner.as_ref().map(|owner| owner.key.clone())
        {
            return Err(CoordinatorError::Stale("activation permit"));
        }
        let revision = self.bump()?;
        if let Some(owner) = self.owner.as_mut() {
            owner.phase = OwnerPhase::Closing;
            let close = CloseTicket {
                version: BROWSER_DEV_VERSION.to_owned(),
                close_revision: revision,
                terminal_cleanup_revision: self.terminal_cleanup_revision,
                preview: permit.binding.preview.clone(),
                owner: owner.key.clone(),
                replaces_with_activation: Some(permit.binding.activation_id),
            };
            activation.phase = ActivationPhase::Closing;
            self.activation = Some(activation);
            self.close = Some(close.clone());
            Ok(BeginActivation::Close(close))
        } else {
            activation.phase = ActivationPhase::StartAllowed(revision);
            self.activation = Some(activation);
            Ok(BeginActivation::Start(StartTicket {
                binding: permit.binding,
                start_revision: revision,
            }))
        }
    }
    /// Failed close leaves an uncertain LIVE slot. Only an exact retry/success
    /// can empty it. A timeout/disconnection is not an implicit success.
    pub fn finish_close(
        &mut self,
        ticket: &CloseTicket,
        success: bool,
    ) -> Result<Option<StartTicket>> {
        if self.close.as_ref() != Some(ticket)
            || self.owner.as_ref().map(|owner| &owner.key) != Some(&ticket.owner)
        {
            return Err(CoordinatorError::Stale("owner close receipt"));
        }
        self.lease(&ticket.preview)?;
        self.cleanup_bump()?;
        self.close = None;
        if !success {
            if let Some(owner) = self.owner.as_mut() {
                owner.phase = OwnerPhase::CloseUncertain;
            }
            self.activation = None;
            self.owner_diagnostic = Some(self.diagnostic(
                "OWNER_CLOSE_FAILED",
                "exact browser owner close failed; replacement is blocked",
            ));
            return Ok(None);
        }
        self.owner = None;
        self.previous_owner_closed = true;
        let Some(mut activation) = self.activation.take() else {
            return Ok(None);
        };
        if activation.phase != ActivationPhase::Closing
            || ticket.replaces_with_activation != Some(activation.permit.binding.activation_id)
            || !self.current_site(&activation.site)
        {
            return Ok(None);
        }
        let revision = self.control_revision;
        activation.phase = ActivationPhase::StartAllowed(revision);
        let next = StartTicket {
            binding: activation.permit.binding.clone(),
            start_revision: revision,
        };
        self.activation = Some(activation);
        Ok(Some(next))
    }
    /// The client may now allocate exactly one wrapper and invoke the existing
    /// WorkerWebSession.load. This records possible execution BEFORE that call.
    pub fn start_owner(
        &mut self,
        ticket: StartTicket,
        client_owner_id: String,
    ) -> Result<OwnerStartPermit> {
        identifier(&client_owner_id)?;
        self.lease(&ticket.binding.preview)?;
        if self.stopped {
            return Err(CoordinatorError::Stopped);
        }
        if self.owner.is_some() || self.close.is_some() {
            return Err(CoordinatorError::Busy);
        }
        let activation = self
            .activation
            .clone()
            .ok_or(CoordinatorError::Stale("start ticket"))?;
        if activation.phase != ActivationPhase::StartAllowed(ticket.start_revision)
            || activation.permit.binding != ticket.binding
            || !self.current_site(&activation.site)
        {
            return Err(CoordinatorError::Stale("start ticket"));
        }
        let owner_serial = self.bump()?;
        let key = OwnerKey {
            activation_id: ticket.binding.activation_id,
            owner_serial,
            client_owner_id,
        };
        self.owner = Some(OwnerRecord {
            key: key.clone(),
            site: activation.site,
            binding: ticket.binding.clone(),
            phase: OwnerPhase::Starting,
            runtime: None,
            presented: None,
        });
        self.activation = None;
        Ok(OwnerStartPermit {
            binding: ticket.binding,
            owner: key,
        })
    }
    pub fn runtime_ready(&mut self, receipt: RuntimeReadyReceipt) -> Result<()> {
        version(&receipt.version)?;
        receipt.owner.validate()?;
        let owner = self
            .owner
            .as_ref()
            .ok_or(CoordinatorError::Stale("runtime receipt"))?;
        if owner.binding != receipt.binding
            || owner.key != receipt.owner_key
            || receipt.owner.pack_sha256 != owner.site.descriptor.index.sha256
            || receipt.owner.transport_backend != owner.site.descriptor.transport_backend
            || receipt.engine_provider != "quickjs-wasm"
            || matches!(
                owner.phase,
                OwnerPhase::Closing | OwnerPhase::CloseUncertain
            )
        {
            return Err(CoordinatorError::Stale("runtime receipt"));
        }
        self.lease(&receipt.binding.preview)?;
        if let Some(previous) = &owner.runtime {
            return if previous == &receipt {
                Ok(())
            } else {
                Err(CoordinatorError::Stale("runtime owner tuple"))
            };
        }
        self.bump()?;
        let owner = self.owner.as_mut().expect("checked owner");
        owner.phase = OwnerPhase::RuntimeReady;
        owner.runtime = Some(receipt);
        // Deliberately do not clear source/site diagnostics or make source current.
        Ok(())
    }
    pub fn presented_ready(&mut self, receipt: PresentedReceipt) -> Result<()> {
        version(&receipt.version)?;
        identifier(&receipt.page_id)?;
        route(&receipt.route_path)?;
        if !receipt.input_enabled
            || !receipt.accepted_current
            || receipt.presentation_revision.get() == 0
        {
            return Err(CoordinatorError::Invalid(
                "accepted input-enabled presentation required",
            ));
        }
        let owner = self
            .owner
            .as_ref()
            .ok_or(CoordinatorError::Stale("presentation receipt"))?;
        let runtime = owner
            .runtime
            .as_ref()
            .ok_or(CoordinatorError::Stale("runtime not ready"))?;
        if owner.binding != receipt.binding
            || owner.key != receipt.owner_key
            || runtime.owner != receipt.owner
            || receipt.metrics_revision != owner.site.ticket.startup.metrics_revision
            || !owner
                .site
                .ticket
                .report
                .routes
                .iter()
                .any(|item| item == &receipt.route_path)
            || matches!(
                owner.phase,
                OwnerPhase::Closing | OwnerPhase::CloseUncertain
            )
        {
            return Err(CoordinatorError::Stale("presentation receipt"));
        }
        self.lease(&receipt.binding.preview)?;
        match (&receipt.publication, receipt.owner.transport_backend) {
            (
                PresentedPublication::BrowserView { page_id, revision },
                TransportBackend::BrowserView,
            ) if page_id == &receipt.page_id && revision.get() > 0 => {}
            (
                PresentedPublication::ExternalFrame { render_revision },
                TransportBackend::ExternalFrame,
            ) if render_revision.get() > 0 => {}
            _ => return Err(CoordinatorError::Invalid("publication/backend mismatch")),
        }
        if let Some(previous) = &owner.presented {
            if previous == &receipt {
                return Ok(());
            }
            if receipt.presentation_revision <= previous.presentation_revision
                || receipt.surface_generation < previous.surface_generation
                || receipt.page_id == previous.page_id
                    && receipt.template_revision < previous.template_revision
            {
                return Err(CoordinatorError::Stale("presentation revision"));
            }
            match (&receipt.publication, &previous.publication) {
                (
                    PresentedPublication::ExternalFrame {
                        render_revision: next,
                    },
                    PresentedPublication::ExternalFrame {
                        render_revision: old,
                    },
                ) if next <= old => {
                    return Err(CoordinatorError::Stale("external frame publication"));
                }
                (
                    PresentedPublication::BrowserView {
                        page_id: next_page,
                        revision: next,
                    },
                    PresentedPublication::BrowserView {
                        page_id: old_page,
                        revision: old,
                    },
                ) if next_page == old_page && next <= old => {
                    return Err(CoordinatorError::Stale("DOM publication"));
                }
                _ => {}
            }
        }
        self.bump()?;
        let owner = self.owner.as_mut().expect("checked owner");
        owner.phase = OwnerPhase::Presented;
        owner.presented = Some(receipt);
        self.owner_diagnostic = None;
        Ok(())
    }
    /// A load failure can still own a Worker/realm/assets. Require exact cleanup;
    /// old JS is already gone if a previous close succeeded.
    pub fn fail_owner(&mut self, key: &OwnerKey, text: &str) -> Result<CloseTicket> {
        message(text)?;
        let owner = self
            .owner
            .as_ref()
            .ok_or(CoordinatorError::Stale("owner failure"))?;
        if &owner.key != key {
            return Err(CoordinatorError::Stale("owner failure"));
        }
        if self.close.is_some() {
            return Err(CoordinatorError::Busy);
        }
        let preview = owner.binding.preview.clone();
        let key = owner.key.clone();
        self.cleanup_bump()?;
        let revision = self.control_revision;
        self.activation = None;
        self.owner_diagnostic = Some(self.diagnostic("BROWSER_OWNER_FAILED", text));
        self.owner.as_mut().expect("checked owner").phase = OwnerPhase::Closing;
        let ticket = CloseTicket {
            version: BROWSER_DEV_VERSION.to_owned(),
            close_revision: revision,
            preview,
            terminal_cleanup_revision: self.terminal_cleanup_revision,
            owner: key,
            replaces_with_activation: None,
        };
        self.close = Some(ticket.clone());
        Ok(ticket)
    }
    pub fn retry_close(
        &mut self,
        lease: &PreviewLease,
        expected: WireU64,
        expected_terminal_cleanup_revision: WireU64,
    ) -> Result<CloseTicket> {
        // Cleanup retry is allowed after stop; it never grants a start permit.
        if self.control_revision != expected
            || self.terminal_cleanup_revision != expected_terminal_cleanup_revision
        {
            return Err(CoordinatorError::Stale("cleanup revision"));
        }
        self.lease(lease)?;
        let owner = self
            .owner
            .as_ref()
            .ok_or(CoordinatorError::Stale("close retry"))?;
        if owner.phase != OwnerPhase::CloseUncertain || self.close.is_some() {
            return Err(CoordinatorError::Busy);
        }
        let key = owner.key.clone();
        self.cleanup_bump()?;
        let revision = self.control_revision;
        self.owner.as_mut().expect("checked owner").phase = OwnerPhase::Closing;
        let ticket = CloseTicket {
            version: BROWSER_DEV_VERSION.to_owned(),
            close_revision: revision,
            terminal_cleanup_revision: self.terminal_cleanup_revision,
            preview: lease.clone(),
            owner: key,
            replaces_with_activation: None,
        };
        self.close = Some(ticket.clone());
        Ok(ticket)
    }
    /// Explicit shutdown asks for cleanup; a source error never calls this.
    pub fn stop(&mut self) -> Result<Option<CloseTicket>> {
        if self.stopped && (self.close.is_some() || self.owner.is_none()) {
            return Ok(self.close.clone());
        }
        self.cleanup_bump()?;
        self.stopped = true;
        self.portable_current = false;
        self.stage = None;
        self.offer = None;
        self.activation = None;
        self.site_phase = SitePhase::Absent;
        if let Some(ticket) = &self.close {
            return Ok(Some(ticket.clone()));
        }
        let Some(owner) = self.owner.as_mut() else {
            return Ok(None);
        };
        owner.phase = OwnerPhase::Closing;
        let ticket = CloseTicket {
            version: BROWSER_DEV_VERSION.to_owned(),
            close_revision: self.control_revision,
            terminal_cleanup_revision: self.terminal_cleanup_revision,
            preview: owner.binding.preview.clone(),
            owner: owner.key.clone(),
            replaces_with_activation: None,
        };
        self.close = Some(ticket.clone());
        Ok(Some(ticket))
    }
    pub fn snapshot(&self) -> CoordinatorSnapshot {
        let (runtime_phase, presentation_phase) = match self.owner.as_ref().map(|owner| owner.phase)
        {
            Some(OwnerPhase::Starting) => {
                (RuntimePhase::Starting, PresentationPhase::WaitingForRuntime)
            }
            Some(OwnerPhase::RuntimeReady) => (
                RuntimePhase::Ready,
                PresentationPhase::WaitingForPresentation,
            ),
            Some(OwnerPhase::Presented) => (RuntimePhase::Ready, PresentationPhase::Ready),
            Some(OwnerPhase::Closing) => (RuntimePhase::Retiring, PresentationPhase::Retiring),
            Some(OwnerPhase::CloseUncertain) => (
                RuntimePhase::CloseUncertain,
                PresentationPhase::CloseUncertain,
            ),
            None if self.owner_diagnostic.is_some() => {
                (RuntimePhase::Failed, PresentationPhase::Failed)
            }
            None => (RuntimePhase::Absent, PresentationPhase::Absent),
        };
        CoordinatorSnapshot {
            version: BROWSER_DEV_VERSION,
            run_id: self.run_id.clone(),
            control_revision: self.control_revision,
            terminal_cleanup_revision: self.terminal_cleanup_revision,
            stopped: self.stopped,
            portable: self.portable.as_ref().map(PortableDescriptor::from),
            portable_current: self.portable_current,
            site_phase: self.site_phase,
            offered_site: self.offer.as_ref().map(|site| site.descriptor.clone()),
            preview: self.preview.clone(),
            owner_key: self.owner.as_ref().map(|owner| owner.key.clone()),
            owner_phase: self.owner.as_ref().map(|owner| owner.phase),
            owner_matches_source: self
                .owner
                .as_ref()
                .is_some_and(|owner| self.current_site(&owner.site)),
            runtime_phase,
            presentation_phase,
            activation_id: self
                .activation
                .as_ref()
                .map(|activation| activation.permit.binding.activation_id),
            activation_phase: self
                .activation
                .as_ref()
                .map(|activation| match &activation.phase {
                    ActivationPhase::Granted => "granted",
                    ActivationPhase::Closing => "closing",
                    ActivationPhase::StartAllowed(_) => "start-allowed",
                }),
            runtime_ready: self.owner.as_ref().and_then(|owner| owner.runtime.clone()),
            presented_ready: self
                .owner
                .as_ref()
                .and_then(|owner| owner.presented.clone()),
            source_diagnostic: self.source_diagnostic.clone(),
            site_diagnostic: self.site_diagnostic.clone(),
            owner_diagnostic: self.owner_diagnostic.clone(),
            previous_owner_closed: self.previous_owner_closed,
        }
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "../browser_dev_coordinator_tests.rs"]
mod tests;

