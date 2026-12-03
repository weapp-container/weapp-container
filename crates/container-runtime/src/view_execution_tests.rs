    use super::*;
    use container_core::{
        ViewExpressionResult, ViewExpressionTask, ViewRenderBatch, ViewRenderResult,
    };
    use serde_json::json;
    use std::{cell::RefCell, rc::Rc, time::Duration};

    #[derive(Default)]
    struct MockState {
        loads: usize,
        renders: Vec<ViewRenderBatch>,
        registrations: Vec<Vec<ViewRenderDocument>>,
        documents: Vec<ViewRenderDocument>,
        document_registry: container_core::ViewDocumentRegistry,
        releases: Vec<Vec<String>>,
        disposals: usize,
        load_error: Option<ViewEngineError>,
        render_error: Option<ViewEngineError>,
        registration_error: Option<ViewEngineError>,
        cancel_after_registration: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
        release_error: Option<ViewEngineError>,
        receipts: Option<Vec<ViewRenderResult>>,
        load_delay: Duration,
        release_delay: Duration,
    }

    struct MockEngine(Rc<RefCell<MockState>>);

    impl ViewEngine for MockEngine {
        fn load_modules(
            &mut self,
            _: &[ViewModuleSource],
            _: &ViewExecutionBudget,
        ) -> Result<(), ViewEngineError> {
            let mut state = self.0.borrow_mut();
            state.loads += 1;
            std::thread::sleep(state.load_delay);
            state.load_error.clone().map_or(Ok(()), Err)
        }

        fn evaluate_batch(
            &mut self,
            _: &[ViewExpressionTask],
            _: &ViewExecutionBudget,
        ) -> Result<Vec<ViewExpressionResult>, ViewEngineError> {
            Err(invalid_view_receipt("unexpected expression call"))
        }

        fn render_batch(
            &mut self,
            batch: &ViewRenderBatch,
            _: &ViewExecutionBudget,
        ) -> Result<Vec<ViewRenderResult>, ViewEngineError> {
            let mut state = self.0.borrow_mut();
            state.renders.push(batch.clone());
            if let Some(error) = &state.render_error {
                return Err(error.clone());
            }
            Ok(state.receipts.take().unwrap_or_else(|| {
                batch
                    .tasks
                    .iter()
                    .map(|task| receipt(&task.task_id, &task.document_id))
                    .collect()
            }))
        }

        fn register_documents(
            &mut self,
            program: &ViewDocumentProgram,
            _: &ViewExecutionBudget,
        ) -> Result<ViewDocumentHandle, ViewEngineError> {
            let mut state = self.0.borrow_mut();
            state.registrations.push(program.documents().to_vec());
            if let Some(error) = &state.registration_error {
                return Err(error.clone());
            }
            let key = state.document_registry.reserve_key()?;
            let handle = state.document_registry.publish(key, program.documents());
            state.documents = program.documents().to_vec();
            if let Some(cancel) = &state.cancel_after_registration {
                cancel.store(true, std::sync::atomic::Ordering::Release);
            }
            Ok(handle)
        }

        fn render_registered_batch(
            &mut self,
            handle: &ViewDocumentHandle,
            tasks: &[ViewRenderTask],
            budget: &ViewExecutionBudget,
        ) -> Result<Vec<ViewRenderResult>, ViewEngineError> {
            let documents = {
                let state = self.0.borrow();
                state.document_registry.key(handle)?;
                state.documents.clone()
            };
            self.render_batch(
                &ViewRenderBatch {
                    documents,
                    tasks: tasks.to_vec(),
                },
                budget,
            )
        }

        fn release_scopes(
            &mut self,
            scopes: &[String],
            _: &ViewExecutionBudget,
        ) -> Result<(), ViewEngineError> {
            let mut state = self.0.borrow_mut();
            state.releases.push(scopes.to_vec());
            std::thread::sleep(state.release_delay);
            state.release_error.clone().map_or(Ok(()), Err)
        }

        fn reset(&mut self) -> Result<(), ViewEngineError> {
            panic!("ViewExecution must not reset a stateful realm automatically")
        }

        fn dispose(&mut self) {
            self.0.borrow_mut().disposals += 1;
        }
    }

    fn execution() -> (ViewExecution, Rc<RefCell<MockState>>) {
        let state = Rc::new(RefCell::new(MockState::default()));
        (
            ViewExecution {
                engine: Some(Box::new(MockEngine(Rc::clone(&state)))),
                modern_engine: None,
                pending_empty_legacy: false,
                provider_factory: None,
                engine_kind: EngineKind::Quickjs,
                provider_available: true,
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
            },
            state,
        )
    }

    fn compiled_fixture() -> (ContainerManifestV1, BTreeMap<String, Vec<u8>>) {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../conformance/fixtures/isolated-view-render/golden-program.json"
        ))
        .unwrap();
        let manifest = serde_json::from_value(fixture["manifest"].clone()).unwrap();
        let blobs = fixture["blobs"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(hash, source)| {
                (
                    format!("sha256:{hash}"),
                    source.as_str().unwrap().as_bytes().to_vec(),
                )
            })
            .collect();
        (manifest, blobs)
    }

    fn fixture() -> (ContainerManifestV1, BTreeMap<String, Vec<u8>>) {
        let (mut manifest, blobs) = compiled_fixture();
        manifest.view_compilation = None;
        (manifest, blobs)
    }

    fn mixed_fixture() -> (ContainerManifestV1, BTreeMap<String, Vec<u8>>) {
        let (mut manifest, mut blobs) = fixture();
        let ast = container_ir::parse_wxml("<view>{{tools.value}}</view>").unwrap();
        let ast_bytes = serde_json::to_vec(&ast).unwrap();
        let ast_hash = container_ir::hex_digest(&ast_bytes);
        blobs.insert(format!("sha256:{ast_hash}"), ast_bytes);
        manifest.templates.push(container_ir::Template {
            id: "template:modern.wxml".into(),
            wxml_ast: format!("sha256:{ast_hash}"),
            bindings: vec!["tools.value".into()],
            wxs_modules: BTreeMap::new(),
        });
        let executable = b"module.exports={\"modern.wxml\":{tools:{value:1}}};".to_vec();
        let executable_sha256 = container_ir::hex_digest(&executable);
        let source = b"export const value = 1;".to_vec();
        let source_sha256 = container_ir::hex_digest(&source);
        let source_map = serde_json::to_vec(&json!({
            "version":3,"sources":["tools.view.ts"],"names":[],"mappings":""
        }))
        .unwrap();
        let source_map_sha256 = container_ir::hex_digest(&source_map);
        for (hash, bytes) in [
            (&executable_sha256, executable),
            (&source_sha256, source),
            (&source_map_sha256, source_map),
        ] {
            blobs.insert(format!("sha256:{hash}"), bytes);
        }
        manifest.schema_version = 2;
        manifest.modern_view = Some(container_ir::ModernViewCompilation {
            compiler: "weapp-container-modern-view".into(),
            version: "1.0.0".into(),
            abi: "1.0".into(),
            target: "es2022".into(),
            units: vec![container_ir::ModernViewUnit {
                id: format!("modern:{executable_sha256}"),
                executable_sha256,
                source_map_sha256,
                sources: vec![container_ir::ModernViewSource {
                    path: "tools.view.ts".into(),
                    sha256: source_sha256,
                }],
                documents: vec![container_ir::ModernViewDocument {
                    document_id: "modern.wxml".into(),
                    aliases: vec!["tools".into()],
                }],
            }],
        });
        (manifest, blobs)
    }

    fn attach_modern_mock(view: &mut ViewExecution) -> Rc<RefCell<MockState>> {
        let state = Rc::new(RefCell::new(MockState::default()));
        view.modern_engine = Some(Box::new(MockEngine(Rc::clone(&state))));
        state
    }

    fn mixed_tasks(manifest: &ContainerManifestV1) -> Vec<ViewRenderTask> {
        let mut tasks = tasks(manifest);
        tasks.insert(
            0,
            ViewRenderTask {
                task_id: "task:modern".into(),
                scope_id: "modern-page".into(),
                document_id: "modern.wxml".into(),
                data: json!({}),
            },
        );
        tasks
    }

    #[test]
    fn immutable_program_and_source_encoding_reuse_never_skips_native_frontiers() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let resources = std::sync::Arc::new(blobs);
        let source = templates(&manifest, &resources);
        let budget = ViewExecutionBudget::default();

        view.prepare_verified_modules(&manifest, &resources, &budget)
            .unwrap();
        assert!(!view.metrics().preparation.cache_hit);
        view.render_documents(&manifest, &source, &tasks(&manifest), &budget)
            .unwrap();
        assert!(!view.metrics().frontier.document_cache_hit);
        view.prepare_verified_modules(&manifest, &resources, &budget)
            .unwrap();
        assert!(view.metrics().preparation.cache_hit);
        let mut next_tasks = tasks(&manifest);
        next_tasks[0].data = json!({"value":"new data every batch"});
        view.render_documents(&manifest, &source, &next_tasks, &budget)
            .unwrap();
        let metrics = view.metrics();
        assert!(metrics.frontier.document_cache_hit);
        assert!(metrics.frontier.succeeded);
        assert!(metrics.frontier.elapsed_ns >= metrics.frontier.provider_ns);
        assert!(metrics.frontier.elapsed_ns >= metrics.frontier.receipt_validation_ns);
        assert_eq!(state.borrow().loads, 1);
        assert_eq!(
            state.borrow().renders.len(),
            2,
            "stateful guest functions still execute on every frontier"
        );
        assert_eq!(state.borrow().renders[1].tasks[0].data, next_tasks[0].data);

        let mut changed_source = source.clone();
        let first = changed_source.values_mut().next().unwrap();
        *first = container_ir::parse_wxml("<view>changed source</view>").unwrap();
        view.render_documents(&manifest, &changed_source, &next_tasks, &budget)
            .unwrap();
        assert!(!view.metrics().frontier.document_cache_hit);
        assert_eq!(state.borrow().renders.len(), 3);
    }

    #[test]
    fn verified_cache_binds_full_manifest_and_arc_lease_and_raw_path_rechecks_bytes() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let mut resources = std::sync::Arc::new(blobs);
        let budget = ViewExecutionBudget::default();
        view.prepare_verified_modules(&manifest, &resources, &budget)
            .unwrap();
        assert!(
            std::sync::Arc::get_mut(&mut resources).is_none(),
            "cached bytes retain an immutable lease"
        );

        let mut forged = manifest.clone();
        forged.view_scripts[0].sha256 = "0".repeat(64);
        assert_eq!(forged.integrity.root, manifest.integrity.root);
        assert!(view
            .prepare_verified_modules(&forged, &resources, &budget)
            .is_err());
        assert!(!view.metrics().preparation.cache_hit);
        view.prepare_verified_modules(&manifest, &resources, &budget)
            .unwrap();
        let module = &manifest.view_scripts[0];
        let pointer = format!("sha256:{}", module.sha256);
        std::sync::Arc::make_mut(&mut resources)
            .get_mut(&pointer)
            .unwrap()
            .push(b' ');
        assert!(
            view.prepare_verified_modules(&manifest, &resources, &budget)
                .is_err(),
            "make_mut changed identity; stale SHA must fail"
        );
        assert!(!view.metrics().preparation.cache_hit);
        assert!(!view.metrics().preparation.succeeded);

        let (_, valid) = fixture();
        let valid = std::sync::Arc::new(valid);
        view.prepare_verified_modules(&manifest, &valid, &budget)
            .unwrap();
        let mut mutable = (*valid).clone();
        mutable.get_mut(&pointer).unwrap().push(b' ');
        assert!(view.prepare_modules(&manifest, &mutable, &budget).is_err());
        assert!(view.verified_program.is_none());
        assert_eq!(
            state.borrow().loads,
            1,
            "unchanged program keeps native module identity"
        );
    }

    #[test]
    fn immutable_cache_cannot_bypass_deadline_cancellation_or_sticky_fault() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let resources = std::sync::Arc::new(blobs);
        let budget = ViewExecutionBudget::default();
        view.prepare_verified_modules(&manifest, &resources, &budget)
            .unwrap();
        assert_eq!(
            view.prepare_verified_modules(
                &manifest,
                &resources,
                &ViewExecutionBudget::new(Duration::ZERO)
            )
            .unwrap_err()
            .code,
            BridgeErrorCode::Timeout
        );
        budget
            .cancellation
            .store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(
            view.prepare_verified_modules(&manifest, &resources, &budget)
                .unwrap_err()
                .code,
            BridgeErrorCode::Cancelled
        );
        budget
            .cancellation
            .store(false, std::sync::atomic::Ordering::Release);
        view.inject_fault_for_test(ViewEngineError::new(
            ViewEngineErrorCode::Timeout,
            "original interruption",
        ));
        assert_eq!(
            view.prepare_verified_modules(&manifest, &resources, &budget)
                .unwrap_err()
                .code,
            BridgeErrorCode::Engine
        );
        assert!(!view.metrics().preparation.cache_hit);
        assert!(view
            .fault()
            .unwrap()
            .message
            .contains("original interruption"));
        assert_eq!(state.borrow().loads, 1);
    }

    #[test]
    fn registry_deadline_after_legacy_success_requires_restart() {
        let (mut view, legacy) = execution();
        let modern = attach_modern_mock(&mut view);
        let (manifest, blobs) = mixed_fixture();
        legacy.borrow_mut().load_delay = Duration::from_millis(20);
        let budget = ViewExecutionBudget::new(Duration::from_millis(10));
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &budget)
                .unwrap_err()
                .code,
            BridgeErrorCode::Timeout
        );
        assert_eq!(legacy.borrow().loads, 1);
        assert_eq!(modern.borrow().loads, 0);
        assert!(view.module_digest.is_none());
        assert!(view.poisoned.is_some());
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            BridgeErrorCode::Engine
        );
        assert_eq!(legacy.borrow().loads, 1);
        assert_eq!(modern.borrow().loads, 0);
    }

    #[test]
    fn modern_registry_failure_after_legacy_success_requires_restart() {
        let (mut view, legacy) = execution();
        let modern = attach_modern_mock(&mut view);
        let (manifest, blobs) = mixed_fixture();
        modern.borrow_mut().load_error = Some(ViewEngineError::new(
            ViewEngineErrorCode::Module,
            "modern candidate failed",
        ));
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            BridgeErrorCode::ModuleLoad
        );
        assert_eq!(legacy.borrow().loads, 1);
        assert_eq!(modern.borrow().loads, 1);
        assert!(view.poisoned.is_some());
        assert_eq!(
            view.release_scopes(&["page-one".into()], &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            BridgeErrorCode::Engine
        );
        assert!(legacy.borrow().releases.is_empty());
        assert!(modern.borrow().releases.is_empty());
    }

    #[cfg(not(feature = "v8-native"))]
    #[test]
    fn provider_construction_failure_after_legacy_success_requires_restart() {
        let (mut view, legacy) = execution();
        let (manifest, blobs) = mixed_fixture();
        view.engine_kind = EngineKind::V8;
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            BridgeErrorCode::Engine
        );
        assert_eq!(legacy.borrow().loads, 1);
        assert!(view.modern_engine.is_none());
        assert!(view.poisoned.is_some());
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            BridgeErrorCode::Engine
        );
        assert_eq!(legacy.borrow().loads, 1);
    }

    #[test]
    fn release_deadline_after_first_profile_preserves_leases_and_requires_restart() {
        let (mut view, legacy) = execution();
        let modern = attach_modern_mock(&mut view);
        let (manifest, blobs) = mixed_fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        view.render_documents(
            &manifest,
            &templates(&manifest, &blobs),
            &mixed_tasks(&manifest),
            &budget,
        )
        .unwrap();
        let previous_leases = view.scope_leases.clone();
        legacy.borrow_mut().release_delay = Duration::from_millis(20);
        assert_eq!(
            view.release_scopes(
                &["page-one".into(), "modern-page".into()],
                &ViewExecutionBudget::new(Duration::from_millis(10)),
            )
            .unwrap_err()
            .code,
            BridgeErrorCode::Timeout
        );
        assert_eq!(legacy.borrow().releases.len(), 1);
        assert!(modern.borrow().releases.is_empty());
        assert_eq!(view.scope_leases, previous_leases);
        assert!(view.poisoned.is_some());
        assert_eq!(
            view.release_scopes(&["page-one".into()], &budget)
                .unwrap_err()
                .code,
            BridgeErrorCode::Engine
        );
        assert_eq!(legacy.borrow().releases.len(), 1);
    }

    #[test]
    fn mixed_profiles_validate_every_document_before_any_stateful_task() {
        let (mut view, legacy) = execution();
        let modern = attach_modern_mock(&mut view);
        let (manifest, blobs) = mixed_fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        modern.borrow_mut().registration_error = Some(
            ViewEngineError::new(ViewEngineErrorCode::Execution, "invalid modern expression")
                .document_program_rejected(),
        );
        assert_eq!(
            view.render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &mixed_tasks(&manifest),
                &budget,
            )
            .unwrap_err()
            .code,
            BridgeErrorCode::Render
        );
        assert!(
            !view.is_faulted(),
            "ordinary proven static rejection preserves healthy realms"
        );
        for state in [&legacy, &modern] {
            let state = state.borrow();
            assert_eq!(state.registrations.len(), 1);
            assert!(state.renders.is_empty());
        }
    }

    #[test]
    fn mixed_profile_receipts_preserve_frontier_order() {
        let (mut view, legacy) = execution();
        let modern = attach_modern_mock(&mut view);
        let (manifest, blobs) = mixed_fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        let tasks = mixed_tasks(&manifest);
        let results = view
            .render_documents(&manifest, &templates(&manifest, &blobs), &tasks, &budget)
            .unwrap();
        assert_eq!(
            results.iter().map(|(id, _)| id).collect::<Vec<_>>(),
            tasks.iter().map(|task| &task.task_id).collect::<Vec<_>>()
        );
        for state in [&legacy, &modern] {
            let state = state.borrow();
            assert_eq!(state.registrations.len(), 1);
            assert_eq!(state.renders.len(), 1);
            assert!(!state.renders[0].tasks.is_empty());
        }
    }

    #[test]
    fn registered_empty_frontier_validates_and_warm_frontiers_reuse_one_program() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let resources = std::sync::Arc::new(blobs);
        let source = templates(&manifest, &resources);
        let budget = ViewExecutionBudget::default();
        view.prepare_verified_modules(&manifest, &resources, &budget)
            .unwrap();
        view.render_documents(&manifest, &source, &[], &budget)
            .unwrap();
        assert_eq!(
            state.borrow().registrations.len(),
            1,
            "startup must validate even with no tasks"
        );
        assert!(state.borrow().renders.is_empty());
        assert_eq!(view.metrics.frontier.document_registrations, 1);
        for value in [1, 2, 1] {
            let mut dynamic = tasks(&manifest);
            dynamic[0].data = json!({"value":value});
            view.render_documents(&manifest, &source, &dynamic, &budget)
                .unwrap();
            assert_eq!(view.metrics.frontier.registration_cache_hits, 1);
            assert_eq!(view.metrics.frontier.document_registrations, 0);
        }
        assert_eq!(state.borrow().registrations.len(), 1);
        assert_eq!(
            state.borrow().renders.len(),
            3,
            "registration never memoizes stateful results"
        );
    }

    #[test]
    fn registered_mixed_rejection_preserves_accepted_program_and_can_reregister_first_profile() {
        let (mut view, legacy) = execution();
        let modern = attach_modern_mock(&mut view);
        let (manifest, blobs) = mixed_fixture();
        let source = templates(&manifest, &blobs);
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        view.render_documents(&manifest, &source, &mixed_tasks(&manifest), &budget)
            .unwrap();
        legacy.borrow_mut().renders.clear();
        modern.borrow_mut().renders.clear();
        let mut changed = source.clone();
        for ast in changed.values_mut() {
            ast.nodes.extend(
                container_ir::parse_wxml("<!--different static program-->")
                    .unwrap()
                    .nodes,
            );
        }
        modern.borrow_mut().registration_error = Some(
            ViewEngineError::new(
                ViewEngineErrorCode::InvalidBatch,
                "rejected static candidate",
            )
            .document_program_rejected(),
        );
        assert!(view
            .render_documents(&manifest, &changed, &mixed_tasks(&manifest), &budget)
            .is_err());
        assert!(!view.is_faulted());
        assert!(legacy.borrow().renders.is_empty());
        assert!(
            modern.borrow().renders.is_empty(),
            "no profile may execute before all static preflight succeeds"
        );
        modern.borrow_mut().registration_error = None;
        view.render_documents(&manifest, &source, &mixed_tasks(&manifest), &budget)
            .unwrap();
        assert_eq!(
            legacy.borrow().registrations.len(),
            3,
            "accepted prior first profile must register again after its explicit replacement"
        );
        assert_eq!(
            modern.borrow().registrations.len(),
            2,
            "failed candidate never retired the prior second-profile handle"
        );
        assert_eq!(legacy.borrow().renders.len(), 1);
        assert_eq!(modern.borrow().renders.len(), 1);
    }

    #[test]
    fn registered_unexpected_native_failure_is_not_ordinary_static_rejection() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        state.borrow_mut().registration_error = Some(ViewEngineError::new(
            ViewEngineErrorCode::Execution,
            "untrusted native receipt",
        ));
        assert!(view
            .render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &tasks(&manifest),
                &budget
            )
            .is_err());
        assert!(view.is_faulted());
        assert!(state.borrow().renders.is_empty());
        let calls = state.borrow().registrations.len();
        assert!(view
            .render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &tasks(&manifest),
                &budget
            )
            .is_err());
        assert_eq!(
            state.borrow().registrations.len(),
            calls,
            "sticky fault cannot be revived by cached static input"
        );
    }

    #[test]
    fn registered_final_profile_cancellation_rejects_empty_and_nonempty_frontiers() {
        for empty in [true, false] {
            let (mut view, state) = execution();
            let (manifest, blobs) = fixture();
            let budget = ViewExecutionBudget::default();
            view.prepare_modules(&manifest, &blobs, &budget).unwrap();
            state.borrow_mut().cancel_after_registration =
                Some(std::sync::Arc::clone(&budget.cancellation));
            let dynamic = if empty { Vec::new() } else { tasks(&manifest) };
            let error = view
                .render_documents(&manifest, &templates(&manifest, &blobs), &dynamic, &budget)
                .unwrap_err();
            assert_eq!(error.code, BridgeErrorCode::Cancelled);
            assert!(view.is_faulted());
            assert_eq!(state.borrow().registrations.len(), 1);
            assert!(
                state.borrow().renders.is_empty(),
                "last registration must be checked even if no tasks run"
            );
            assert!(!view.metrics.frontier.succeeded);
        }
    }

    #[test]
    fn registered_mixed_cancellation_between_profiles_uses_same_budget_and_never_executes_tasks() {
        let (mut view, legacy) = execution();
        let modern = attach_modern_mock(&mut view);
        let (manifest, blobs) = mixed_fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        legacy.borrow_mut().cancel_after_registration =
            Some(std::sync::Arc::clone(&budget.cancellation));
        let error = view
            .render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &mixed_tasks(&manifest),
                &budget,
            )
            .unwrap_err();
        assert_eq!(error.code, BridgeErrorCode::Cancelled);
        assert!(view.is_faulted());
        assert_eq!(legacy.borrow().registrations.len(), 1);
        assert!(modern.borrow().registrations.is_empty());
        assert!(legacy.borrow().renders.is_empty());
        assert!(modern.borrow().renders.is_empty());
    }

    #[cfg(feature = "quickjs-native")]
    #[test]
    fn modern_only_program_never_allocates_a_legacy_realm() {
        let (mut manifest, blobs) = mixed_fixture();
        manifest
            .templates
            .retain(|template| template.id == "template:modern.wxml");
        manifest.view_scripts.clear();
        let mut view = ViewExecution::new(EngineKind::Quickjs).unwrap();
        assert!(view.engine.is_none());
        assert!(view.modern_engine.is_none());
        let budget = ViewExecutionBudget::new(Duration::from_secs(2));
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        assert!(view.engine.is_none());
        assert!(view.modern_engine.is_some());
        let document_templates = templates(&manifest, &blobs);
        view.render_documents(&manifest, &document_templates, &[], &budget)
            .unwrap();
        view.render_documents(&manifest, &document_templates, &tasks(&manifest), &budget)
            .unwrap();
        assert!(view.engine.is_none());
    }

    #[test]
    fn compiled_program_rechecks_every_blob_and_fingerprints_executable_identity() {
        let (mut view, state) = execution();
        let (mut manifest, mut blobs) = compiled_fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        assert_eq!(state.borrow().loads, 1);
        assert_eq!(view.compiled_documents.len(), manifest.templates.len());
        let digest = view.module_digest.clone();
        let declaration = manifest.view_compilation.as_ref().unwrap();
        let module_pointer = format!("sha256:{}", declaration.modules[0].executable_sha256);
        let source = blobs.remove(&module_pointer).unwrap();
        assert!(view.prepare_modules(&manifest, &blobs, &budget).is_err());
        blobs.insert(module_pointer.clone(), b"wrong executable".to_vec());
        assert!(view.prepare_modules(&manifest, &blobs, &budget).is_err());
        blobs.insert(module_pointer, source);
        let expression = declaration
            .documents
            .iter()
            .flat_map(|document| &document.expressions)
            .next()
            .unwrap();
        let expression_pointer = format!("sha256:{}", expression.executable_sha256);
        let source = blobs
            .insert(expression_pointer.clone(), b"wrong expression".to_vec())
            .unwrap();
        assert!(view.prepare_modules(&manifest, &blobs, &budget).is_err());
        blobs.insert(expression_pointer, source);
        assert_eq!(state.borrow().loads, 1);
        assert_eq!(view.module_digest, digest);
        let executable = b"module.exports={compiled:2};".to_vec();
        let sha = container_ir::hex_digest(&executable);
        manifest.view_compilation.as_mut().unwrap().modules[0].executable_sha256 = sha.clone();
        blobs.insert(format!("sha256:{sha}"), executable);
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        assert_eq!(state.borrow().loads, 2);
        assert_ne!(view.module_digest, digest);
    }

    fn templates(
        manifest: &ContainerManifestV1,
        blobs: &BTreeMap<String, Vec<u8>>,
    ) -> BTreeMap<String, WxmlAst> {
        manifest
            .templates
            .iter()
            .map(|template| {
                (
                    template.id.clone(),
                    container_ir::decode_wxml(&blobs[&template.wxml_ast]).unwrap(),
                )
            })
            .collect()
    }

    fn tasks(manifest: &ContainerManifestV1) -> Vec<ViewRenderTask> {
        let document = canonical_document(&manifest.templates[0].id).unwrap();
        ["page-one", "page-two"]
            .into_iter()
            .map(|scope| ViewRenderTask {
                task_id: format!("task:{scope}"),
                scope_id: scope.into(),
                document_id: document.into(),
                data: json!({"count":1}),
            })
            .collect()
    }

    fn receipt(task: &str, document: &str) -> ViewRenderResult {
        ViewRenderResult {
            attribute_sources: Vec::new(),
            task_id: task.into(),
            ast: json!({"version":1,"nodes":[{
                "kind":"text","value":task,"bindings":[],
                "lexicalOrigin":{"documentId":document}
            }]}),
        }
    }

    #[test]
    fn unchanged_verified_program_does_not_reload_or_drop_scope_leases() {
        let (mut view, state) = execution();
        let (mut manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        let tasks = tasks(&manifest);
        view.render_documents(&manifest, &templates(&manifest, &blobs), &tasks, &budget)
            .unwrap();
        manifest.view_scripts.reverse();
        for module in &mut manifest.view_scripts {
            module.dependencies.reverse();
        }
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        assert_eq!(state.borrow().loads, 1);
        assert_eq!(view.scope_leases.len(), 2);
    }

    #[test]
    fn changed_lexical_program_requires_prepare_and_only_then_replaces_scopes() {
        let (mut view, state) = execution();
        let (mut manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        view.render_documents(
            &manifest,
            &templates(&manifest, &blobs),
            &tasks(&manifest),
            &budget,
        )
        .unwrap();
        let module = manifest
            .view_scripts
            .iter()
            .find(|module| !module.id.contains('#'))
            .unwrap()
            .id
            .clone();
        manifest.templates[0]
            .wxs_modules
            .insert("newProgramAlias".into(), module);
        assert_eq!(
            view.render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &tasks(&manifest),
                &budget,
            )
            .unwrap_err()
            .code,
            BridgeErrorCode::ModuleLoad
        );
        assert_eq!(state.borrow().renders.len(), 1);
        assert_eq!(view.scope_leases.len(), 2);
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        assert_eq!(state.borrow().loads, 2);
        assert!(view.scope_leases.is_empty());
    }

    #[test]
    fn unchanged_digest_still_rejects_bad_or_missing_source_bytes() {
        let (mut view, state) = execution();
        let (manifest, mut blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        let pointer = format!("sha256:{}", manifest.view_scripts[0].sha256);
        let original = blobs
            .insert(pointer.clone(), b"wrong bytes".to_vec())
            .unwrap();
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &budget)
                .unwrap_err()
                .code,
            BridgeErrorCode::Render
        );
        blobs.remove(&pointer);
        assert!(view.prepare_modules(&manifest, &blobs, &budget).is_err());
        blobs.insert(pointer, original);
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        assert_eq!(state.borrow().loads, 1);
        assert!(view.poisoned.is_none());
    }

    #[test]
    fn module_graph_and_utf8_fail_before_native_load() {
        let (mut view, state) = execution();
        let (mut manifest, mut blobs) = fixture();
        manifest.view_scripts[0]
            .dependencies
            .push("wxs:missing.wxs".into());
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            BridgeErrorCode::InvalidManifest
        );
        manifest.view_scripts[0].dependencies.pop();
        let bytes = vec![0xff, 0xfe];
        let hash = container_ir::hex_digest(&bytes);
        manifest.view_scripts[0].sha256 = hash.clone();
        blobs.insert(format!("sha256:{hash}"), bytes);
        let error = view
            .prepare_modules(&manifest, &blobs, &ViewExecutionBudget::default())
            .unwrap_err();
        assert_eq!(error.code, BridgeErrorCode::Render);
        assert!(error.message.contains("UTF-8"));
        assert_eq!(state.borrow().loads, 0);
    }

    #[test]
    fn failed_module_candidate_preserves_last_program_and_leases() {
        let (mut view, state) = execution();
        let (mut manifest, mut blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        view.render_documents(
            &manifest,
            &templates(&manifest, &blobs),
            &tasks(&manifest),
            &budget,
        )
        .unwrap();
        let previous = view.module_digest.clone();
        let bytes = b"module.exports = {};".to_vec();
        let hash = container_ir::hex_digest(&bytes);
        manifest.view_scripts[0].sha256 = hash.clone();
        blobs.insert(format!("sha256:{hash}"), bytes);
        state.borrow_mut().load_error = Some(ViewEngineError::new(
            ViewEngineErrorCode::Module,
            "rejected candidate",
        ));
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &budget)
                .unwrap_err()
                .code,
            BridgeErrorCode::ModuleLoad
        );
        assert_eq!(view.module_digest, previous);
        assert_eq!(view.scope_leases.len(), 2);
        assert!(view.poisoned.is_none());
    }

    #[test]
    fn full_frontier_uses_one_batch_with_manifest_lexical_bindings() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        let mut documents = templates(&manifest, &blobs);
        for (id, ast) in documents.clone() {
            documents.insert(id.strip_prefix("template:").unwrap().into(), ast);
        }
        let tasks = tasks(&manifest);
        let result = view
            .render_documents(&manifest, &documents, &tasks, &budget)
            .unwrap();
        assert_eq!(
            result.iter().map(|(id, _)| id).collect::<Vec<_>>(),
            tasks.iter().map(|task| &task.task_id).collect::<Vec<_>>()
        );
        let state = state.borrow();
        assert_eq!(state.renders.len(), 1);
        assert_eq!(state.renders[0].tasks.len(), 2);
        assert_eq!(state.renders[0].documents.len(), manifest.templates.len());
        for document in &state.renders[0].documents {
            let declaration = manifest
                .templates
                .iter()
                .find(|template| {
                    template.id.strip_prefix("template:") == Some(document.document_id.as_str())
                })
                .unwrap();
            assert_eq!(document.bindings, declaration.wxs_modules);
        }
    }

    #[test]
    fn invalid_inputs_are_rejected_before_scope_registration_and_execution() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        let mut tasks = tasks(&manifest);
        tasks[1].task_id = tasks[0].task_id.clone();
        assert!(view
            .render_documents(&manifest, &templates(&manifest, &blobs), &tasks, &budget)
            .is_err());
        assert!(view.scope_leases.is_empty());
        assert!(state.borrow().renders.is_empty());
    }

    #[test]
    fn incomplete_or_invalid_receipt_poisons_without_exposing_partial_asts() {
        for kind in ["missing", "order", "provenance", "ast"] {
            let (mut view, state) = execution();
            let (manifest, blobs) = fixture();
            let budget = ViewExecutionBudget::default();
            let tasks = tasks(&manifest);
            view.prepare_modules(&manifest, &blobs, &budget).unwrap();
            let mut receipts = tasks
                .iter()
                .map(|task| receipt(&task.task_id, &task.document_id))
                .collect::<Vec<_>>();
            match kind {
                "missing" => {
                    receipts.pop();
                }
                "order" => receipts.reverse(),
                "provenance" => {
                    receipts[1].ast["nodes"][0]["lexicalOrigin"]["documentId"] =
                        json!("undeclared.wxml")
                }
                "ast" => receipts[1].ast["version"] = json!(999),
                _ => unreachable!(),
            }
            state.borrow_mut().receipts = Some(receipts);
            assert!(
                view.render_documents(&manifest, &templates(&manifest, &blobs), &tasks, &budget)
                    .is_err(),
                "{kind}"
            );
            assert_eq!(view.scope_leases.len(), 2);
            assert!(view.poisoned.is_some());
            assert_eq!(
                view.render_documents(&manifest, &templates(&manifest, &blobs), &tasks, &budget)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Engine
            );
            assert_eq!(state.borrow().renders.len(), 1);
        }
    }

    #[test]
    fn ordinary_execution_error_keeps_leases_for_explicit_cleanup_without_retry() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        state.borrow_mut().render_error = Some(ViewEngineError::new(
            ViewEngineErrorCode::Execution,
            "user exception",
        ));
        assert_eq!(
            view.render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &tasks(&manifest),
                &budget
            )
            .unwrap_err()
            .code,
            BridgeErrorCode::Render
        );
        assert_eq!(state.borrow().renders.len(), 1);
        assert!(view.poisoned.is_none());
        assert_eq!(view.scope_leases.len(), 2);
        view.release_scopes(&["page-one".into()], &budget).unwrap();
        assert_eq!(view.scope_leases, BTreeSet::from(["page-two".into()]));
    }

    #[test]
    fn interruption_preserves_native_error_and_requires_session_restart() {
        for (native_code, bridge_code) in [
            (ViewEngineErrorCode::Timeout, BridgeErrorCode::Timeout),
            (ViewEngineErrorCode::Cancelled, BridgeErrorCode::Cancelled),
        ] {
            let (mut view, state) = execution();
            let (manifest, blobs) = fixture();
            let budget = ViewExecutionBudget::default();
            view.prepare_modules(&manifest, &blobs, &budget).unwrap();
            state.borrow_mut().render_error =
                Some(ViewEngineError::new(native_code, "stopped").with_stack("native-stack"));
            let error = view
                .render_documents(
                    &manifest,
                    &templates(&manifest, &blobs),
                    &tasks(&manifest),
                    &budget,
                )
                .unwrap_err();
            assert_eq!(error.code, bridge_code);
            assert!(error.message.contains(native_code.as_str()));
            assert!(error.message.contains("native-stack"));
            assert_eq!(
                view.release_scopes(&["page-one".into()], &budget)
                    .unwrap_err()
                    .code,
                BridgeErrorCode::Engine
            );
            assert!(state.borrow().releases.is_empty());
            assert_eq!(view.scope_leases.len(), 2);
        }
    }

    #[test]
    fn typed_view_interruption_revokes_old_frame_without_backgrounding_appservice() {
        use crate::{ExternalFrameRecoveryExpected, Session, SessionConfig};
        use container_core::{LifecycleEvent, LifecycleState, TimerKind};
        use container_render_skia::{PageRenderMode, Rect, RenderFrame, RenderNode, Renderer};

        let (mut view, state) = execution();
        let (mut manifest, blobs) = fixture();
        #[cfg(feature = "quickjs-native")]
        const APP_SOURCE: &str = "App({ticks:0,hides:0,onHide(){this.hides++}});setTimeout(()=>{getApp().ticks++},0);exports.inspect=()=>({ticks:getApp().ticks,hides:getApp().hides});";
        #[cfg(feature = "quickjs-native")]
        {
            manifest
                .modules
                .iter_mut()
                .find(|module| module.id == "module:app.js")
                .unwrap()
                .sha256 = container_ir::hex_digest(APP_SOURCE.as_bytes());
        }
        manifest.refresh_integrity().unwrap();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();

        let mut session = Session::new(
            manifest.clone(),
            SessionConfig {
                page_render_mode: PageRenderMode::ExternalFrame,
                host: crate::HostMetadata {
                    window_width: 375,
                    window_height: 667,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        session.prepare_engine_environment().unwrap();
        #[cfg(feature = "quickjs-native")]
        {
            session
                .load_modules_value(&json!([{"id":"module:app.js","source":APP_SOURCE}]))
                .unwrap();
            let app = session.loaded_modules["module:app.js"].module_id;
            assert_eq!(
                session
                    .call_engine(
                        container_core::CallTarget::Module {
                            id: app,
                            export: "inspect".into()
                        },
                        vec![]
                    )
                    .unwrap()[0],
                json!({"ticks":0,"hides":0})
            );
        }
        session.initialized = true;
        session
            .app_service
            .dispatch_lifecycle(LifecycleEvent::Launch)
            .unwrap();
        let route = "pages/home/index";
        let page = session.app_service.push_page(route).unwrap();
        let viewport = Rect {
            x: 0.0,
            y: 0.0,
            width: session.config.host.window_width as f32,
            height: session.config.host.window_height as f32,
        };
        session
            .skia_backend
            .renderer
            .ensure_mut()
            .commit(RenderFrame {
                frame_id: 1,
                viewport,
                root: RenderNode::new("root", viewport),
                images: Default::default(),
            })
            .unwrap();
        session.observer_frame_page = Some(page);
        session.observer_frame_valid = true;
        session.presented_revision = Some(1);
        session.view.last_frame_id = Some(1);
        session.record_last_frame_input(Some(crate::BrowserPageInput {
            page_id: page,
            route_path: route.into(),
            template_revision: session.view.template_revision,
            viewport,
        }));
        session.install_skia_frame_authority();
        assert!(session.is_current_frame_presented());
        let expected = ExternalFrameRecoveryExpected {
            session_id: session.config.session_id.clone(),
            page_id: page.0.to_string(),
            route_path: route.into(),
            viewport,
            renderer_profile: container_ir::RendererProfile::Skia,
            template_revision: session.view.template_revision.to_string(),
            render_revision: "1".into(),
            input_lifetime_revision: session.input_lifetime_revision.unwrap().to_string(),
        };
        let timer = session.app_service.schedule_timer(
            TimerKind::Timeout,
            10,
            0,
            Some("still-live".into()),
        );
        let lifecycle = session.app_service.lifecycle().state();
        let page_before = session.app_service.pages().current().unwrap().clone();

        state.borrow_mut().render_error = Some(
            ViewEngineError::new(
                ViewEngineErrorCode::Timeout,
                "deterministic interrupted frontier",
            )
            .with_stack("fixture.view.js:7"),
        );
        let error = view
            .render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &tasks(&manifest),
                &budget,
            )
            .unwrap_err();
        assert_eq!(error.code, BridgeErrorCode::Timeout);
        session.view_execution.replace(view);

        let health = session.execution_health();
        assert!(health.requires_restart);
        assert!(health.app_service_fault.is_none());
        let fault = health.view_fault.unwrap();
        assert_eq!(fault.domain, crate::ExecutionFaultDomain::View);
        assert_eq!(fault.code, "ERR_TIMEOUT");
        assert_eq!(fault.stack.as_deref(), Some("fixture.view.js:7"));
        assert!(
            session.requires_dev_restart(),
            "even an unchanged pack must restart a poisoned View"
        );
        assert!(!session.is_current_frame_presented());
        assert!(session.last_frame_input(1).is_none());
        let request = container_bridge::BridgeEnvelope::event(
            session.config.session_id.clone(),
            container_bridge::op::EVENT_BATCH,
            json!({"events":[]}),
        );
        let events_before = session.view.event_count;
        assert_eq!(
            session.handle_event_batch(&request).unwrap_err().code,
            BridgeErrorCode::Cancelled
        );
        assert_eq!(session.view.event_count, events_before);
        assert!(session.acknowledge_presentation(1).is_err());
        assert!(session.recover_external_frame(&expected).is_err());
        // Late receipts, transport errors and cleanup cannot rewrite the cause.
        assert_eq!(session.execution_health().view_fault.unwrap(), fault);

        session.ended_touch_contacts.push_back(99);
        let lifetime = session.input_lifetime_revision;
        assert!(session.retire_faulted_view_authority());
        assert!(!session.retire_faulted_view_authority());
        assert_eq!(
            session.input_lifetime_revision,
            lifetime.and_then(|value| value.checked_add(1))
        );
        assert!(session.ended_touch_contacts.is_empty());
        assert!(!session.observer_frame_valid);
        assert!(session.presented_revision.is_none());
        assert!(
            session.renderer().last_frame().is_some(),
            "diagnostic pixels/scene remain available"
        );
        assert_eq!(
            session.app_service.lifecycle().state(),
            LifecycleState::Active
        );
        assert_eq!(session.app_service.lifecycle().state(), lifecycle);
        assert_eq!(session.app_service.pages().current(), Some(&page_before));
        let now_ns = u64::try_from(
            crate::SystemTime::now()
                .duration_since(crate::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        )
        .unwrap();
        let timers = session.poll_timers(now_ns.saturating_add(10_000_000));
        assert!(
            timers.messages.iter().any(|message| message
                .payload
                .get("type")
                .and_then(serde_json::Value::as_str)
                == Some("timer")),
            "healthy AppService scheduling must continue: {timers:?}"
        );
        assert!(!session.app_service.cancel_timer(timer));
        #[cfg(feature = "quickjs-native")]
        {
            let app = session.loaded_modules["module:app.js"].module_id;
            assert_eq!(
                session
                    .call_engine(
                        container_core::CallTarget::Module {
                            id: app,
                            export: "inspect".into()
                        },
                        vec![]
                    )
                    .unwrap()[0],
                json!({"ticks":1,"hides":0}),
                "real AppService timer remains live and no onHide is synthesized"
            );
        }
    }

    #[test]
    fn final_poisoned_retirement_disposes_both_profiles_without_guest_release_or_fault_rewrite() {
        for kind in [EngineKind::Quickjs, EngineKind::V8] {
            let (mut view, legacy) = execution();
            view.engine_kind = kind;
            let (manifest, blobs) = fixture();
            let budget = ViewExecutionBudget::default();
            view.prepare_modules(&manifest, &blobs, &budget).unwrap();
            view.render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &tasks(&manifest),
                &budget,
            )
            .unwrap();
            let modern = attach_modern_mock(&mut view);
            assert!(!view.retire_poisoned(), "healthy ownership needs an ACK");
            assert!(!view.scope_leases.is_empty());
            assert_eq!(legacy.borrow().disposals, 0);
            assert_eq!(modern.borrow().disposals, 0);
            legacy.borrow_mut().render_error = Some(
                ViewEngineError::new(ViewEngineErrorCode::Timeout, "old View interrupted")
                    .with_stack("retired.view.js:7"),
            );
            assert!(view
                .render_documents(
                    &manifest,
                    &templates(&manifest, &blobs),
                    &tasks(&manifest),
                    &budget,
                )
                .is_err());
            let fault = view.fault();
            let witness = view.first_fault.clone();
            let metrics = view.metrics();
            let operations = view.operation_sequence;
            let renders = legacy.borrow().renders.len();
            assert!(witness.is_some());
            assert!(view.retire_poisoned());
            assert!(view.retire_poisoned(), "final invalidation is idempotent");
            assert!(view.engine.is_none());
            assert!(view.modern_engine.is_none());
            assert!(view.scope_leases.is_empty());
            assert!(view.compiled_documents.is_empty());
            assert!(view.registered_documents.iter().all(Option::is_none));
            assert_eq!(view.fault(), fault);
            assert_eq!(view.first_fault, witness);
            assert_eq!(view.metrics(), metrics);
            assert_eq!(view.operation_sequence, operations);
            assert!(
                view.release_scopes(&["page-one".into()], &budget).is_err(),
                "ordinary cleanup still refuses a poisoned realm"
            );
            assert!(legacy.borrow().releases.is_empty());
            assert!(modern.borrow().releases.is_empty());
            assert_eq!(legacy.borrow().renders.len(), renders);
            drop(view);
            assert_eq!(legacy.borrow().disposals, 1);
            assert_eq!(modern.borrow().disposals, 1);
        }
    }

    #[test]
    fn final_retirement_of_a_healthy_view_still_requires_a_complete_release_ack() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        view.render_documents(
            &manifest,
            &templates(&manifest, &blobs),
            &tasks(&manifest),
            &budget,
        )
        .unwrap();
        state.borrow_mut().release_error = Some(ViewEngineError::new(
            ViewEngineErrorCode::InvalidBatch,
            "healthy final release omitted its ACK",
        ));
        let mut manifest = manifest;
        manifest.refresh_integrity().unwrap();
        let mut session = crate::Session::new(manifest, crate::SessionConfig::default()).unwrap();
        session.view_execution.replace(view);
        let error = session
            .retire_page_components(container_core::PageId(1))
            .unwrap_err();
        assert!(error
            .message
            .contains("healthy final release omitted its ACK"));
        assert_eq!(state.borrow().releases, vec![vec!["page:1".to_owned()]]);
        assert_eq!(state.borrow().disposals, 0);
        assert_eq!(session.view_execution.borrow().scope_leases.len(), 2);
        assert!(session.view_execution_is_faulted());
        drop(session);
        assert_eq!(state.borrow().disposals, 1);
    }

    #[test]
    fn cleanup_failure_retains_every_lease_and_blocks_further_turns() {
        let (mut view, state) = execution();
        let (manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        view.render_documents(
            &manifest,
            &templates(&manifest, &blobs),
            &tasks(&manifest),
            &budget,
        )
        .unwrap();
        state.borrow_mut().release_error = Some(ViewEngineError::new(
            ViewEngineErrorCode::Execution,
            "partial cleanup is unacknowledged",
        ));
        assert!(view
            .release_scopes(&["page-one".into(), "page-two".into()], &budget)
            .is_err());
        assert_eq!(view.scope_leases.len(), 2);
        assert!(view.prepare_modules(&manifest, &blobs, &budget).is_err());
        assert_eq!(state.borrow().loads, 1);
        drop(view);
        assert_eq!(state.borrow().disposals, 1);
    }

    #[test]
    fn unavailable_native_view_never_renders_or_substitutes_an_engine() {
        let mut view = ViewExecution {
            engine: None,
            modern_engine: None,
            pending_empty_legacy: false,
            provider_factory: None,
            engine_kind: EngineKind::Quickjs,
            provider_available: false,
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
        };
        let (mut manifest, blobs) = fixture();
        let budget = ViewExecutionBudget::default();
        assert!(!view.is_available());
        assert_eq!(
            view.prepare_modules(&manifest, &blobs, &budget)
                .unwrap_err()
                .code,
            BridgeErrorCode::Engine
        );
        manifest.view_scripts.clear();
        for template in &mut manifest.templates {
            template.wxs_modules.clear();
        }
        view.prepare_modules(&manifest, &blobs, &budget).unwrap();
        assert_eq!(
            view.render_documents(
                &manifest,
                &templates(&manifest, &blobs),
                &tasks(&manifest),
                &budget
            )
            .unwrap_err()
            .code,
            BridgeErrorCode::Engine
        );
    }

    #[cfg(not(feature = "v8-native"))]
    #[test]
    fn v8_without_native_feature_fails_during_construction() {
        assert_eq!(
            ViewExecution::new(EngineKind::V8).unwrap_err().code,
            ViewEngineErrorCode::Unavailable
        );
    }

    #[test]
    fn drop_always_disposes_the_owned_provider() {
        let (view, state) = execution();
        drop(view);
        assert_eq!(state.borrow().disposals, 1);
    }
