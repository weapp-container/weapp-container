    use super::*;
    use std::path::Path;

    // Real Session/engine/Skia scheduling and real pipe backpressure, but no
    // native window, presentation ACK or UI evidence is claimed by this test.
    #[cfg(feature = "conformance-observation")]
    #[test]
    fn actual_owner_session_pumps_while_stdout_pipe_is_backpressured() {
        use std::os::fd::{FromRawFd, OwnedFd};
        use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
        for engine in [
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs,
            #[cfg(feature = "v8-native")]
            EngineKind::V8,
        ] {
            let pack = Pack::read(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../conformance/recipes/fixtures/issue1058"),
            )
            .unwrap();
            let mut native =
                NativeSession::new(pack, engine, "backpressure-no-window".into(), 375, 667)
                    .unwrap();
            #[cfg(target_os = "linux")]
            native.pump(1).unwrap();
            let mut fds = [-1; 2];
            assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
            let reader = unsafe { OwnedFd::from_raw_fd(fds[0]) };
            let mut output =
                crate::method_output::Output::new(unsafe { OwnedFd::from_raw_fd(fds[1]) }).unwrap();
            output
                .enqueue(
                    &json!({"inspect":"x".repeat(512 * 1024)}),
                    Instant::now() + Duration::from_millis(150),
                )
                .unwrap();
            let before = native.owner_pump_sequence;
            let mut reports = Vec::new();
            while !output.is_idle() {
                let now_ns = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
                    .min(u64::MAX as u128) as u64;
                native.pump(now_ns).unwrap();
                reports.extend(output.poll());
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(native.owner_pump_sequence > before + 5);
            assert!(
                !native.stable(),
                "without a window no presentation may be accepted"
            );
            assert_eq!(reports.len(), 1);
            assert!(reports[0].result.is_err());
            assert!(
                reports[0].bytes_written.unwrap() > 0
                    && reports[0].bytes_written.unwrap() < 512 * 1024
            );
            assert!(output.finish().is_err());
            native.host.unload();
            assert!(!native.host.has_session());
            drop(reader);
        }
    }

    #[cfg(feature = "accepted-frame-observation")]
    #[test]
    fn accepted_frame_observer_rejects_unpresented_reads_and_metadata_engine_swaps() {
        for engine in [
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs,
            #[cfg(feature = "v8-native")]
            EngineKind::V8,
        ] {
            let pack = Pack::read(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../conformance/recipes/fixtures/issue1058"),
            )
            .unwrap();
            let mut native = NativeSession::new_with_render_mode(
                pack,
                engine,
                "observer-unpresented-local".into(),
                375,
                667,
                PageRenderMode::Raster,
            )
            .unwrap();
            native.pump(1).unwrap();
            let transcript = native.transcript();
            let revision = native.host.render_revision();
            let frame = serde_json::to_vec(
                native
                    .host
                    .accepted_page_observation()
                    .unwrap()
                    .unwrap()
                    .frame,
            )
            .unwrap();
            assert!(!native.stable());
            let capabilities = json!({"id":1,"op":"accepted-frame.capabilities.v1","version":1});
            let observation = json!({"id":2,"op":"accepted-frame.observe.v1","version":1,
                "route":native.route().unwrap(),"target":{"query":{"selector":"*"}},"fields":["computed.display"]});
            assert!(
                native
                    .accepted_frame_capabilities(&capabilities)
                    .unwrap_err()
                    .to_string()
                    .contains("presentation")
            );
            assert!(
                native
                    .accepted_frame_observe(&observation)
                    .unwrap_err()
                    .to_string()
                    .contains("presentation")
            );
            assert_eq!(native.transcript(), transcript);
            assert_eq!(native.host.render_revision(), revision);
            assert_eq!(
                serde_json::to_vec(
                    native
                        .host
                        .accepted_page_observation()
                        .unwrap()
                        .unwrap()
                        .frame
                )
                .unwrap(),
                frame
            );
            #[cfg(feature = "accepted-frame-node-input")]
            {
                assert!(native
                    .node_capabilities(
                        &json!({"id":3,"op":"accepted-frame.nodes.capabilities.v1","version":1})
                    )
                    .is_err());
                assert!(native.acquire_nodes(&json!({"id":4,"op":"accepted-frame.nodes.acquire.v1","version":1,
                    "route":native.route().unwrap(),"target":{"query":{"selector":"*"}},"selection":"first"})).is_err());
                assert!(native
                    .tap_node(
                        &json!({"id":5,"op":"accepted-frame.nodes.tap.v1","version":1,
                    "route":native.route().unwrap(),"node":null})
                    )
                    .is_err());
                assert_eq!(native.transcript(), transcript);
                assert_eq!(native.action_sequence, 0);
                assert_eq!(native.required_pump_sequence, 0);
            }
            assert_eq!(native.acknowledged_revision, 0);
            assert_eq!(native.accepted_frame_binding().unwrap(), engine);
            native.engine = match engine {
                EngineKind::Quickjs => EngineKind::V8,
                EngineKind::V8 => EngineKind::Quickjs,
            };
            assert!(native.accepted_frame_binding().is_err());
            native.engine = engine;
            native.session_id = "substituted-session".into();
            assert!(native.accepted_frame_binding().is_err());
            native.host.unload();
            assert!(!native.host.has_session());
        }
    }

    #[cfg(feature = "accepted-frame-node-input")]
    #[test]
    fn failed_actual_node_dispatch_retires_frame_without_action_or_success_completion() {
        for engine in [
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs,
            #[cfg(feature = "v8-native")]
            EngineKind::V8,
        ] {
            let pack = Pack::read(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../conformance/recipes/fixtures/issue1058"),
            )
            .unwrap();
            let mut native = NativeSession::new_with_render_mode(
                pack,
                engine,
                "node-dispatch-failure-no-window".into(),
                375,
                667,
                PageRenderMode::Raster,
            )
            .unwrap();
            native.pump(1).unwrap();
            assert!(native.rendered.is_some());
            assert!(!native.stable());
            // Genuine dispatcher payload rejection in a local raster Session.
            // This exercises the failure publication boundary, without an ACK
            // bypass or a claim about native-window or post-effect failures.
            let result = native.dispatch(
                op::EVENT_BATCH,
                json!({"events":"invalid-local-negative-fixture"}),
            );
            let original = result.as_ref().unwrap_err().to_string();
            assert!(original.contains("event.batch payload"));
            let next_action = native.action_sequence + 1;
            let next_pump = native.owner_pump_sequence + 1;
            let error = native
                .finish_node_dispatch(result, next_action, next_pump)
                .unwrap_err();
            assert_eq!(error.to_string(), original);
            assert_eq!(native.action_sequence, 0);
            assert_eq!(native.required_pump_sequence, next_pump);
            assert!(native.rendered.is_none());
            assert!(native.completion().is_err());
            assert_eq!(native.acknowledged_revision, 0);
            native.host.unload();
            assert!(!native.host.has_session());
        }
    }

    #[test]
    fn loaded_native_runtime_cannot_query_or_tap_before_window_presentation() {
        for engine in [
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs,
            #[cfg(feature = "v8-native")]
            EngineKind::V8,
        ] {
            let pack = Pack::read(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../conformance/recipes/fixtures/issue1058"),
            )
            .unwrap();
            let mut native =
                NativeSession::new(pack, engine, "unpresented-test".into(), 375, 667).unwrap();
            assert_eq!(native.route().unwrap(), "pages/home/index");
            assert!(!native.stable());
            #[cfg(target_os = "linux")]
            {
                native.pump(1).unwrap();
                assert_eq!(
                    native.host.session().unwrap().page_render_mode(),
                    PageRenderMode::Raster
                );
                assert_eq!(native.host.renderer_backend().unwrap(), "software-fallback");
                assert!(!native.host.has_gpu_surface().unwrap());
                assert_eq!(
                    native.host.session().unwrap().raster_presentation_policy(),
                    container_runtime::RasterPresentationPolicy::ExplicitDev
                );
                assert!(!native.host.session().unwrap().is_current_frame_presented());
                assert!(native.acknowledge(native.host.render_revision()).is_err());
                assert!(!native.host.session().unwrap().is_current_frame_presented());
                assert!(!native.stable());
                assert!(
                    native
                        .startup(&json!({"kind":"native-window","host":"linux"}), true, false)
                        .is_err()
                );
                assert!(native.current_page().is_err());
                assert!(native.completion().is_err());
            }
            assert!(
                native
                    .checkpoint("before", &[observation::Query::flat("#builtin")])
                    .is_err()
            );
            assert!(
                native
                    .query(&observation::Query::flat("#builtin"), true)
                    .is_err()
            );
            assert!(native.tap(&observation::Query::flat("#increment")).is_err());
            native.host.unload();
        }
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn failed_actual_runtime_submission_keeps_guest_state_and_all_observations_pending() {
        for engine in [
            #[cfg(feature = "quickjs-native")]
            EngineKind::Quickjs,
            #[cfg(feature = "v8-native")]
            EngineKind::V8,
        ] {
            let pack = Pack::read(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../conformance/recipes/fixtures/issue1058"),
            )
            .unwrap();
            let mut native =
                NativeSession::new(pack, engine, "failed-submit-no-window".into(), 375, 667)
                    .unwrap();
            native.pump(1).unwrap();
            let snapshot = native.host.render_snapshot().unwrap();
            let revision = native.host.render_revision();
            let data = native
                .host
                .session()
                .unwrap()
                .app_service()
                .pages()
                .current()
                .unwrap()
                .data
                .clone();
            let transcript = native.transcript();
            let mut owner = crate::software_owner::SoftwarePublicationOwner::new(
                "negative-unit-no-window".into(),
            );
            let target = owner
                .prepare(
                    native.session_id.clone(),
                    snapshot.frame_id,
                    revision,
                    (375, 667),
                    (snapshot.width, snapshot.height),
                )
                .unwrap();
            let failure = crate::software_owner::submit_raster_publication(
                &mut owner,
                native.host.session_mut().unwrap(),
                target,
                || Err("injected submit failure; no native window exists".into()),
            );
            assert!(failure.is_err());
            let session = native.host.session().unwrap();
            assert!(session.current_dev_raster_presentation_ticket().is_none());
            assert!(!session.is_current_frame_presented());
            assert_eq!(session.app_service().pages().current().unwrap().data, data);
            assert_eq!(native.transcript(), transcript);
            assert!(!native.stable());
            assert!(native.completion().is_err());
            assert!(native.current_page().is_err());
            assert!(
                native
                    .query(&observation::Query::flat("#builtin"), true)
                    .is_err()
            );
            assert!(
                native
                    .checkpoint("failed", &[observation::Query::flat("#builtin")])
                    .is_err()
            );
            assert!(native.tap(&observation::Query::flat("#increment")).is_err());
            native.host.unload();
            assert!(!native.host.has_session());
        }
    }
