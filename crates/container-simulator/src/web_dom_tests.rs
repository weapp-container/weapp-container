    use super::*;
    use crate::web::{
        preview::{MAX_PREVIEWS, PREVIEW_LEASE},
        PreviewRequest, WebSurface, MAX_FRAME_CACHE_BYTES,
    };
    use std::time::{Duration, Instant};

    fn request(client: &str, op: &str, epoch: Option<&str>) -> PreviewRequest {
        PreviewRequest {
            version: "1.0".into(),
            request_id: format!("{client}-{op}"),
            client_id: client.into(),
            op: op.into(),
            epoch: epoch.map(str::to_owned),
        }
    }

    fn render(revision: &str) -> crate::BrowserRenderRequest {
        crate::BrowserRenderRequest {
            version: "1.0".into(),
            revision: revision.into(),
            render: json!({"templateId":"template:pages/home/index.wxml","useSessionResources":true,"styleIds":["style:app.wxss"],"viewport":{"x":0.0,"y":0.0,"width":375.0,"height":667.0}}),
        }
    }

    fn setup() -> (WebSurface, WebSurfaceHandle) {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.configure_browser_view();
        handle
            .set_renderer_profile(RendererProfile::WebView)
            .unwrap();
        handle
            .set_browser_view_request("session", &render("1"))
            .unwrap();
        (surface, handle)
    }

    fn connected_streams(surface: &WebSurface) -> (std::net::TcpStream, std::net::TcpStream) {
        let client = std::net::TcpStream::connect(surface.local_addr()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match surface.listener.accept() {
                Ok((server, _)) => return (client, server),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        Instant::now() < deadline,
                        "test connection was not accepted"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("test connection failed: {error}"),
            }
        }
    }

    fn connect(handle: &WebSurfaceHandle, client: &str) {
        let request = request(client, "connect", None);
        let retire = handle.preview_transfer_required(&request).unwrap();
        handle.commit_preview_request(&request, retire).unwrap();
        handle
            .set_browser_view_request("session", &render("1"))
            .unwrap();
    }

    #[test]
    fn final_presentation_control_checks_live_expiry_and_request_authority() {
        for expire in [false, true] {
            let (_surface, handle) = setup();
            connect(&handle, "owner");
            let epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
            let control = handle
                .capture_presentation_control(&json!({
                    "preview":{"clientId":"owner","epoch":epoch,"requestRevision":"1"}
                }))
                .unwrap();
            if expire {
                handle
                    .shared
                    .lock()
                    .unwrap()
                    .preview
                    .clients
                    .get_mut("owner")
                    .unwrap()
                    .last_seen = Instant::now() - PREVIEW_LEASE - Duration::from_millis(1);
            } else {
                // Same preview epoch and no transport publication: a desired
                // DOM request alone still supersedes the captured authority.
                handle
                    .set_browser_view_request("session", &render("2"))
                    .unwrap();
            }
            let before = handle.presentation();
            let result = handle
                .prepare_presentation(json!({"revision":2}))
                .unwrap()
                .validate_control(&control);
            assert!(result.is_err());
            drop(result);
            assert_eq!(handle.presentation(), before);
        }
    }

    fn prepare(handle: &WebSurfaceHandle, client: &str) -> QueuedBridgeRequest {
        let shared = handle.shared.lock().unwrap();
        QueuedBridgeRequest::parse(&serde_json::to_vec(&json!({
            "sessionId":"session","op":"view.prepare",
            "preview":{"clientId":client,"epoch":shared.preview.epoch.to_string(),"requestRevision":shared.dom.request.as_ref().unwrap()["revision"]},
            "payload":{"surfaceGeneration":shared.dom.generation.to_string(),"render":shared.dom.request.as_ref().unwrap()["render"]}
        })).unwrap()).unwrap()
    }

    fn submission(
        handle: &WebSurfaceHandle,
        presentation: u64,
        bytes: &[u8],
    ) -> (PresentationKey, Value) {
        let shared = handle.shared.lock().unwrap();
        let key = PresentationKey {
            session_id: shared.dom.session_id.clone(),
            page_id: 1,
            document_revision: presentation,
            presentation_revision: presentation,
            surface_generation: shared.dom.generation,
            profile: RendererProfile::WebView,
        };
        let document = ViewDocument {
            version: "1.0".into(),
            session_id: key.session_id.clone(),
            page_id: 1,
            revision: presentation,
            route_path: "pages/home/index".into(),
            profile: RendererProfile::WebView,
            nodes: vec![],
            style_roots: vec![],
            styles: vec![],
            resources: vec![container_ir::Asset {
                path: "image.png".into(),
                sha256: container_ir::hex_digest(bytes),
                mime: "image/png".into(),
                size: bytes.len() as u64,
            }],
        };
        (
            key.clone(),
            json!({"version":"1.0","key":key,"viewport":{"width":375,"height":667},"document":document}),
        )
    }

    #[test]
    fn configured_capability_does_not_activate_unloaded_dom_mode() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.configure_browser_view();
        assert_eq!(
            handle.shared.lock().unwrap().state_value()["webRenderer"],
            "pending"
        );
        handle
            .set_renderer_profile(RendererProfile::WebView)
            .unwrap();
        assert_eq!(
            handle.shared.lock().unwrap().state_value()["webRenderer"],
            "webview"
        );
    }

    #[test]
    fn primary_claim_reconnect_and_authority_publication_fence_queued_work() {
        let (_surface, handle) = setup();
        let first = request("first", "connect", None);
        assert!(handle.preview_transfer_required(&first).unwrap());
        assert!(handle.commit_preview_request(&first, false).is_err());
        handle.commit_preview_request(&first, true).unwrap();
        // Receipt precedes the owner-published request; old authority is inert.
        assert!(handle
            .validate_preview_request(&prepare(&handle, "first"))
            .is_err());
        handle
            .set_browser_view_request("session", &render("1"))
            .unwrap();
        let queued = prepare(&handle, "first");
        handle.validate_preview_request(&queued).unwrap();
        connect(&handle, "mirror");
        assert!(handle
            .validate_preview_request(&prepare(&handle, "mirror"))
            .is_err());
        let epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
        let claim = request("mirror", "claim", Some(&epoch));
        assert!(handle.preview_transfer_required(&claim).unwrap());
        handle.commit_preview_request(&claim, true).unwrap();
        assert!(handle.validate_preview_request(&queued).is_err());
        handle
            .set_browser_view_request("session", &render("1"))
            .unwrap();
        let reconnected = prepare(&handle, "mirror");
        let reconnect = request("mirror", "connect", None);
        assert!(handle.preview_transfer_required(&reconnect).unwrap());
        assert!(handle.commit_preview_request(&reconnect, false).is_err());
        handle.commit_preview_request(&reconnect, true).unwrap();
        assert!(handle.validate_preview_request(&reconnected).is_err());
        let inspector = QueuedBridgeRequest::parse(
            br#"{"op":"api.call","payload":{"name":"getSystemInfoSync"}}"#,
        )
        .unwrap();
        handle.validate_preview_request(&inspector).unwrap();
    }

    #[test]
    fn prepare_revision_is_immutable_and_distinguishes_identical_render_requests() {
        let (_surface, handle) = setup();
        connect(&handle, "first");
        let queued = prepare(&handle, "first");
        let mut mutated = render("1");
        mutated.render["viewport"]["width"] = 400.into();
        assert!(handle
            .set_browser_view_request("session", &mutated)
            .is_err());
        handle
            .set_browser_view_request("session", &render("2"))
            .unwrap();
        assert!(handle.validate_preview_request(&queued).is_err());
        handle
            .validate_preview_request(&prepare(&handle, "first"))
            .unwrap();
        assert!(handle
            .set_browser_view_request("session", &render("1"))
            .is_err());
    }

    #[test]
    fn browser_coordinate_roundtrip_preserves_render_authority_without_relaxing_other_fields() {
        let (_surface, handle) = setup();
        connect(&handle, "owner");
        let original = prepare(&handle, "owner");
        let mut wire: Value = serde_json::from_slice(&original.body).unwrap();
        wire["payload"]["render"]["viewport"] = json!({"x":0,"y":0,"width":375,"height":667});
        assert_ne!(
            wire["payload"]["render"],
            render("1").render,
            "serde_json distinguishes float and integer storage"
        );
        let serialized = serde_json::to_vec(&wire).unwrap();
        handle
            .validate_preview_request(&QueuedBridgeRequest::parse(&serialized).unwrap())
            .unwrap();
        for (field, value) in [
            ("templateId", json!("template:other.wxml")),
            ("styleIds", json!([])),
            ("useSessionResources", json!(false)),
            ("extra", json!(true)),
        ] {
            let mut changed = wire.clone();
            changed["payload"]["render"][field] = value;
            assert!(
                handle
                    .validate_preview_request(
                        &QueuedBridgeRequest::parse(&serde_json::to_vec(&changed).unwrap())
                            .unwrap()
                    )
                    .is_err(),
                "{field} cannot change"
            );
        }
        for (field, value) in [
            ("x", json!(0.001)),
            ("width", json!(375.00000001)),
            ("height", json!("667")),
            ("extra", json!(0)),
        ] {
            let mut changed = wire.clone();
            changed["payload"]["render"]["viewport"][field] = value;
            assert!(
                handle
                    .validate_preview_request(
                        &QueuedBridgeRequest::parse(&serde_json::to_vec(&changed).unwrap())
                            .unwrap()
                    )
                    .is_err(),
                "viewport {field} cannot change"
            );
        }
        {
            let mut changed = wire.clone();
            changed["payload"]["surfaceGeneration"] = json!("999");
            assert!(handle
                .validate_preview_request(
                    &QueuedBridgeRequest::parse(&serde_json::to_vec(&changed).unwrap()).unwrap()
                )
                .is_err());
        }
        let mut changed = wire;
        changed["preview"]["requestRevision"] = json!("999");
        assert!(handle
            .validate_preview_request(
                &QueuedBridgeRequest::parse(&serde_json::to_vec(&changed).unwrap()).unwrap()
            )
            .is_err());
    }

    #[test]
    fn renderer_state_stays_pending_until_a_profile_or_actual_frame_exists() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.configure_browser_view();
        {
            let mut shared = handle.shared.lock().unwrap();
            shared
                .renderer_assets
                .insert("/renderer-assets/capability".into(), Arc::new(vec![1]));
            assert_eq!(
                shared.state_value()["webRenderer"],
                "pending",
                "installed CanvasKit capability cannot choose an auto route"
            );
        }
        handle.set_renderer_profile(RendererProfile::Skia).unwrap();
        assert_eq!(handle.state()["webRenderer"], "canvaskit");
        handle
            .set_renderer_profile(RendererProfile::WebView)
            .unwrap();
        assert_eq!(handle.state()["webRenderer"], "webview");
        let legacy = WebSurface::localhost(0).unwrap();
        assert_eq!(legacy.handle().state()["webRenderer"], "pending");
        legacy
            .handle()
            .set_snapshot(json!({"width":1,"height":1,"pixels":[0,0,0,255]}));
        assert_eq!(legacy.handle().state()["webRenderer"], "software");
    }

    #[test]
    fn owner_loop_expires_without_http_and_prunes_only_abandoned_mirrors() {
        let (_surface, handle) = setup();
        connect(&handle, "owner");
        connect(&handle, "mirror");
        let epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
        {
            let mut shared = handle.shared.lock().unwrap();
            for client in shared.preview.clients.values_mut() {
                client.last_seen = Instant::now() - PREVIEW_LEASE - Duration::from_millis(1);
            }
        }
        let requests = handle.take_preview_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].op, "expire");
        assert_eq!(
            handle.shared.lock().unwrap().preview.owner.as_deref(),
            Some("owner")
        );
        assert!(!handle
            .shared
            .lock()
            .unwrap()
            .preview
            .clients
            .contains_key("mirror"));
        assert!(handle
            .commit_preview_request(&request("owner", "heartbeat", Some(&epoch)), false)
            .is_err());
        assert!(handle.commit_preview_request(&requests[0], false).is_err());
        handle.commit_preview_request(&requests[0], true).unwrap();
        assert!(handle.shared.lock().unwrap().preview.owner.is_none());
        assert!(handle.take_preview_requests().is_empty());
    }

    #[test]
    fn presentation_mutation_requires_primary_and_revalidates_after_transfer() {
        let (_surface, handle) = setup();
        connect(&handle, "owner");
        connect(&handle, "mirror");
        let owner = prepare(&handle, "owner").preview.unwrap();
        let mirror = prepare(&handle, "mirror").preview.unwrap();
        let value = json!({"revision":0,"preview":owner});
        handle.validate_presentation_owner(&value).unwrap();
        assert!(handle
            .validate_presentation_owner(&json!({"revision":0}))
            .is_err());
        assert!(handle
            .validate_presentation_owner(&json!({"preview":mirror}))
            .is_err());
        handle
            .commit_preview_request(&request("mirror", "claim", Some(&mirror.epoch)), true)
            .unwrap();
        assert!(handle.validate_presentation_owner(&value).is_err());
    }

    #[test]
    fn webgl_frames_require_the_exact_live_view_and_never_detach_incremental_batches() {
        let (_surface, handle) = setup();
        connect(&handle, "owner");
        let (key, doc) = submission(&handle, 1, b"a");
        handle.publish_view_submission(doc, |_| Ok(b"a")).unwrap();
        let mut batch = json!({"messages":[{"kind":"event","op":"view.canvas.draw","payload":{
            "key":key,"frameId":"9","width":1,"height":2,"webgl":true,"reserve":true,
            "bitmaps":[{"id":1,"width":1,"height":1,"rgba":"/wAA/w=="},{"id":2,"width":1,"height":1,"rgba":"AAD//w=="}]
        }}]});
        let mut shared = handle.shared.lock().unwrap();
        shared.detach_webgl_frames(&mut batch);
        assert!(shared.dom.canvas_bytes(&key, 9).is_none());
        batch["messages"][0]["payload"]["reserve"] = json!(false);
        shared.detach_webgl_frames(&mut batch);
        let payload = &batch["messages"][0]["payload"];
        assert_eq!(payload["rgbaBytes"], 8);
        assert!(payload["bitmaps"][0].get("rgba").is_none());
        let pixels = shared.dom.canvas_bytes(&key, 9).unwrap();
        assert_eq!(*pixels, [255, 0, 0, 255, 0, 0, 255, 255]);
        let mut other = key.clone();
        other.presentation_revision += 1;
        assert!(shared.dom.canvas_bytes(&other, 9).is_none());
        drop(shared);
        handle.confirm_view_presented(&key, true).unwrap();
        let (next, document) = submission(&handle, 2, b"a");
        handle
            .publish_view_submission(document, |_| Ok(b"a"))
            .unwrap();
        let mut restored = Vec::new();
        handle.restore_webgl_frames(&next, |_| false, &mut restored);
        assert!(restored.is_empty());
        handle.restore_webgl_frames(&next, |id| id == 9, &mut restored);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].payload["key"], json!(next));
        handle.confirm_view_presented(&next, true).unwrap();
        let retained = handle
            .shared
            .lock()
            .unwrap()
            .dom
            .canvas_bytes(&next, 9)
            .unwrap();
        assert!(std::sync::Arc::ptr_eq(&pixels, &retained));
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .canvas_bytes(&key, 9)
            .is_none());
    }

    #[test]
    fn resources_require_exact_pending_or_accepted_key_and_verified_bytes() {
        let (_surface, handle) = setup();
        connect(&handle, "owner");
        let bytes = b"original encoded png bytes";
        let hash = container_ir::hex_digest(bytes);
        let (first, document) = submission(&handle, 1, bytes);
        assert!(handle
            .publish_view_submission(document.clone(), |_| Ok(b"wrong"))
            .is_err());
        handle
            .publish_view_submission(document, |_| Ok(bytes))
            .unwrap();
        let (mime, retained) = handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&first, &hash)
            .unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(retained.as_slice(), bytes);
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&first, &"a".repeat(64))
            .is_none());
        let mut wrong = first.clone();
        wrong.presentation_revision += 1;
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&wrong, &hash)
            .is_none());
        handle.confirm_view_presented(&first, true).unwrap();
        let (second, document) = submission(&handle, 2, bytes);
        handle
            .publish_view_submission(document, |_| Ok(bytes))
            .unwrap();
        let second_bytes = handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&second, &hash)
            .unwrap()
            .1;
        assert!(Arc::ptr_eq(&retained, &second_bytes));
        handle.abort_view_submission(&second);
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&second, &hash)
            .is_none());
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&first, &hash)
            .is_some());
        handle.clear_browser_view().unwrap();
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&first, &hash)
            .is_none());
        assert_eq!(
            retained.as_slice(),
            bytes,
            "in-flight Arc survives cache retirement"
        );
    }

    #[test]
    fn queued_geometry_cannot_cross_a_logical_resize_on_the_same_lease() {
        let (_surface, handle) = setup();
        connect(&handle, "owner");
        let queued = prepare(&handle, "owner");
        let (first, doc) = submission(&handle, 1, b"asset");
        handle.publish_view_submission(doc, |_| Ok(b"asset")).unwrap();
        handle.confirm_view_presented(&first, true).unwrap();
        let mut geometry = container_bridge::BridgeEnvelope::request(
            "session",
            "resize",
            container_bridge::op::VIEW_GEOMETRY,
            json!({"key":first,"epoch":"2"}),
        );
        handle.validate_preview_envelope(&queued, &geometry).unwrap();
        handle.set_browser_input_enabled(false);
        assert!(handle
            .validate_preview_envelope(&queued, &geometry)
            .unwrap_err()
            .starts_with("ERR_CANCELLED:"));
        let (next, doc) = submission(&handle, 2, b"asset");
        handle.publish_view_submission(doc, |_| Ok(b"asset")).unwrap();
        handle.confirm_view_presented(&next, true).unwrap();
        assert!(handle
            .validate_preview_envelope(&queued, &geometry)
            .unwrap_err()
            .starts_with("ERR_CANCELLED:"));
        geometry.payload["key"] = json!(next);
        handle.validate_preview_envelope(&queued, &geometry).unwrap();
    }
    #[test]
    fn revision_update_retains_runtime_candidate_and_session_change_retires_resources() {
        let (_surface, handle) = setup();
        connect(&handle, "owner");
        let bytes = b"asset";
        let hash = container_ir::hex_digest(bytes);
        let (accepted, doc) = submission(&handle, 1, bytes);
        handle.publish_view_submission(doc, |_| Ok(bytes)).unwrap();
        handle.confirm_view_presented(&accepted, true).unwrap();
        let (pending, doc) = submission(&handle, 2, bytes);
        handle.publish_view_submission(doc, |_| Ok(bytes)).unwrap();
        handle
            .set_browser_view_request("session", &render("2"))
            .unwrap();
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&accepted, &hash)
            .is_some());
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&pending, &hash)
            .is_some());
        handle.retain_browser_pending(|key| key == &pending);
        handle.confirm_view_presented(&pending, true).unwrap();
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&pending, &hash)
            .is_some());
        let (retired, doc) = submission(&handle, 3, bytes);
        handle.publish_view_submission(doc, |_| Ok(bytes)).unwrap();
        handle.retain_browser_pending(|_| false);
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&retired, &hash)
            .is_none());
        assert!(
            handle
                .shared
                .lock()
                .unwrap()
                .dom
                .resource(&pending, &hash)
                .is_some(),
            "runtime revocation prunes pending only"
        );
        handle
            .set_browser_view_request("replacement", &render("1"))
            .unwrap();
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&accepted, &hash)
            .is_none());
        assert!(handle.shared.lock().unwrap().dom.request.is_some());
        handle.set_renderer_profile(RendererProfile::Skia).unwrap();
        assert!(handle.shared.lock().unwrap().dom.request.is_none());
    }

    #[test]
    fn retired_raw_bytes_remain_in_cache_budget_until_last_http_reference_drops() {
        let (_surface, handle) = setup();
        let bytes = b"in flight";
        let (key, doc) = submission(&handle, 1, bytes);
        handle.publish_view_submission(doc, |_| Ok(bytes)).unwrap();
        let retained = handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&key, &container_ir::hex_digest(bytes))
            .unwrap()
            .1;
        handle.clear_browser_view().unwrap();
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
            .is_err());
        drop(retained);
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
            .is_ok());
    }

    #[test]
    fn skia_to_dom_retires_large_cache_but_preserves_inflight_http_accounting() {
        use container_render_skia::{ImageResource, Rect, RenderFrame, RenderNode};

        for in_flight in [false, true] {
            let (mut surface, handle) = setup();
            handle.set_renderer_profile(RendererProfile::Skia).unwrap();
            let viewport = Rect {
                x: 0.0,
                y: 0.0,
                width: 375.0,
                height: 667.0,
            };
            handle
                .publish_render_frame(
                    "session",
                    1,
                    &RenderFrame {
                        frame_id: 7,
                        viewport,
                        root: RenderNode::new("page", viewport),
                        images: BTreeMap::from([(
                            "large-skia-image".into(),
                            Arc::new(ImageResource {
                                width: 4096,
                                height: 2560,
                                pixels: vec![127; 40 * 1024 * 1024],
                            }),
                        )]),
                    },
                    9,
                    0.0,
                )
                .unwrap();
            let receipt = json!({"sessionId":"session","renderRevision":9,
                "configGeneration":1,"backend":"canvaskit-webgl2","gpuSurface":true});
            handle.confirm_render_presented(&receipt).unwrap();
            let (old_resource, old_response, old_sequence) = {
                let mut shared = handle.shared.lock().unwrap();
                shared.render_presented.push_back(receipt.clone());
                let frame = shared.render_frame.as_ref().unwrap();
                (
                    Arc::downgrade(frame.resources.first_key_value().unwrap().1),
                    Arc::downgrade(&frame.response),
                    shared.next_transport_frame,
                )
            };
            let client = if in_flight {
                let (client, server) = connected_streams(&surface);
                surface
                    .queue_shared_response_bytes(&server, old_resource.upgrade().unwrap())
                    .unwrap();
                Some(client)
            } else {
                None
            };
            handle
                .set_renderer_profile(RendererProfile::WebView)
                .unwrap();
            handle
                .set_browser_view_request("session", &render("2"))
                .unwrap();
            assert!(old_response.upgrade().is_none());
            assert_eq!(old_resource.upgrade().is_some(), in_flight);
            assert!(handle.confirm_render_presented(&receipt).is_err());
            assert!(handle.take_render_presented().is_empty());
            {
                let shared = handle.shared.lock().unwrap();
                assert!(shared.render_frame.is_none());
                assert!(shared.confirmed_render_presented.is_none());
                assert!(shared.frame.is_none());
                assert!(shared.snapshot.is_none());
                assert_eq!(shared.next_transport_frame, old_sequence);
            }

            // Each encoded DOM resource stays below its 16 MiB bound. Their
            // combined 25 MiB exceeds 64 MiB only while the old 40 MiB HTTP
            // response still owns its bytes, never just because Skia was used.
            let first = vec![31; 13 * 1024 * 1024];
            let second = vec![47; 12 * 1024 * 1024];
            let (key, mut document) = submission(&handle, 2, &first);
            let first_hash = container_ir::hex_digest(&first);
            let second_hash = container_ir::hex_digest(&second);
            document["document"]["resources"]
                .as_array_mut()
                .unwrap()
                .push(json!({"path":"second.png","sha256":second_hash,
                    "mime":"image/png","size":second.len()}));
            let publish = || {
                handle.publish_view_submission(document.clone(), |hash| {
                    if hash == first_hash {
                        Ok(first.as_slice())
                    } else if hash == second_hash {
                        Ok(second.as_slice())
                    } else {
                        Err("unexpected resource".into())
                    }
                })
            };
            if in_flight {
                let error = publish().unwrap_err();
                assert!(error.contains("Web frame cache budget exceeded"));
                assert!(handle.shared.lock().unwrap().dom.pending.is_none());
                assert_eq!(surface.pending_responses.len(), 1);
                surface.pending_responses[0].queued_at =
                    Instant::now() - super::super::HTTP_DEADLINE - Duration::from_secs(1);
                surface.flush_responses();
                assert!(surface.pending_responses.is_empty());
                assert!(old_resource.upgrade().is_none());
            }
            publish().unwrap();
            handle.confirm_view_presented(&key, true).unwrap();
            assert!(handle.shared.lock().unwrap().dom.accepted.is_some());
            drop(client);
        }
    }

    #[test]
    fn direct_dom_request_retires_software_pixels() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.set_renderer_profile(RendererProfile::Skia).unwrap();
        handle
            .publish_frame(
                "session",
                1,
                1.0,
                1.0,
                &container_render_skia::RenderSnapshot {
                    frame_id: 1,
                    width: 1,
                    height: 1,
                    stride: 4,
                    format: "rgba8".into(),
                    pixels: vec![10, 20, 30, 255],
                },
            )
            .unwrap();
        let old_frame = {
            let shared = handle.shared.lock().unwrap();
            assert!(shared.snapshot.is_none());
            Arc::downgrade(&shared.frame.as_ref().unwrap().response)
        };
        handle
            .set_browser_view_request("session", &render("1"))
            .unwrap();
        assert!(old_frame.upgrade().is_none());
        let mut shared = handle.shared.lock().unwrap();
        assert!(shared.frame.is_none());
        assert!(shared.snapshot.is_none());
        shared
            .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
            .unwrap();
    }

    #[test]
    fn direct_dom_request_retires_legacy_snapshot() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.set_renderer_profile(RendererProfile::Skia).unwrap();
        handle.set_snapshot(json!({"width":1,"height":1,"pixels":[10,20,30,255]}));
        let old_snapshot = {
            let shared = handle.shared.lock().unwrap();
            assert!(shared.frame.is_none());
            Arc::downgrade(shared.snapshot.as_ref().unwrap())
        };
        handle
            .set_browser_view_request("session", &render("1"))
            .unwrap();
        assert!(old_snapshot.upgrade().is_none());
        let mut shared = handle.shared.lock().unwrap();
        assert!(shared.snapshot.is_none());
        shared
            .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
            .unwrap();
    }

    #[test]
    fn query_decode_and_decimal_reject_ambiguous_wire_values() {
        assert_eq!(
            decode_query("%7B%22a%22%3A%221%22%7D").as_deref(),
            Some("{\"a\":\"1\"}")
        );
        for value in ["%", "%xz", "%ff"] {
            assert!(decode_query(value).is_none());
        }
        for value in ["", "01", "-1", "1.0", "18446744073709551616"] {
            assert!(decimal(value).is_err());
        }
        assert_eq!(decimal("18446744073709551615"), Ok(u64::MAX));
    }

    fn exchange(surface: &mut WebSurface, method: &str, path: &str, body: &[u8]) -> Vec<u8> {
        use std::io::{Read, Write};
        let address = surface.local_addr();
        let wire=[format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).as_bytes(),body].concat();
        let client = std::thread::spawn(move || {
            let mut stream = std::net::TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            stream.write_all(&wire).unwrap();
            let mut response = Vec::new();
            stream.read_to_end(&mut response).unwrap();
            response
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !client.is_finished() && Instant::now() < deadline {
            surface.poll().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        client.join().unwrap()
    }

    fn body(response: &[u8]) -> &[u8] {
        &response[super::super::find_bytes(response, b"\r\n\r\n").unwrap() + 4..]
    }

    fn resource_url(key: &PresentationKey, hash: &str) -> String {
        let encoded: String = serde_json::to_string(key)
            .unwrap()
            .bytes()
            .map(|byte| format!("%{byte:02X}"))
            .collect();
        format!("/api/view-resources/{hash}?key={encoded}")
    }

    #[test]
    fn preview_http_receipt_only_queues_and_bridge_http_checks_both_fences() {
        let (mut surface, handle) = setup();
        let connect_request = request("owner", "connect", None);
        let response = exchange(
            &mut surface,
            "POST",
            "/api/preview",
            &serde_json::to_vec(&connect_request).unwrap(),
        );
        assert!(response.starts_with(b"HTTP/1.1 202"));
        assert_eq!(
            serde_json::from_slice::<Value>(body(&response)).unwrap(),
            json!({"queued":true,"requestId":"owner-connect"})
        );
        assert!(handle.shared.lock().unwrap().preview.owner.is_none());
        let requests = handle.take_preview_requests();
        assert_eq!(requests.len(), 1);
        handle.commit_preview_request(&requests[0], true).unwrap();
        handle
            .set_browser_view_request("session", &render("1"))
            .unwrap();
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .events
            .iter()
            .any(|event| event.kind == "preview"));
        let queued = prepare(&handle, "owner");
        let accepted = exchange(&mut surface, "POST", "/api/bridge", &queued.body);
        assert!(accepted.starts_with(b"HTTP/1.1 200"));
        let work = handle.take_fenced_bridge_requests();
        assert_eq!(work.len(), 1);
        handle.validate_preview_request(&work[0]).unwrap();
        handle
            .set_browser_view_request("session", &render("2"))
            .unwrap();
        assert!(
            handle.validate_preview_request(&work[0]).is_err(),
            "owner rechecks work admitted before newer data"
        );
        let late = exchange(&mut surface, "POST", "/api/bridge", &queued.body);
        assert!(late.starts_with(b"HTTP/1.1 409"));
        handle
            .commit_preview_request(&request("mirror", "connect", None), false)
            .unwrap();
        let mirror = prepare(&handle, "mirror");
        assert!(exchange(&mut surface, "POST", "/api/bridge", &mirror.body)
            .starts_with(b"HTTP/1.1 409"));
        let presentation = json!({"revision":0,"preview":mirror.preview});
        assert!(exchange(
            &mut surface,
            "POST",
            "/api/presentation",
            &serde_json::to_vec(&presentation).unwrap()
        )
        .starts_with(b"HTTP/1.1 409"));
    }

    #[test]
    fn inactive_profile_releases_known_lease_only_on_owner_commit_and_returns_cleanly() {
        let (mut surface, handle) = setup();
        connect(&handle, "owner");
        let epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
        let release = request("owner", "release", Some(&epoch));
        handle.set_renderer_profile(RendererProfile::Skia).unwrap();
        let response = exchange(
            &mut surface,
            "POST",
            "/api/preview",
            &serde_json::to_vec(&release).unwrap(),
        );
        assert!(response.starts_with(b"HTTP/1.1 202"));
        assert_eq!(
            handle.shared.lock().unwrap().preview.owner.as_deref(),
            Some("owner")
        );
        let requests = handle.take_preview_requests();
        assert_eq!(requests.len(), 1);
        assert!(handle.preview_transfer_required(&requests[0]).unwrap());
        assert!(handle.commit_preview_request(&requests[0], false).is_err());
        handle.commit_preview_request(&requests[0], true).unwrap();
        assert!(handle.shared.lock().unwrap().preview.owner.is_none());
        assert_eq!(handle.state()["webRenderer"], "software");
        assert!(!handle.preview_transfer_required(&release).unwrap());
        handle.commit_preview_request(&release, false).unwrap();

        handle
            .set_renderer_profile(RendererProfile::WebView)
            .unwrap();
        connect(&handle, "next-owner");
        let new_epoch = handle.shared.lock().unwrap().preview.epoch;
        handle.commit_preview_request(&release, false).unwrap();
        let shared = handle.shared.lock().unwrap();
        assert_eq!(shared.preview.owner.as_deref(), Some("next-owner"));
        assert_eq!(shared.preview.epoch, new_epoch);
        assert!(shared.preview.clients.contains_key("next-owner"));
    }

    #[test]
    fn inactive_profile_expires_leases_and_old_release_cannot_revoke_reconnection() {
        let (mut surface, handle) = setup();
        connect(&handle, "owner");
        let epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
        let release = request("owner", "release", Some(&epoch));
        handle.set_renderer_profile(RendererProfile::Skia).unwrap();
        handle
            .shared
            .lock()
            .unwrap()
            .preview
            .clients
            .get_mut("owner")
            .unwrap()
            .last_seen = Instant::now() - PREVIEW_LEASE - Duration::from_millis(1);
        let requests = handle.take_preview_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].op, "expire");
        assert!(handle.preview_transfer_required(&requests[0]).unwrap());
        handle.commit_preview_request(&requests[0], true).unwrap();
        assert!(handle.shared.lock().unwrap().preview.owner.is_none());
        assert!(exchange(
            &mut surface,
            "POST",
            "/api/preview",
            &serde_json::to_vec(&release).unwrap()
        )
        .starts_with(b"HTTP/1.1 202"));
        let requests = handle.take_preview_requests();
        assert_eq!(requests.len(), 1);
        assert!(!handle.preview_transfer_required(&requests[0]).unwrap());
        handle.commit_preview_request(&requests[0], false).unwrap();

        handle
            .set_renderer_profile(RendererProfile::WebView)
            .unwrap();
        connect(&handle, "owner");
        let new_epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
        assert_ne!(new_epoch, epoch);
        handle.set_renderer_profile(RendererProfile::Skia).unwrap();
        handle.commit_preview_request(&release, false).unwrap();
        let mut shared = handle.shared.lock().unwrap();
        assert_eq!(shared.preview.owner.as_deref(), Some("owner"));
        assert_eq!(shared.preview.epoch.to_string(), new_epoch);
        assert!(shared.preview.clients.contains_key("owner"));
        for op in ["connect", "claim", "heartbeat"] {
            assert!(shared
                .queue_preview(request("owner", op, Some(&new_epoch)))
                .is_err());
        }
        assert!(shared
            .queue_preview(request("unknown", "release", Some(&new_epoch)))
            .is_err());
    }

    #[test]
    fn late_release_after_claim_is_noop_and_retired_history_is_bounded() {
        let (mut surface, handle) = setup();
        connect(&handle, "first");
        connect(&handle, "second");
        let old_epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
        handle
            .commit_preview_request(&request("second", "claim", Some(&old_epoch)), true)
            .unwrap();
        let new_epoch = handle.shared.lock().unwrap().preview.epoch;
        handle.set_renderer_profile(RendererProfile::Skia).unwrap();
        assert!(exchange(
            &mut surface,
            "POST",
            "/api/preview",
            &serde_json::to_vec(&request("first", "release", Some(&old_epoch))).unwrap()
        )
        .starts_with(b"HTTP/1.1 202"));
        let requests = handle.take_preview_requests();
        assert_eq!(requests.len(), 1);
        assert!(!handle.preview_transfer_required(&requests[0]).unwrap());
        handle.commit_preview_request(&requests[0], false).unwrap();
        let mut shared = handle.shared.lock().unwrap();
        assert_eq!(shared.preview.owner.as_deref(), Some("second"));
        assert_eq!(shared.preview.epoch, new_epoch);
        for index in 0..100 {
            shared
                .preview
                .remember_retired_lease(format!("retired-{index}"), index);
        }
        assert_eq!(shared.preview.retired_leases.len(), MAX_PREVIEWS * 2);
    }

    #[test]
    fn resource_http_returns_original_bytes_and_denies_retired_or_unknown_identity() {
        let (mut surface, handle) = setup();
        connect(&handle, "owner");
        let bytes = b"\x89PNG\r\n\x1a\n\0\xff\x80";
        let hash = container_ir::hex_digest(bytes);
        let (key, document) = submission(&handle, 1, bytes);
        handle
            .publish_view_submission(document, |_| Ok(bytes))
            .unwrap();
        let url = resource_url(&key, &hash);
        let response = exchange(&mut surface, "GET", &url, b"");
        assert!(response.starts_with(b"HTTP/1.1 200"));
        assert!(
            String::from_utf8_lossy(&response[..response.len() - bytes.len()])
                .contains("Content-Type: image/png\r\n")
        );
        assert_eq!(body(&response), bytes);
        let unknown = exchange(
            &mut surface,
            "GET",
            &resource_url(&key, &"b".repeat(64)),
            b"",
        );
        assert!(unknown.starts_with(b"HTTP/1.1 403"));
        handle.confirm_view_presented(&key, true).unwrap();
        assert!(exchange(&mut surface, "GET", &url, b"").starts_with(b"HTTP/1.1 200"));
        handle.clear_browser_view().unwrap();
        assert!(exchange(&mut surface, "GET", &url, b"").starts_with(b"HTTP/1.1 403"));
        assert!(exchange(&mut surface, "GET", "/api/snapshot", b"").starts_with(b"HTTP/1.1 409"));
        for path in ["/api/frame", "/api/render-frame"] {
            assert!(exchange(&mut surface, "GET", path, b"").starts_with(b"HTTP/1.1 404"));
        }
        for path in [
            "/dom-presenter.mjs",
            "/dom-session-client.mjs",
            "/remote-dom.mjs",
        ] {
            assert!(exchange(&mut surface, "GET", path, b"").starts_with(b"HTTP/1.1 200"));
        }
    }

    #[test]
    fn raw_http_response_shares_resource_and_deadline_releases_retired_bytes() {
        let (mut surface, handle) = setup();
        let bytes = b"encoded resource";
        let (key, doc) = submission(&handle, 1, bytes);
        handle.publish_view_submission(doc, |_| Ok(bytes)).unwrap();
        let raw = handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&key, &container_ir::hex_digest(bytes))
            .unwrap()
            .1;
        let (_client, server) = connected_streams(&surface);
        surface
            .queue_shared_body(&server, 200, "image/png", Arc::clone(&raw))
            .unwrap();
        assert!(matches!(
            &surface.pending_responses[0].body,
            crate::web::ResponseBody::Shared(body) if Arc::ptr_eq(body, &raw)
        ));
        assert!(surface.pending_responses[0].header.is_some());
        handle.clear_browser_view().unwrap();
        drop(raw);
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
            .is_err());
        surface.pending_responses[0].queued_at =
            Instant::now() - super::super::HTTP_DEADLINE - Duration::from_secs(1);
        surface.flush_responses();
        assert!(surface.pending_responses.is_empty());
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
            .is_ok());
    }

    #[test]
    fn conflicting_mime_metadata_fails_without_replacing_pending_resources() {
        let (_surface, handle) = setup();
        let bytes = b"image";
        let (first, doc) = submission(&handle, 1, bytes);
        handle.publish_view_submission(doc, |_| Ok(bytes)).unwrap();
        let (_, mut conflict) = submission(&handle, 2, bytes);
        let mut descriptor = conflict["document"]["resources"][0].clone();
        descriptor["path"] = json!("other.webp");
        descriptor["mime"] = json!("image/webp");
        conflict["document"]["resources"]
            .as_array_mut()
            .unwrap()
            .push(descriptor);
        assert!(handle
            .publish_view_submission(conflict, |_| Ok(bytes))
            .is_err());
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .dom
            .resource(&first, &container_ir::hex_digest(bytes))
            .is_some());
    }

    fn install_drop_probes(
        handle: &WebSurfaceHandle,
        pending: bool,
        accepted: bool,
        request: bool,
        count: &Arc<std::sync::atomic::AtomicUsize>,
    ) {
        use std::sync::atomic::Ordering;
        let mut shared = handle.shared.lock().unwrap();
        let dom = &mut shared.dom;
        for view in [
            pending.then_some(&mut dom.pending),
            accepted.then_some(&mut dom.accepted),
        ]
        .into_iter()
        .flatten()
        {
            let view = view.as_mut().expect("real published view");
            let resource = Arc::downgrade(&view.resources.first_key_value().unwrap().1.bytes);
            let owner = Arc::downgrade(&handle.shared);
            let count = Arc::clone(count);
            view._drop_probe = Some(DomDropProbe(Some(Box::new(move || {
                let owner = owner
                    .upgrade()
                    .expect("consumer still owns the Web surface");
                let mut shared = owner
                    .try_lock()
                    .expect("DOM payload destroyed under Shared lock");
                assert!(
                    resource.upgrade().is_some(),
                    "probe precedes actual resource release"
                );
                // The old DOM entry has moved out of Shared, but its actual
                // resource owner still lives and must remain in the old Weak
                // capacity ledger until this unlocked destruction finishes.
                assert!(shared
                    .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
                    .is_err());
                count.fetch_add(1, Ordering::SeqCst);
            }))));
        }
        if request {
            assert!(shared.dom.request.is_some());
            let owner = Arc::downgrade(&handle.shared);
            let count = Arc::clone(count);
            shared.dom.request_drop_probe = Some(DomDropProbe(Some(Box::new(move || {
                let owner = owner
                    .upgrade()
                    .expect("consumer still owns the Web surface");
                assert!(
                    owner.try_lock().is_ok(),
                    "DOM request destroyed under Shared lock"
                );
                count.fetch_add(1, Ordering::SeqCst);
            }))));
        }
    }

    fn populate_old_dom_owners(handle: &WebSurfaceHandle) -> (PresentationKey, PresentationKey) {
        let (first, document) = submission(handle, 1, b"old-accepted-resource");
        handle
            .publish_view_submission(document, |_| Ok(b"old-accepted-resource"))
            .unwrap();
        handle.confirm_view_presented(&first, true).unwrap();
        let (second, document) = submission(handle, 2, b"old-pending-resource");
        handle
            .publish_view_submission(document, |_| Ok(b"old-pending-resource"))
            .unwrap();
        (first, second)
    }

    #[test]
    fn actual_dom_consumers_release_replaced_payloads_and_requests_after_unlock() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        for operation in [
            "clear", "profile", "session", "transfer", "request", "publish", "confirm", "abort",
            "retain",
        ] {
            let (_surface, handle) = setup();
            connect(&handle, "owner");
            let (_first, second) = populate_old_dom_owners(&handle);
            let count = Arc::new(AtomicUsize::new(0));
            let all = matches!(operation, "clear" | "profile" | "session");
            install_drop_probes(
                &handle,
                all || matches!(operation, "transfer" | "publish" | "abort" | "retain"),
                all || matches!(operation, "transfer" | "confirm"),
                all || operation == "request",
                &count,
            );
            match operation {
                "clear" => handle.clear_browser_view().unwrap(),
                "profile" => handle.set_renderer_profile(RendererProfile::Skia).unwrap(),
                "session" => handle
                    .set_browser_view_request("replacement", &render("1"))
                    .unwrap(),
                "transfer" => {
                    handle
                        .commit_preview_request(&request("mirror", "connect", None), false)
                        .unwrap();
                    let epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
                    handle
                        .commit_preview_request(&request("mirror", "claim", Some(&epoch)), true)
                        .unwrap();
                    assert!(
                        handle.shared.lock().unwrap().dom.request.is_some(),
                        "lease transfer keeps the desired request but retires its authority"
                    );
                }
                "request" => handle
                    .set_browser_view_request("session", &render("2"))
                    .unwrap(),
                "publish" => {
                    let (_, document) = submission(&handle, 3, b"replacement-resource");
                    handle
                        .publish_view_submission(document, |_| Ok(b"replacement-resource"))
                        .unwrap();
                }
                "confirm" => handle.confirm_view_presented(&second, true).unwrap(),
                "abort" => handle.abort_view_submission(&second),
                "retain" => handle.retain_browser_pending(|_| false),
                _ => unreachable!(),
            }
            let expected = if all {
                3
            } else if operation == "transfer" {
                2
            } else {
                1
            };
            assert_eq!(count.load(Ordering::SeqCst), expected, "{operation}");
        }
    }

    #[test]
    fn actual_dom_clear_keeps_retired_bytes_charged_until_unlocked_resource_drop() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (_surface, handle) = setup();
        connect(&handle, "owner");
        let bytes = b"last-charged-dom-resource";
        let (key, document) = submission(&handle, 1, bytes);
        handle
            .publish_view_submission(document, |_| Ok(bytes))
            .unwrap();
        handle.confirm_view_presented(&key, true).unwrap();
        let resource = {
            let shared = handle.shared.lock().unwrap();
            Arc::downgrade(
                &shared
                    .dom
                    .accepted
                    .as_ref()
                    .unwrap()
                    .resources
                    .first_key_value()
                    .unwrap()
                    .1
                    .bytes,
            )
        };
        let count = Arc::new(AtomicUsize::new(0));
        install_drop_probes(&handle, false, true, false, &count);
        handle.clear_browser_view().unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(resource.upgrade().is_none());
        assert!(handle
            .shared
            .lock()
            .unwrap()
            .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
            .is_ok());
    }

    #[test]
    fn rejected_dom_clear_and_replacement_preserve_actual_old_owners() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        for operation in [
            "clear",
            "profile",
            "session",
            "transfer",
            "regression",
            "immutable",
            "invalid-resource",
        ] {
            let (_surface, handle) = setup();
            connect(&handle, "owner");
            let (_first, _second) = populate_old_dom_owners(&handle);
            if operation == "transfer" {
                handle
                    .commit_preview_request(&request("mirror", "connect", None), false)
                    .unwrap();
            }
            let (generation, previous_pending, previous_accepted, previous_request) = {
                let mut shared = handle.shared.lock().unwrap();
                let previous = (
                    shared.dom.generation,
                    shared.dom.pending.as_ref().unwrap().submission.clone(),
                    shared.dom.accepted.as_ref().unwrap().submission.clone(),
                    shared.dom.request.clone(),
                );
                if matches!(operation, "clear" | "profile" | "session" | "transfer") {
                    shared.dom.generation = u64::MAX;
                }
                previous
            };
            let count = Arc::new(AtomicUsize::new(0));
            install_drop_probes(&handle, true, true, true, &count);
            let result = match operation {
                "clear" => handle.clear_browser_view(),
                "profile" => handle.set_renderer_profile(RendererProfile::Skia),
                "session" => handle.set_browser_view_request("replacement", &render("1")),
                "transfer" => {
                    let epoch = handle.shared.lock().unwrap().preview.epoch.to_string();
                    handle
                        .commit_preview_request(&request("mirror", "claim", Some(&epoch)), true)
                        .map(|_| ())
                }
                "regression" => handle.set_browser_view_request("session", &render("0")),
                "immutable" => {
                    let mut changed = render("1");
                    changed.render["viewport"]["width"] = json!(400);
                    handle.set_browser_view_request("session", &changed)
                }
                "invalid-resource" => {
                    let (_, mut document) = submission(&handle, 3, b"valid-first-resource");
                    document["document"]["resources"].as_array_mut().unwrap().push(json!({
                        "path":"second.png", "sha256":container_ir::hex_digest(b"expected-second-resource"),
                        "mime":"image/png", "size":b"expected-second-resource".len(),
                    }));
                    let first = container_ir::hex_digest(b"valid-first-resource");
                    handle.publish_view_submission(document, |hash| {
                        if hash == first {
                            Ok(b"valid-first-resource".as_slice())
                        } else {
                            Ok(b"wrong-second-resource".as_slice())
                        }
                    })
                }
                _ => unreachable!(),
            };
            assert!(result.is_err(), "{operation}");
            assert_eq!(count.load(Ordering::SeqCst), 0, "{operation}");
            {
                let mut shared = handle.shared.lock().unwrap();
                assert_eq!(
                    shared.dom.pending.as_ref().unwrap().submission,
                    previous_pending
                );
                assert_eq!(
                    shared.dom.accepted.as_ref().unwrap().submission,
                    previous_accepted
                );
                assert_eq!(shared.dom.request, previous_request);
                assert!(shared.dom.input_enabled);
                assert_eq!(shared.dom.profile, Some(RendererProfile::WebView));
                shared.dom.generation = generation;
            }
            handle.clear_browser_view().unwrap();
            assert_eq!(count.load(Ordering::SeqCst), 3, "{operation} cleanup");
        }
    }

    #[test]
    fn failed_dom_candidate_stays_charged_until_actual_unlocked_destruction() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        for failure in ["digest", "resolver"] {
            let (_surface, handle) = setup();
            connect(&handle, "owner");
            let first_bytes = b"failed-candidate-first-resource";
            let (_, mut document) = submission(&handle, 1, first_bytes);
            document["document"]["resources"].as_array_mut().unwrap().push(json!({
                "path":"second.png", "sha256":container_ir::hex_digest(b"expected-second-resource"),
                "mime":"image/png", "size":b"expected-second-resource".len(),
            }));
            let count = Arc::new(AtomicUsize::new(0));
            let observed = Arc::new(std::sync::Mutex::new(None));
            {
                let owner = Arc::downgrade(&handle.shared);
                let observed = Arc::clone(&observed);
                let count = Arc::clone(&count);
                handle.shared.lock().unwrap().dom.resource_drop_probe =
                    Some(DomDropProbe(Some(Box::new(move || {
                        let owner = owner.upgrade().expect("failed consumer still owns surface");
                        let mut shared = owner
                            .try_lock()
                            .expect("candidate destroyed under Shared lock");
                        assert!(shared.dom.pending.is_none());
                        assert!(shared.dom.accepted.is_none());
                        let entry = shared
                            .retained_response_bytes
                            .iter()
                            .find(|entry| entry.bytes.strong_count() > 0)
                            .expect("failed candidate remains charged in original Weak ledger");
                        assert_eq!(entry.bytes.upgrade().unwrap().as_slice(), first_bytes);
                        assert!(entry.length >= first_bytes.len());
                        *observed.lock().unwrap() = Some(entry.bytes.clone());
                        assert!(shared
                            .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
                            .is_err());
                        count.fetch_add(1, Ordering::SeqCst);
                    }))));
            }
            let first = container_ir::hex_digest(first_bytes);
            let result = handle.publish_view_submission(document, |hash| {
                if hash == first {
                    Ok(first_bytes.as_slice())
                } else if failure == "resolver" {
                    Err("ERR_INVALID_MANIFEST: fixture second resolver failure".into())
                } else {
                    Ok(b"wrong-second-resource".as_slice())
                }
            });
            assert!(result.is_err(), "{failure}");
            assert_eq!(count.load(Ordering::SeqCst), 1, "{failure}");
            assert!(observed
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .upgrade()
                .is_none());
            let mut shared = handle.shared.lock().unwrap();
            assert!(shared
                .ensure_frame_capacity(MAX_FRAME_CACHE_BYTES, 0, 0)
                .is_ok());
            assert!(shared.retained_response_bytes.is_empty());
        }
    }
