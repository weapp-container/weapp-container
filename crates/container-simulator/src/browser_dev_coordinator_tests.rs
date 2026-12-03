    use super::*;
    use crate::dev::PortablePublicationToken;
    use std::path::PathBuf;

    fn sha(letter: char) -> String {
        letter.to_string().repeat(64)
    }
    fn runtime() -> RuntimePins {
        RuntimePins {
            bundle_sha256: sha('a'),
            producer_report_sha256: sha('b'),
            source_commit: "c".repeat(40),
            source_inventory_sha256: sha('d'),
        }
    }
    #[test]
    fn runtime_pins_only_identify_existing_producer_receipts() {
        let pins = runtime();
        pins.validate().unwrap();
        let wire = serde_json::to_value(&pins).unwrap();
        assert_eq!(wire.as_object().unwrap().len(), 4);
        assert_eq!(wire["sourceInventorySha256"], sha('d'));
        for key in [
            "sourceSnapshotSha256",
            "sourceMapSha256",
            "toolchainSha256",
            "rendererAssetsSha256",
        ] {
            let mut invented = wire.clone();
            invented[key] = serde_json::Value::String(sha('e'));
            assert!(serde_json::from_value::<RuntimePins>(invented).is_err());
        }
        let mut missing = wire;
        missing
            .as_object_mut()
            .unwrap()
            .remove("sourceInventorySha256");
        assert!(serde_json::from_value::<RuntimePins>(missing).is_err());
    }
    fn startup(revision: u64) -> StartupIntentPin {
        StartupIntentPin {
            revision: WireU64(revision),
            sha256: sha('1'),
            metrics_revision: WireU64(7),
        }
    }
    fn private_path(label: &str) -> PathBuf {
        let prefix = if cfg!(windows) {
            "C:/never-open-this-private-path"
        } else {
            "/never-open-this-private-path"
        };
        PathBuf::from(format!("{prefix}/{label}"))
    }
    fn report(revision: u64, source: u64) -> PortablePackReport {
        PortablePackReport {
            schema_version: 1,
            revision,
            pack_directory: private_path(&format!("generation-{revision}")),
            manifest_sha256: sha('2'),
            integrity_root: sha('3'),
            compiler_commit: "4".repeat(40),
            routes: vec!["pages/home/index".to_owned(), "pages/next/index".to_owned()],
            requested_route: None,
            selected_route: Some("pages/home/index".to_owned()),
            publication_token: PortablePublicationToken {
                source_revision: source,
                compiler_receipt_sequence: source,
            },
        }
    }
    // Synthetic verdicts exercise ONLY this pure state machine. They are not
    // supervisor, browser, runtime, GPU, source freshness or conformance evidence.
    fn approval(c: &BrowserDevCoordinator, report: &PortablePackReport) -> PublicationApproval {
        PublicationApproval::from_supervisor_check(
            report,
            c.control_revision(),
            &PortablePublicationCheck {
                authorized: true,
                events: Vec::new(),
            },
        )
        .unwrap()
    }
    fn coordinator() -> BrowserDevCoordinator {
        BrowserDevCoordinator::new("run-test".to_owned(), runtime(), startup(1)).unwrap()
    }
    fn accept(c: &mut BrowserDevCoordinator, report: &PortablePackReport) {
        let checked = approval(c, report);
        c.accept_portable(checked).unwrap();
    }
    fn claim(c: &mut BrowserDevCoordinator) -> PreviewLease {
        c.claim_preview(c.control_revision(), "preview-test".to_owned())
            .unwrap()
    }
    fn artifact(ticket: &StageTicket) -> StageArtifact {
        StageArtifact {
            version: BROWSER_DEV_VERSION.to_owned(),
            site_id: ticket.site_id,
            input_binding_sha256: ticket.input_binding_sha256.clone(),
            manifest_sha256: ticket.report.manifest_sha256.clone(),
            integrity_root: ticket.report.integrity_root.clone(),
            index: IndexPin {
                sha256: sha('5'),
                size: WireU64(1234),
            },
            descriptor_sha256: sha('6'),
            runtime_bundle_sha256: ticket.runtime.bundle_sha256.clone(),
            startup_intent_sha256: ticket.startup.sha256.clone(),
            startup_sha256: sha('7'),
            transport_backend: TransportBackend::ExternalFrame,
        }
    }
    fn stage(c: &mut BrowserDevCoordinator, report: &PortablePackReport) -> SiteDescriptor {
        let ticket = c.begin_stage(c.control_revision()).unwrap();
        let output = artifact(&ticket);
        let checked = approval(c, report);
        c.finish_stage(ticket, output, checked).unwrap()
    }
    fn activate(
        c: &mut BrowserDevCoordinator,
        lease: &PreviewLease,
        site: &SiteDescriptor,
        report: &PortablePackReport,
    ) -> BeginActivation {
        let checked = approval(c, report);
        let permit = c.issue_activation(lease, site.site_id, checked).unwrap();
        c.begin_activation(permit).unwrap()
    }
    fn start(
        c: &mut BrowserDevCoordinator,
        lease: &PreviewLease,
        site: &SiteDescriptor,
        report: &PortablePackReport,
        name: &str,
    ) -> OwnerStartPermit {
        let BeginActivation::Start(ticket) = activate(c, lease, site, report) else {
            panic!("no previous owner");
        };
        c.start_owner(ticket, name.to_owned()).unwrap()
    }
    fn runtime_receipt(start: &OwnerStartPermit) -> RuntimeReadyReceipt {
        RuntimeReadyReceipt {
            version: BROWSER_DEV_VERSION.to_owned(),
            evidence_origin: EvidenceOrigin::BrowserReported,
            binding: start.binding.clone(),
            owner_key: start.owner.clone(),
            owner: OwnerTuple {
                worker_epoch: format!("epoch-{}", start.owner.owner_serial.get()),
                session_id: format!("session-{}", start.owner.owner_serial.get()),
                pack_sha256: start.binding.index_sha256.clone(),
                transport_backend: TransportBackend::ExternalFrame,
            },
            engine_provider: "quickjs-wasm".to_owned(),
        }
    }
    fn presented_receipt(runtime: &RuntimeReadyReceipt, revision: u64) -> PresentedReceipt {
        PresentedReceipt {
            version: BROWSER_DEV_VERSION.to_owned(),
            evidence_origin: EvidenceOrigin::BrowserReported,
            binding: runtime.binding.clone(),
            owner_key: runtime.owner_key.clone(),
            owner: runtime.owner.clone(),
            presentation_revision: WireU64(revision),
            surface_generation: WireU64(1),
            metrics_revision: WireU64(7),
            page_id: "page-1".to_owned(),
            route_path: "pages/home/index".to_owned(),
            template_revision: WireU64(1),
            publication: PresentedPublication::ExternalFrame {
                render_revision: WireU64(revision),
            },
            input_enabled: true,
            accepted_current: true,
        }
    }
    fn live() -> (
        BrowserDevCoordinator,
        PreviewLease,
        PortablePackReport,
        OwnerStartPermit,
        RuntimeReadyReceipt,
    ) {
        let mut c = coordinator();
        let lease = claim(&mut c);
        let report = report(1, 1);
        accept(&mut c, &report);
        let site = stage(&mut c, &report);
        let owner = start(&mut c, &lease, &site, &report, "first-owner");
        let runtime = runtime_receipt(&owner);
        c.runtime_ready(runtime.clone()).unwrap();
        let presented = presented_receipt(&runtime, 1);
        c.presented_ready(presented).unwrap();
        (c, lease, report, owner, runtime)
    }
    fn unused_start() -> (
        BrowserDevCoordinator,
        PreviewLease,
        PortablePackReport,
        SiteDescriptor,
        StartTicket,
    ) {
        let mut c = coordinator();
        let lease = claim(&mut c);
        let report = report(1, 1);
        accept(&mut c, &report);
        let site = stage(&mut c, &report);
        let BeginActivation::Start(ticket) = activate(&mut c, &lease, &site, &report) else {
            panic!("no previous owner");
        };
        (c, lease, report, site, ticket)
    }
    fn no_numbers(value: &serde_json::Value) {
        match value {
            serde_json::Value::Number(_) => panic!("wire descriptors must use exact strings"),
            serde_json::Value::Array(items) => {
                for value in items {
                    no_numbers(value);
                }
            }
            serde_json::Value::Object(items) => {
                for value in items.values() {
                    no_numbers(value);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn decimal_strings_reject_lossy_or_noncanonical_wire_values() {
        let high = WireU64(u64::MAX);
        assert_eq!(
            serde_json::to_string(&high).unwrap(),
            "\"18446744073709551615\""
        );
        assert_eq!(
            serde_json::from_str::<WireU64>("\"18446744073709551615\"").unwrap(),
            high
        );
        for invalid in [
            "1",
            "\"01\"",
            "\"+1\"",
            "\" 1\"",
            "\"18446744073709551616\"",
        ] {
            assert!(
                serde_json::from_str::<WireU64>(invalid).is_err(),
                "{invalid}"
            );
        }
    }
    #[test]
    fn snapshot_has_exact_string_counters_and_never_serializes_native_paths() {
        let (c, _, _, _, _) = live();
        let wire = serde_json::to_value(c.snapshot()).unwrap();
        no_numbers(&wire);
        let text = serde_json::to_string(&wire).unwrap();
        assert!(!text.contains("never-open-this-private-path"));
        assert!(!text.contains("packDirectory"));
        assert!(text.contains("browser-reported"));
        assert!(!text.contains("gpuReady"));
    }
    #[test]
    fn invalid_or_stale_supervisor_verdict_never_mints_usable_authority() {
        let mut c = coordinator();
        let report = report(1, 1);
        assert!(PublicationApproval::from_supervisor_check(
            &report,
            c.control_revision(),
            &PortablePublicationCheck {
                authorized: false,
                events: vec![]
            }
        )
        .is_err());
        let old = approval(&c, &report);
        c.source_error("BUILD_FAILED", "newer source error")
            .unwrap();
        assert!(c.accept_portable(old).is_err());
        assert!(c.snapshot().source_diagnostic.is_some());
    }
    #[test]
    fn same_manifest_hash_does_not_hide_a_different_complete_pack_report() {
        let mut c = coordinator();
        let report = report(1, 1);
        accept(&mut c, &report);
        let ticket = c.begin_stage(c.control_revision()).unwrap();
        let output = artifact(&ticket);
        let mut changed = report.clone();
        changed.pack_directory = private_path("different-owner-same-bytes");
        let checked = approval(&c, &changed);
        assert_eq!(
            c.finish_stage(ticket, output, checked).unwrap_err(),
            CoordinatorError::Unauthorized
        );
        assert!(c.snapshot().offered_site.is_none());
    }
    #[test]
    fn only_latest_async_staging_job_may_publish_and_site_ready_is_not_runtime_ready() {
        let mut c = coordinator();
        let report = report(1, 1);
        accept(&mut c, &report);
        let first = c.begin_stage(c.control_revision()).unwrap();
        let late = artifact(&first);
        let second = c.begin_stage(c.control_revision()).unwrap();
        let current = artifact(&second);
        let checked = approval(&c, &report);
        assert!(c.finish_stage(first, late, checked).is_err());
        let checked = approval(&c, &report);
        let site = c.finish_stage(second, current, checked).unwrap();
        let state = c.snapshot();
        assert_eq!(state.site_phase, SitePhase::Ready);
        assert_eq!(state.offered_site, Some(site));
        assert!(state.owner_key.is_none());
        assert!(state.runtime_ready.is_none());
        assert!(state.presented_ready.is_none());
    }
    #[test]
    fn stage_builder_receipt_must_bind_job_source_runtime_and_startup() {
        let mut c = coordinator();
        let report = report(1, 1);
        accept(&mut c, &report);
        let ticket = c.begin_stage(c.control_revision()).unwrap();
        let mut wrong = artifact(&ticket);
        wrong.input_binding_sha256 = sha('9');
        let checked = approval(&c, &report);
        assert!(c.finish_stage(ticket.clone(), wrong, checked).is_err());
        let mut wrong = artifact(&ticket);
        wrong.manifest_sha256 = sha('9');
        let checked = approval(&c, &report);
        assert!(c.finish_stage(ticket.clone(), wrong, checked).is_err());
        let mut wrong = artifact(&ticket);
        wrong.runtime_bundle_sha256 = sha('9');
        let checked = approval(&c, &report);
        assert!(c.finish_stage(ticket, wrong, checked).is_err());
        assert!(c.snapshot().offered_site.is_none());
    }
    #[test]
    fn source_error_retires_only_new_work_and_never_closes_the_live_owner() {
        let (mut c, _, report, owner, runtime) = live();
        let ticket = c.begin_stage(c.control_revision()).unwrap();
        let output = artifact(&ticket);
        let checked = approval(&c, &report);
        c.source_error("BUILD_FAILED", "compiler error").unwrap();
        assert!(c.finish_stage(ticket, output, checked).is_err());
        let state = c.snapshot();
        assert_eq!(state.owner_key, Some(owner.owner));
        assert_eq!(state.owner_phase, Some(OwnerPhase::Presented));
        assert_eq!(state.runtime_ready, Some(runtime));
        assert!(state.source_diagnostic.is_some());
        assert!(!state.owner_matches_source);
        assert!(c.close.is_none());
    }
    #[test]
    fn stage_failure_preserves_live_heap_and_source_diagnostic_lifetime() {
        let (mut c, _, _, owner, _) = live();
        let ticket = c.begin_stage(c.control_revision()).unwrap();
        c.fail_stage(&ticket, "SITE_BUILD_FAILED", "bad immutable index")
            .unwrap();
        let state = c.snapshot();
        assert_eq!(state.owner_key, Some(owner.owner));
        assert!(state.runtime_ready.is_some());
        assert!(state.presented_ready.is_some());
        assert!(state.site_diagnostic.is_some());
        assert!(state.source_diagnostic.is_none());
        assert!(c.close.is_none());
    }
    #[test]
    fn activation_permit_and_start_ticket_are_single_use_and_lease_bound() {
        let mut c = coordinator();
        let lease = claim(&mut c);
        let report = report(1, 1);
        accept(&mut c, &report);
        let site = stage(&mut c, &report);
        let mut wrong = lease.clone();
        wrong.preview_id = "other-preview".to_owned();
        let checked = approval(&c, &report);
        assert!(c.issue_activation(&wrong, site.site_id, checked).is_err());
        let checked = approval(&c, &report);
        let permit = c.issue_activation(&lease, site.site_id, checked).unwrap();
        let BeginActivation::Start(ticket) = c.begin_activation(permit.clone()).unwrap() else {
            panic!("first start");
        };
        assert!(c.begin_activation(permit).is_err());
        let owner = c
            .start_owner(ticket.clone(), "one-owner".to_owned())
            .unwrap();
        assert!(c.start_owner(ticket, "second-owner".to_owned()).is_err());
        assert_eq!(c.snapshot().owner_key, Some(owner.owner));
    }
    #[test]
    fn failed_close_never_allows_second_appservice_and_exact_retry_cannot_reuse_old_permit() {
        let (mut c, lease, old, old_owner, _) = live();
        c.source_building().unwrap();
        let next = report(2, 2);
        accept(&mut c, &next);
        let site = stage(&mut c, &next);
        let BeginActivation::Close(close) = activate(&mut c, &lease, &site, &next) else {
            panic!("must close old owner");
        };
        assert_eq!(close.owner, old_owner.owner);
        assert!(c.finish_close(&close, false).unwrap().is_none());
        assert_eq!(c.snapshot().owner_phase, Some(OwnerPhase::CloseUncertain));
        let checked = approval(&c, &next);
        assert_eq!(
            c.issue_activation(&lease, site.site_id, checked)
                .unwrap_err(),
            CoordinatorError::CloseUncertain
        );
        let retry = c
            .retry_close(&lease, c.control_revision(), c.terminal_cleanup_revision())
            .unwrap();
        assert_ne!(retry.close_revision, close.close_revision);
        assert!(c.finish_close(&close, true).is_err());
        assert!(c.finish_close(&retry, true).unwrap().is_none());
        assert!(c.snapshot().owner_key.is_none());
        assert!(c.snapshot().previous_owner_closed);
        let BeginActivation::Start(start) = activate(&mut c, &lease, &site, &next) else {
            panic!("fresh permit after cleanup");
        };
        let new_owner = c.start_owner(start, "replacement".to_owned()).unwrap();
        assert_ne!(new_owner.owner, old_owner.owner);
        assert_ne!(old.revision, next.revision);
    }
    #[test]
    fn post_close_startup_failure_does_not_claim_retained_old_js() {
        let (mut c, lease, _, old_owner, _) = live();
        let next = report(2, 2);
        accept(&mut c, &next);
        let site = stage(&mut c, &next);
        let BeginActivation::Close(close) = activate(&mut c, &lease, &site, &next) else {
            panic!("close");
        };
        let start = c.finish_close(&close, true).unwrap().unwrap();
        assert!(c.snapshot().owner_key.is_none());
        assert!(c.snapshot().runtime_ready.is_none());
        let new_owner = c
            .start_owner(start, "failing-new-owner".to_owned())
            .unwrap();
        assert_ne!(new_owner.owner, old_owner.owner);
        let cleanup = c
            .fail_owner(&new_owner.owner, "load rejected after old close")
            .unwrap();
        assert!(c.snapshot().runtime_ready.is_none());
        assert!(c.snapshot().previous_owner_closed);
        assert!(c.snapshot().owner_diagnostic.is_some());
        let checked = approval(&c, &next);
        assert!(c.issue_activation(&lease, site.site_id, checked).is_err());
        assert!(c.finish_close(&cleanup, true).unwrap().is_none());
        assert!(c.snapshot().owner_key.is_none());
        assert!(c.snapshot().owner_diagnostic.is_some());
    }
    #[test]
    fn source_advancing_during_old_close_prevents_stale_new_start_but_records_actual_close() {
        let (mut c, lease, _, _, _) = live();
        let next = report(2, 2);
        accept(&mut c, &next);
        let site = stage(&mut c, &next);
        let BeginActivation::Close(close) = activate(&mut c, &lease, &site, &next) else {
            panic!("close");
        };
        c.source_error("BUILD_FAILED", "newer than closing activation")
            .unwrap();
        assert!(c.finish_close(&close, true).unwrap().is_none());
        let state = c.snapshot();
        assert!(state.owner_key.is_none());
        assert!(state.previous_owner_closed);
        assert!(state.source_diagnostic.is_some());
        assert!(state.runtime_ready.is_none());
    }
    #[test]
    fn matching_runtime_and_presented_reports_do_not_clear_a_newer_source_error() {
        let mut c = coordinator();
        let lease = claim(&mut c);
        let report = report(1, 1);
        accept(&mut c, &report);
        let site = stage(&mut c, &report);
        let owner = start(&mut c, &lease, &site, &report, "loading-owner");
        c.source_error("BUILD_FAILED", "source advanced during actual startup")
            .unwrap();
        let diagnostic = c.snapshot().source_diagnostic.unwrap();
        let runtime = runtime_receipt(&owner);
        c.runtime_ready(runtime.clone()).unwrap();
        c.presented_ready(presented_receipt(&runtime, 1)).unwrap();
        let state = c.snapshot();
        assert_eq!(state.source_diagnostic, Some(diagnostic));
        assert!(!state.portable_current);
        assert!(!state.owner_matches_source);
        assert!(state.runtime_ready.is_some());
        assert!(state.presented_ready.is_some());
    }
    #[test]
    fn wrong_startup_owner_pack_provider_or_backend_cannot_report_runtime_ready() {
        let mut c = coordinator();
        let lease = claim(&mut c);
        let report = report(1, 1);
        accept(&mut c, &report);
        let site = stage(&mut c, &report);
        let owner = start(&mut c, &lease, &site, &report, "loading-owner");
        let good = runtime_receipt(&owner);
        let mut bad = good.clone();
        bad.binding.startup_revision = WireU64(999);
        assert!(c.runtime_ready(bad).is_err());
        let mut bad = good.clone();
        bad.owner.pack_sha256 = report.manifest_sha256;
        assert!(c.runtime_ready(bad).is_err());
        let mut bad = good.clone();
        bad.engine_provider = "v8".to_owned();
        assert!(c.runtime_ready(bad).is_err());
        let mut bad = good.clone();
        bad.owner.transport_backend = TransportBackend::BrowserView;
        assert!(c.runtime_ready(bad).is_err());
        assert!(c.snapshot().runtime_ready.is_none());
        c.runtime_ready(good).unwrap();
    }
    #[test]
    fn presentation_requires_runtime_ack_input_and_monotonic_exact_owner_facts() {
        let (mut c, _, _, _, runtime) = live();
        let mut bad = presented_receipt(&runtime, 2);
        bad.input_enabled = false;
        assert!(c.presented_ready(bad).is_err());
        let mut bad = presented_receipt(&runtime, 2);
        bad.metrics_revision = WireU64(6);
        assert!(c.presented_ready(bad).is_err());
        let mut bad = presented_receipt(&runtime, 2);
        bad.owner.session_id = "late-other-session".to_owned();
        assert!(c.presented_ready(bad).is_err());
        let mut bad = presented_receipt(&runtime, 2);
        bad.route_path = "pages/not-in-pack/index".to_owned();
        assert!(c.presented_ready(bad).is_err());
        c.presented_ready(presented_receipt(&runtime, 3)).unwrap();
        assert!(c.presented_ready(presented_receipt(&runtime, 2)).is_err());
        let mut bad = presented_receipt(&runtime, 4);
        bad.surface_generation = WireU64(0);
        assert!(c.presented_ready(bad).is_err());
    }
    #[test]
    fn old_owner_callbacks_cannot_promote_a_replacement() {
        let (mut c, lease, _, _, old_runtime) = live();
        let next = report(2, 2);
        accept(&mut c, &next);
        let site = stage(&mut c, &next);
        let BeginActivation::Close(close) = activate(&mut c, &lease, &site, &next) else {
            panic!("close");
        };
        let start = c.finish_close(&close, true).unwrap().unwrap();
        c.start_owner(start, "next-owner".to_owned()).unwrap();
        assert!(c.runtime_ready(old_runtime.clone()).is_err());
        assert!(c
            .presented_ready(presented_receipt(&old_runtime, 9))
            .is_err());
        assert!(c.snapshot().runtime_ready.is_none());
        assert!(c.snapshot().presented_ready.is_none());
    }
    #[test]
    fn same_byte_source_recovery_requires_new_token_and_does_not_relabel_old_owner() {
        let (mut c, _, old, owner, _) = live();
        c.source_error("BUILD_FAILED", "temporary error").unwrap();
        let checked = approval(&c, &old);
        assert!(c.accept_portable(checked).is_err());
        let mut recovered = old.clone();
        recovered.publication_token.source_revision += 1;
        recovered.publication_token.compiler_receipt_sequence += 1;
        accept(&mut c, &recovered);
        let state = c.snapshot();
        assert!(state.source_diagnostic.is_none());
        assert!(state.portable_current);
        assert_eq!(state.owner_key, Some(owner.owner));
        assert!(!state.owner_matches_source);
        assert!(state.runtime_ready.is_some());
        assert!(state.offered_site.is_none());
        assert_eq!(old.manifest_sha256, recovered.manifest_sha256);
    }
    #[test]
    fn startup_revision_change_invalidates_stage_and_permit_but_never_closes_live_owner() {
        let (mut c, _, old, owner, _) = live();
        let ticket = c.begin_stage(c.control_revision()).unwrap();
        let output = artifact(&ticket);
        let checked = approval(&c, &old);
        let mut next = startup(2);
        next.sha256 = sha('8');
        c.update_configuration(c.control_revision(), runtime(), next)
            .unwrap();
        assert!(c.finish_stage(ticket, output, checked).is_err());
        assert_eq!(c.snapshot().owner_key, Some(owner.owner));
        assert!(!c.snapshot().owner_matches_source);
        assert!(c.close.is_none());
    }
    #[test]
    fn unrelated_owner_callback_can_expire_permit_without_deadlocking_cancellation() {
        let (mut c, lease, report, _, runtime) = live();
        let site = stage(&mut c, &report);
        let checked = approval(&c, &report);
        let permit = c.issue_activation(&lease, site.site_id, checked).unwrap();
        c.presented_ready(presented_receipt(&runtime, 2)).unwrap();
        assert!(c.begin_activation(permit.clone()).is_err());
        c.cancel_activation(&lease, &permit).unwrap();
        assert!(c.activation.is_none());
        assert!(c.close.is_none());
        let checked = approval(&c, &report);
        assert!(c.issue_activation(&lease, site.site_id, checked).is_ok());
    }
    #[test]
    fn preview_transfer_requires_no_live_or_uncertain_owner() {
        let (mut c, _, _, owner, _) = live();
        assert_eq!(
            c.claim_preview(c.control_revision(), "second-preview".to_owned())
                .unwrap_err(),
            CoordinatorError::Busy
        );
        assert_eq!(c.snapshot().owner_key, Some(owner.owner));
    }
    #[test]
    fn sequence_exhaustion_fails_closed_without_removing_actual_live_owner() {
        let (mut c, _, _, owner, _) = live();
        c.control_revision = WireU64(u64::MAX);
        assert_eq!(
            c.begin_stage(WireU64(u64::MAX)).unwrap_err(),
            CoordinatorError::Stopped
        );
        let state = c.snapshot();
        assert!(state.stopped);
        assert!(!state.portable_current);
        assert!(state.offered_site.is_none());
        assert_eq!(state.owner_key, Some(owner.owner));
    }
    #[test]
    fn explicit_shutdown_returns_exact_owner_cleanup_and_never_ready() {
        let (mut c, _, _, owner, runtime) = live();
        let ticket = c.stop().unwrap().unwrap();
        assert_eq!(ticket.owner, owner.owner);
        assert!(c.snapshot().stopped);
        assert!(c.snapshot().offered_site.is_none());
        assert!(c.runtime_ready(runtime).is_err());
        c.finish_close(&ticket, true).unwrap();
        assert!(c.snapshot().owner_key.is_none());
        assert!(c.snapshot().runtime_ready.is_none());
        assert!(c.snapshot().presented_ready.is_none());
        assert!(c.snapshot().previous_owner_closed);
    }
    #[test]
    fn immutable_pack_generation_cannot_be_reused_for_changed_bytes() {
        let mut c = coordinator();
        let first = report(1, 1);
        accept(&mut c, &first);
        let mut collision = first.clone();
        collision.manifest_sha256 = sha('9');
        collision.publication_token.source_revision += 1;
        let checked = approval(&c, &collision);
        assert!(c.accept_portable(checked).is_err());
        assert_eq!(
            c.snapshot().portable.unwrap().manifest_sha256,
            first.manifest_sha256
        );
    }
    #[test]
    fn fresh_client_counter_cannot_relabel_an_old_actual_frame_publication() {
        let (mut c, _, _, _, runtime) = live();
        let mut late = presented_receipt(&runtime, 2);
        late.publication = PresentedPublication::ExternalFrame {
            render_revision: WireU64(1),
        };
        assert!(c.presented_ready(late).is_err());
        assert_eq!(
            c.snapshot().presented_ready.unwrap().presentation_revision,
            WireU64(1)
        );
    }

    #[test]
    fn shutdown_close_failure_can_retry_cleanup_without_authorizing_a_start() {
        let (mut c, lease, _, _, _) = live();
        let close = c.stop().unwrap().unwrap();
        assert!(c.finish_close(&close, false).unwrap().is_none());
        assert_eq!(c.snapshot().runtime_phase, RuntimePhase::CloseUncertain);
        let retry = c
            .retry_close(&lease, c.control_revision(), c.terminal_cleanup_revision())
            .unwrap();
        c.finish_close(&retry, true).unwrap();
        assert!(c.snapshot().owner_key.is_none());
        assert!(c.snapshot().stopped);
        assert!(c.begin_stage(c.control_revision()).is_err());
    }

    #[test]
    fn malformed_source_diagnostic_cannot_leave_old_publication_authorized() {
        let (mut c, _, _, owner, _) = live();
        assert!(c
            .source_error("BUILD_FAILED", &"x".repeat(MAX_MESSAGE + 1))
            .is_err());
        let state = c.snapshot();
        assert!(!state.portable_current);
        assert!(state.offered_site.is_none());
        assert_eq!(state.owner_key, Some(owner.owner));
        assert!(c.close.is_none());
    }

    #[test]
    fn exact_unused_first_start_can_be_abandoned_without_stopping_or_starting_owner() {
        let (mut c, lease, report, site, ticket) = unused_start();
        let revision = c.control_revision();
        c.abandon_start(&ticket).unwrap();
        let state = c.snapshot();
        assert_eq!(state.control_revision, WireU64(revision.get() + 1));
        assert!(!state.stopped);
        assert!(state.activation_id.is_none());
        assert!(state.owner_key.is_none());
        assert_eq!(state.offered_site, Some(site.clone()));
        assert!(state.portable_current);
        assert_eq!(state.runtime_phase, RuntimePhase::Absent);
        assert_eq!(state.presentation_phase, PresentationPhase::Absent);
        assert!(state.runtime_ready.is_none());
        assert!(state.presented_ready.is_none());
        assert!(!state.previous_owner_closed);
        assert!(c.close.is_none());
        assert!(c
            .start_owner(ticket.clone(), "never-authorized".to_owned())
            .is_err());
        assert!(c.abandon_start(&ticket).is_err());
        let BeginActivation::Start(next) = activate(&mut c, &lease, &site, &report) else {
            panic!("new first start");
        };
        assert_ne!(next.binding.activation_id, ticket.binding.activation_id);
        c.start_owner(next, "fresh-owner".to_owned()).unwrap();
    }

    #[test]
    fn post_close_start_abandonment_preserves_actual_close_without_claiming_rollback() {
        let (mut c, lease, _, old_owner, _) = live();
        let next = report(2, 2);
        accept(&mut c, &next);
        let site = stage(&mut c, &next);
        let BeginActivation::Close(close) = activate(&mut c, &lease, &site, &next) else {
            panic!("close old owner");
        };
        assert_eq!(close.owner, old_owner.owner);
        let ticket = c.finish_close(&close, true).unwrap().unwrap();
        c.abandon_start(&ticket).unwrap();
        let state = c.snapshot();
        assert!(state.previous_owner_closed);
        assert!(state.owner_key.is_none());
        assert!(state.runtime_ready.is_none());
        assert!(state.presented_ready.is_none());
        assert!(state.activation_id.is_none());
        assert!(c.close.is_none());
        assert!(!state.stopped);
        let BeginActivation::Start(fresh) = activate(&mut c, &lease, &site, &next) else {
            panic!("old heap is gone");
        };
        c.start_owner(fresh, "fresh-after-close".to_owned())
            .unwrap();
    }

    #[test]
    fn abandonment_requires_every_exact_start_ticket_binding_and_revision() {
        let (mut c, _, _, _, ticket) = unused_start();
        let mut candidates = Vec::new();
        let mut wrong = ticket.clone();
        wrong.start_revision = WireU64(ticket.start_revision.get() + 1);
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.version = "2.0".to_owned();
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.run_id = "other-run".to_owned();
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.site_id = WireU64(999);
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.token_id = sha('9');
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.activation_id = WireU64(999);
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.preview.preview_id = "other-preview".to_owned();
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.preview.lease_revision = WireU64(999);
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.startup_revision = WireU64(999);
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.runtime_bundle_sha256 = sha('9');
        candidates.push(wrong);
        let mut wrong = ticket.clone();
        wrong.binding.index_sha256 = sha('9');
        candidates.push(wrong);
        let before = serde_json::to_value(c.snapshot()).unwrap();
        for wrong in candidates {
            assert!(c.abandon_start(&wrong).is_err());
            assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), before);
            assert!(c.owner.is_none());
            assert!(c.close.is_none());
        }
        c.abandon_start(&ticket).unwrap();
    }

    #[test]
    fn granted_activation_is_not_an_unused_start_ticket() {
        let mut c = coordinator();
        let lease = claim(&mut c);
        let report = report(1, 1);
        accept(&mut c, &report);
        let site = stage(&mut c, &report);
        let checked = approval(&c, &report);
        let permit = c.issue_activation(&lease, site.site_id, checked).unwrap();
        let forged = StartTicket {
            binding: permit.binding.clone(),
            start_revision: permit.control_revision,
        };
        let before = serde_json::to_value(c.snapshot()).unwrap();
        assert!(c.abandon_start(&forged).is_err());
        assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), before);
        c.cancel_activation(&lease, &permit).unwrap();
    }

    #[test]
    fn registered_starting_owner_cannot_be_abandoned_even_before_client_construction() {
        let (mut c, _, _, _, ticket) = unused_start();
        let owner = c
            .start_owner(ticket.clone(), "registered-not-yet-constructed".to_owned())
            .unwrap();
        let before = serde_json::to_value(c.snapshot()).unwrap();
        assert_eq!(
            c.abandon_start(&ticket).unwrap_err(),
            CoordinatorError::Busy
        );
        assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), before);
        assert_eq!(c.snapshot().owner_key, Some(owner.owner.clone()));
        let close = c
            .fail_owner(&owner.owner, "cancelled after registered startup")
            .unwrap();
        assert_eq!(
            c.abandon_start(&ticket).unwrap_err(),
            CoordinatorError::Busy
        );
        assert_eq!(c.close, Some(close.clone()));
        c.finish_close(&close, true).unwrap();
        assert!(c.abandon_start(&ticket).is_err());
    }

    #[test]
    fn abandonment_never_unlocks_closing_or_uncertain_owner() {
        let (mut c, lease, report, site, old_ticket) = unused_start();
        let old_owner = c
            .start_owner(old_ticket.clone(), "old-owner".to_owned())
            .unwrap();
        let BeginActivation::Close(close) = activate(&mut c, &lease, &site, &report) else {
            panic!("close");
        };
        let before = serde_json::to_value(c.snapshot()).unwrap();
        assert_eq!(
            c.abandon_start(&old_ticket).unwrap_err(),
            CoordinatorError::Busy
        );
        assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), before);
        assert_eq!(c.close, Some(close.clone()));
        c.finish_close(&close, false).unwrap();
        let uncertain = serde_json::to_value(c.snapshot()).unwrap();
        assert_eq!(
            c.abandon_start(&old_ticket).unwrap_err(),
            CoordinatorError::Busy
        );
        assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), uncertain);
        assert_eq!(c.snapshot().owner_key, Some(old_owner.owner));
        assert_eq!(c.snapshot().owner_phase, Some(OwnerPhase::CloseUncertain));
    }

    #[test]
    fn abandoned_ticket_cannot_cancel_newer_unused_start() {
        let (mut c, lease, report, site, old) = unused_start();
        c.abandon_start(&old).unwrap();
        let BeginActivation::Start(next) = activate(&mut c, &lease, &site, &report) else {
            panic!("fresh start");
        };
        let before = serde_json::to_value(c.snapshot()).unwrap();
        assert!(c.abandon_start(&old).is_err());
        assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), before);
        c.abandon_start(&next).unwrap();
    }

    #[test]
    fn unused_start_can_be_abandoned_after_unrelated_control_and_staging_advancement() {
        let (mut c, lease, report, _, ticket) = unused_start();
        let stage_ticket = c.begin_stage(c.control_revision()).unwrap();
        assert!(c.control_revision() > ticket.start_revision);
        c.fail_stage(
            &stage_ticket,
            "SITE_BUILD_FAILED",
            "independent restaging failed",
        )
        .unwrap();
        let diagnostic = c.snapshot().site_diagnostic.unwrap();
        c.abandon_start(&ticket).unwrap();
        let state = c.snapshot();
        assert_eq!(state.site_diagnostic, Some(diagnostic));
        assert_eq!(state.site_phase, SitePhase::Failed);
        assert!(state.owner_key.is_none());
        assert!(!state.stopped);
        let site = stage(&mut c, &report);
        let BeginActivation::Start(next) = activate(&mut c, &lease, &site, &report) else {
            panic!("restaged start");
        };
        c.abandon_start(&next).unwrap();
    }

    #[test]
    fn source_revocation_already_releases_unused_start_and_old_ticket_cannot_cancel_recovery() {
        let (mut c, lease, _, _, old) = unused_start();
        c.source_error("BUILD_FAILED", "new source invalidated old authority")
            .unwrap();
        let before = serde_json::to_value(c.snapshot()).unwrap();
        assert!(c.abandon_start(&old).is_err());
        assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), before);
        let recovered = report(2, 2);
        accept(&mut c, &recovered);
        let site = stage(&mut c, &recovered);
        let BeginActivation::Start(next) = activate(&mut c, &lease, &site, &recovered) else {
            panic!("recovered start");
        };
        let recovered_state = serde_json::to_value(c.snapshot()).unwrap();
        assert!(c.abandon_start(&old).is_err());
        assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), recovered_state);
        c.abandon_start(&next).unwrap();
    }

    #[test]
    fn abandoned_start_allows_explicit_preview_re_election_but_old_lease_cannot_release_new_ticket()
    {
        let (mut c, _, report, site, old) = unused_start();
        c.abandon_start(&old).unwrap();
        let next_lease = c
            .claim_preview(c.control_revision(), "new-preview".to_owned())
            .unwrap();
        let BeginActivation::Start(next) = activate(&mut c, &next_lease, &site, &report) else {
            panic!("new preview start");
        };
        let before = serde_json::to_value(c.snapshot()).unwrap();
        assert!(c.abandon_start(&old).is_err());
        assert_eq!(serde_json::to_value(c.snapshot()).unwrap(), before);
        c.abandon_start(&next).unwrap();
    }

    #[test]
    fn abandonment_at_counter_exhaustion_never_wraps_or_authorizes_a_start() {
        let (mut c, _, _, _, ticket) = unused_start();
        c.control_revision = WireU64(u64::MAX);
        assert_eq!(
            c.abandon_start(&ticket).unwrap_err(),
            CoordinatorError::Stopped
        );
        let state = c.snapshot();
        assert!(state.stopped);
        assert_eq!(state.control_revision, WireU64(u64::MAX));
        assert!(state.activation_id.is_none());
        assert!(state.owner_key.is_none());
        assert!(c.close.is_none());
        assert!(c.start_owner(ticket, "must-not-start".to_owned()).is_err());
    }

    #[test]
    fn restaging_one_pack_uses_distinct_immutable_site_resource_namespaces() {
        let mut c = coordinator();
        let report = report(1, 1);
        accept(&mut c, &report);
        let first = stage(&mut c, &report);
        let mut changed = startup(2);
        changed.sha256 = sha('8');
        c.update_configuration(c.control_revision(), runtime(), changed)
            .unwrap();
        let second = stage(&mut c, &report);
        assert_eq!(
            first.portable.pack_generation,
            second.portable.pack_generation
        );
        assert_eq!(first.index, second.index);
        assert_ne!(first.site_id, second.site_id);
        assert_ne!(first.index_url, second.index_url);
        assert_eq!(
            first.index_url,
            format!(
                "/__weapp/pack/run-test/{}/pack-index.json",
                first.site_id.get()
            )
        );
        assert_eq!(
            second.index_url,
            format!(
                "/__weapp/pack/run-test/{}/pack-index.json",
                second.site_id.get()
            )
        );
    }

    #[test]
    fn stage_binds_intent_separately_from_the_generated_index_dependent_startup() {
        let mut c = coordinator();
        let report = report(1, 1);
        accept(&mut c, &report);
        let ticket = c.begin_stage(c.control_revision()).unwrap();
        let mut wrong = artifact(&ticket);
        wrong.startup_intent_sha256 = sha('9');
        let checked = approval(&c, &report);
        assert!(c.finish_stage(ticket.clone(), wrong, checked).is_err());
        let output = artifact(&ticket);
        assert_ne!(output.startup_sha256, ticket.startup.sha256);
        let actual = output.startup_sha256.clone();
        let checked = approval(&c, &report);
        let site = c.finish_stage(ticket, output, checked).unwrap();
        assert_eq!(site.startup.sha256, actual);
        assert_eq!(site.startup.revision, startup(1).revision);
    }

    #[test]
    fn a_site_cannot_offer_an_index_that_the_real_worker_will_reject_for_size() {
        let mut c = coordinator();
        let report = report(1, 1);
        accept(&mut c, &report);
        let ticket = c.begin_stage(c.control_revision()).unwrap();
        let mut oversized = artifact(&ticket);
        oversized.index.size = WireU64(2 * 1024 * 1024 + 1);
        let checked = approval(&c, &report);
        assert_eq!(
            c.finish_stage(ticket.clone(), oversized, checked)
                .unwrap_err(),
            CoordinatorError::Invalid("index size")
        );
        assert!(c.snapshot().offered_site.is_none());
        let mut maximum = artifact(&ticket);
        maximum.index.size = WireU64(2 * 1024 * 1024);
        let checked = approval(&c, &report);
        c.finish_stage(ticket, maximum, checked).unwrap();
    }

    #[test]
    fn authority_exhaustion_still_allows_ordered_exact_shutdown_cleanup() {
        let (mut c, _, _, owner, _) = live();
        c.control_revision = WireU64(u64::MAX);
        assert_eq!(
            c.begin_stage(WireU64(u64::MAX)).unwrap_err(),
            CoordinatorError::Stopped
        );
        let before = c.snapshot();
        let close = c.stop().unwrap().unwrap();
        assert_eq!(close.owner, owner.owner);
        assert_eq!(close.close_revision, WireU64(u64::MAX));
        assert!(close.terminal_cleanup_revision > before.terminal_cleanup_revision);
        let closing = c.snapshot();
        assert_eq!(c.stop().unwrap(), Some(close.clone()));
        assert!(c.finish_close(&close, true).unwrap().is_none());
        let closed = c.snapshot();
        assert_eq!(closed.control_revision, WireU64(u64::MAX));
        assert!(closed.terminal_cleanup_revision > closing.terminal_cleanup_revision);
        assert!(closed.owner_key.is_none());
        assert!(closed.stopped);
        assert!(closed.previous_owner_closed);
        assert!(c.finish_close(&close, true).is_err());
    }

    #[test]
    fn exhausted_authority_never_lets_a_stale_cleanup_retry_replace_the_current_one() {
        let (mut c, lease, _, owner, _) = live();
        c.control_revision = WireU64(u64::MAX);
        let close = c
            .fail_owner(&owner.owner, "failed at authority exhaustion")
            .unwrap();
        assert!(c.snapshot().stopped);
        let old_cleanup_revision = c.terminal_cleanup_revision();
        c.finish_close(&close, false).unwrap();
        assert!(c
            .retry_close(&lease, c.control_revision(), old_cleanup_revision)
            .is_err());
        let retry = c
            .retry_close(&lease, c.control_revision(), c.terminal_cleanup_revision())
            .unwrap();
        assert_eq!(retry.close_revision, close.close_revision);
        assert!(retry.terminal_cleanup_revision > close.terminal_cleanup_revision);
        assert!(c.finish_close(&close, true).is_err());
        assert!(c.finish_close(&retry, true).unwrap().is_none());
        assert!(c.snapshot().stopped);
        assert!(c.snapshot().owner_key.is_none());
    }
