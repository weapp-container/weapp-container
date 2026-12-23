    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::thread;
    use std::time::{Duration, Instant};

    fn request(addr: SocketAddr, request: &[u8]) -> Vec<u8> {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream.write_all(request).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut output = Vec::new();
        stream.read_to_end(&mut output).unwrap();
        output
    }

    fn example_frame(id: u64) -> RenderSnapshot {
        RenderSnapshot {
            frame_id: id,
            width: 2,
            height: 1,
            stride: 12,
            format: "rgba8-premultiplied".into(),
            pixels: vec![64, 32, 16, 128, 99, 77, 55, 0, 9, 9, 9, 9],
        }
    }

    fn example_render_frame(id: u64) -> RenderFrame {
        let viewport = container_render_skia::Rect {
            x: 0.0,
            y: 0.0,
            width: 64.0,
            height: 64.0,
        };
        RenderFrame {
            frame_id: id,
            viewport,
            root: container_render_skia::RenderNode::new("page", viewport),
            images: BTreeMap::from([(
                "sha256:encoded-source".into(),
                Arc::new(container_render_skia::ImageResource {
                    width: 1,
                    height: 1,
                    pixels: vec![240, 20, 10, 255],
                }),
            )]),
        }
    }

    fn response_json(bytes: &[u8]) -> Value {
        let start = find_bytes(bytes, b"\r\n\r\n").unwrap() + 4;
        serde_json::from_slice(&bytes[start..]).unwrap()
    }

    fn exchange(surface: &mut WebSurface, wire: Vec<u8>) -> Vec<u8> {
        let address = surface.local_addr();
        let client = thread::spawn(move || request(address, &wire));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !client.is_finished() && Instant::now() < deadline {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(1));
        }
        client.join().unwrap()
    }

    #[test]
    fn surface_identity_survives_moves_but_cannot_authorize_a_rebound_listener() {
        let surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let identity = surface.instance_identity();
        let handle = surface.handle();
        assert_eq!(identity.strong_count(), 1);

        let moved = Box::new(surface);
        assert!(identity.ptr_eq(&moved.instance_identity()));
        drop(moved);

        // Neither an original shared handle nor the policy's Weak retains the
        // original surface/listener. The old allocation's identity stays unique.
        assert_eq!(identity.strong_count(), 0);
        let rebound = WebSurface::bind(address.ip(), address.port()).unwrap();
        assert_eq!(rebound.local_addr(), address);
        assert!(!identity.ptr_eq(&rebound.instance_identity()));
        drop(handle);
    }

    #[test]
    fn remote_frame_uses_raw_hash_resources_and_idempotent_small_notifications() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.set_presentation(json!({"effectiveScale":2}));
        let frame = example_render_frame(3);
        handle
            .publish_render_frame("remote", 5, &frame, 7, 1.5)
            .unwrap();
        let (old_response, old_resource, old_path) = {
            let shared = handle.shared.lock().unwrap();
            assert!(shared.frame.is_none());
            assert!(shared.snapshot.is_none());
            let exported = shared.render_frame.as_ref().unwrap();
            let envelope = response_json(&exported.response);
            assert_eq!(envelope["width"], 128);
            assert_eq!(envelope["logicalWidth"], 64.0);
            assert_eq!(envelope["sourceFrameId"], 3);
            assert_eq!(envelope["renderRevision"], 7);
            assert!(envelope["frame"].get("images").is_none());
            let expected = container_ir::hex_digest(&[240, 20, 10, 255]);
            assert_eq!(
                envelope["resources"]["sha256:encoded-source"]["sha256"],
                expected
            );
            assert_eq!(exported.resources.len(), 1);
            assert!(shared.events[0].wire.len() < 512);
            assert!(!String::from_utf8_lossy(&shared.events[0].wire).contains("pixels"));
            let (path, resource) = exported.resources.first_key_value().unwrap();
            (
                Arc::clone(&exported.response),
                Arc::clone(resource),
                path.clone(),
            )
        };
        handle
            .publish_render_frame("remote", 5, &frame, 7, 1.5)
            .unwrap();
        {
            let shared = handle.shared.lock().unwrap();
            assert!(Arc::ptr_eq(
                &old_response,
                &shared.render_frame.as_ref().unwrap().response
            ));
            assert_eq!(shared.events.len(), 1);
        }
        handle
            .publish_render_frame("remote", 5, &frame, 8, 1.5)
            .unwrap();
        let shared = handle.shared.lock().unwrap();
        let exported = shared.render_frame.as_ref().unwrap();
        assert!(!exported.resources.contains_key(&old_path));
        assert!(
            Arc::ptr_eq(&old_resource, exported.resources.values().next().unwrap()),
            "unchanged bytes are shared while URLs authorize only the current revision"
        );
        assert_eq!(shared.events.len(), 1);
    }

    #[test]
    fn remote_frame_rejects_bad_resources_stale_revisions_and_overbudget_targets_atomically() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let frame = example_render_frame(1);
        handle
            .publish_render_frame("remote", 2, &frame, 4, 0.0)
            .unwrap();
        let accepted = Arc::clone(
            &handle
                .shared
                .lock()
                .unwrap()
                .render_frame
                .as_ref()
                .unwrap()
                .response,
        );
        assert!(handle
            .publish_render_frame("remote", 2, &frame, 3, 0.0)
            .is_err());
        let mut invalid = frame.clone();
        invalid.images.insert(
            "invalid".into(),
            Arc::new(container_render_skia::ImageResource {
                width: 2,
                height: 2,
                pixels: vec![0],
            }),
        );
        assert!(handle
            .publish_render_frame("remote", 2, &invalid, 5, 0.0)
            .is_err());
        handle.set_presentation(json!({"effectiveScale":100}));
        assert!(handle
            .publish_render_frame("remote", 3, &frame, 5, 0.0)
            .is_err());
        assert!(Arc::ptr_eq(
            &accepted,
            &handle
                .shared
                .lock()
                .unwrap()
                .render_frame
                .as_ref()
                .unwrap()
                .response
        ));
    }

    #[test]
    fn remote_candidate_scale_is_explicit_and_does_not_commit_presentation_preferences() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let settings = json!({"effectiveScale":1,"generation":1});
        handle.set_presentation(settings.clone());
        handle
            .publish_render_frame_at_scale("remote", 2, &example_render_frame(1), 1, 0.0, 2.0)
            .unwrap();
        let accepted = Arc::clone(
            &handle
                .shared
                .lock()
                .unwrap()
                .render_frame
                .as_ref()
                .unwrap()
                .response,
        );
        assert_eq!(response_json(&accepted)["width"], 128);
        assert_eq!(
            handle.presentation(),
            settings,
            "runtime owner commits settings only after publication succeeds"
        );
        assert!(handle
            .publish_render_frame_at_scale("remote", 3, &example_render_frame(1), 2, 0.0, 100.0)
            .is_err());
        assert!(Arc::ptr_eq(
            &accepted,
            &handle
                .shared
                .lock()
                .unwrap()
                .render_frame
                .as_ref()
                .unwrap()
                .response
        ));
        assert_eq!(handle.presentation(), settings);
    }

    #[test]
    fn remote_http_authorizes_current_resources_and_queues_correlated_presenter_receipts() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle
            .publish_render_frame("remote", 2, &example_render_frame(1), 4, 0.0)
            .unwrap();
        let (url, retained) = {
            let shared = handle.shared.lock().unwrap();
            let (url, bytes) = shared
                .render_frame
                .as_ref()
                .unwrap()
                .resources
                .first_key_value()
                .unwrap();
            (url.clone(), Arc::clone(bytes))
        };
        let response = exchange(
            &mut surface,
            format!("GET {url} HTTP/1.1\r\nHost: localhost\r\n\r\n").into_bytes(),
        );
        assert!(response.starts_with(b"HTTP/1.1 200"));
        assert!(response.ends_with(&[240, 20, 10, 255]));
        let envelope = response_json(&exchange(
            &mut surface,
            b"GET /api/render-frame HTTP/1.1\r\nHost: localhost\r\n\r\n".to_vec(),
        ));
        assert_eq!(envelope["format"], "render-frame-v1");
        let snapshot = exchange(
            &mut surface,
            b"GET /api/snapshot HTTP/1.1\r\nHost: localhost\r\n\r\n".to_vec(),
        );
        assert!(snapshot.starts_with(b"HTTP/1.1 409"));
        assert_eq!(
            response_json(&snapshot)["error"]["code"],
            "ERR_UNSUPPORTED_CAPABILITY"
        );
        for (revision, expected_status) in [(3, "409"), (4, "202")] {
            let body = json!({"sessionId":"remote","renderRevision":revision,"configGeneration":2,
                "backend":"canvaskit-webgl2","gpuSurface":true,"metrics":{"gpuCompletion":"not-waited"}}).to_string();
            let wire = format!("POST /api/render-presented HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",body.len());
            let response = exchange(&mut surface, wire.into_bytes());
            assert!(String::from_utf8_lossy(&response)
                .starts_with(&format!("HTTP/1.1 {expected_status}")));
        }
        let receipts = handle.take_render_presented();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0]["renderRevision"], 4);
        assert!(handle.take_render_presented().is_empty());
        handle
            .publish_render_frame("next-session", 2, &example_render_frame(2), 5, 0.0)
            .unwrap();
        let response = exchange(
            &mut surface,
            format!("GET {url} HTTP/1.1\r\nHost: localhost\r\n\r\n").into_bytes(),
        );
        assert!(response.starts_with(b"HTTP/1.1 404"));
        assert!(
            retained.ends_with(&[240, 20, 10, 255]),
            "already-owned responses retain their immutable bytes"
        );
    }

    #[test]
    fn bundled_devtools_renderer_pins_expose_release_asset_paths() {
        let pins: Value = serde_json::from_str(RENDERER_PINS).unwrap();
        let assets = renderer_asset_pins(&pins).unwrap();
        for key in [
            "javascript",
            "wasm",
            "license",
            "package",
            "font",
            "fontLicense",
        ] {
            let pin = assets.get(key).expect(key);
            let relative = renderer_pin_relative_path(pin).expect(key);
            assert!(relative.starts_with("vendor/"), "{key} path {relative}");
            let descriptor =
                renderer_pin_descriptor(pin, format!("/renderer-assets/{relative}"));
            assert_eq!(descriptor["url"], format!("/renderer-assets/{relative}"));
            assert_eq!(descriptor["sha256"], pin["sha256"]);
            assert_eq!(descriptor["size"], pin["size"]);
            assert!(descriptor.get("path").is_none());
        }
        let flat = json!({
            "javascript": {
                "input": "bin/full/canvaskit.js",
                "url": "vendor/canvaskit/canvaskit.js",
                "sha256": "abc",
                "size": 1
            }
        });
        let flat_assets = renderer_asset_pins(&flat).unwrap();
        let pin = &flat_assets["javascript"];
        assert_eq!(
            renderer_pin_relative_path(pin),
            Some("vendor/canvaskit/canvaskit.js")
        );
        let descriptor = renderer_pin_descriptor(
            pin,
            "/renderer-assets/vendor/canvaskit/canvaskit.js".into(),
        );
        assert_eq!(descriptor["input"], "bin/full/canvaskit.js");
    }

    #[test]
    fn missing_renderer_assets_do_not_change_the_surface_configuration() {
        let mut surface = WebSurface::localhost(0).unwrap();
        assert!(surface
            .configure_canvaskit_assets(Path::new("/definitely-missing-weapp-renderer-assets"))
            .is_err());
        assert!(surface.shared.lock().unwrap().renderer_assets.is_empty());
        let response = exchange(
            &mut surface,
            b"GET /api/renderer-config HTTP/1.1\r\nHost: localhost\r\n\r\n".to_vec(),
        );
        assert!(response.starts_with(b"HTTP/1.1 404"));
    }

    #[test]
    fn browser_renderer_modules_serve_the_pinned_runtime_sources() {
        let mut surface = WebSurface::localhost(0).unwrap();
        for (path, marker) in [
            ("/remote-dom.mjs", "export class RemoteDomSurface"),
            ("/dom-session-client.mjs", "export class SseBridgeTransport"),
            ("/dom-presenter.mjs", "export * from './dom-view-presenter.mjs'"),
            ("/surface-input.mjs", "export function attachSurfaceInput"),
        ] {
            let response = exchange(
                &mut surface,
                format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").into_bytes(),
            );
            assert!(response.starts_with(b"HTTP/1.1 200"), "{path}");
            assert!(String::from_utf8_lossy(&response).contains(marker), "{path}");
        }
    }

    #[test]
    fn remote_input_requires_runtime_confirmation_of_the_current_presented_identity() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle
            .publish_render_frame("remote", 2, &example_render_frame(1), 4, 0.0)
            .unwrap();
        let receipt = json!({"sessionId":"remote", "renderRevision":4, "configGeneration":2,
            "backend":"canvaskit-webgl2", "gpuSurface":true});
        let input = json!({"messages":[{"sessionId":"remote", "op":"event.batch",
            "payload":{"events":[], "renderRevision":4, "configGeneration":2}}]});
        let post = |surface: &mut WebSurface, path: &str, value: &Value| {
            let body = value.to_string();
            exchange(
                surface,
                format!(
                    "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .into_bytes(),
            )
        };
        let blocked = post(&mut surface, "/api/bridge", &input);
        assert!(blocked.starts_with(b"HTTP/1.1 409"));
        assert_eq!(response_json(&blocked)["error"]["code"], "ERR_CANCELLED");
        assert!(post(&mut surface, "/api/render-presented", &receipt).starts_with(b"HTTP/1.1 202"));
        assert!(
            post(&mut surface, "/api/bridge", &input).starts_with(b"HTTP/1.1 409"),
            "HTTP queue admission is not runtime confirmation"
        );
        let queued = handle.take_render_presented();
        handle.confirm_render_presented(&queued[0]).unwrap();
        let typed_input = container_bridge::BridgeEnvelope::request(
            "remote",
            "typed-input",
            "event.batch",
            input["messages"][0]["payload"].clone(),
        );
        handle.validate_render_input(&typed_input).unwrap();
        assert!(post(&mut surface, "/api/bridge", &input).starts_with(b"HTTP/1.1 200"));
        assert_eq!(handle.take_bridge_requests().len(), 1);
        let mut missing = input.clone();
        missing["messages"][0]["payload"]
            .as_object_mut()
            .unwrap()
            .remove("renderRevision");
        assert!(post(&mut surface, "/api/bridge", &missing).starts_with(b"HTTP/1.1 409"));
        handle
            .publish_render_frame("remote", 2, &example_render_frame(2), 5, 0.0)
            .unwrap();
        assert!(
            handle.validate_render_input(&typed_input).is_err(),
            "an admitted request must be checked again at runtime dispatch"
        );
        assert!(handle.confirm_render_presented(&receipt).is_err());
        assert!(post(&mut surface, "/api/bridge", &input).starts_with(b"HTTP/1.1 409"));
        assert!(handle.take_bridge_requests().is_empty());
        let manual = json!({"sessionId":"remote", "op":"diagnostic", "payload":{}});
        assert!(
            post(&mut surface, "/api/bridge", &manual).starts_with(b"HTTP/1.1 200"),
            "non-input inspector operations retain their existing semantics"
        );
    }

    #[test]
    fn binary_frame_is_straight_alpha_packed_versioned_and_shared() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.set_render_time(2.5);
        let source = example_frame(7);
        assert!(handle
            .publish_frame("test-session", 3, 1.0, 0.5, &source)
            .unwrap());
        let old_wire = {
            let shared = handle.shared.lock().unwrap();
            assert!(
                shared.snapshot.is_none(),
                "no expanded numeric JSON in normal frame path"
            );
            let frame = shared.frame.as_ref().unwrap();
            assert_eq!(
                frame.snapshot, source,
                "legacy snapshot retains original premultiplication"
            );
            let wire = frame.response.as_ref();
            let start = find_bytes(wire, b"\r\n\r\n").unwrap() + 4;
            let length = u32::from_le_bytes(wire[start..start + 4].try_into().unwrap()) as usize;
            let metadata: Value =
                serde_json::from_slice(&wire[start + 4..start + 4 + length]).unwrap();
            assert_eq!(metadata["schemaVersion"], 1);
            assert_eq!(metadata["sessionId"], "test-session");
            assert_eq!(metadata["configGeneration"], 3);
            assert_eq!(metadata["logicalWidth"], 1.0);
            assert_eq!(metadata["width"], 2);
            assert_eq!(metadata["stride"], 8);
            assert_eq!(metadata["renderMs"], 2.5);
            assert_eq!(&wire[start + 4 + length..], &[128, 64, 32, 128, 0, 0, 0, 0]);
            assert_eq!(shared.events.len(), 1);
            assert!(!String::from_utf8_lossy(&shared.events[0].wire).contains("pixels"));
            Arc::clone(&frame.response)
        };
        assert!(!handle
            .publish_frame("test-session", 3, 1.0, 0.5, &source)
            .unwrap());
        let shared = handle.shared.lock().unwrap();
        assert!(Arc::ptr_eq(
            &old_wire,
            &shared.frame.as_ref().unwrap().response
        ));
        assert_eq!(shared.events.len(), 1);
    }

    #[test]
    fn failed_frame_reservations_preserve_accepted_state_and_release_the_store() {
        for failure in [
            FrameAllocation::Response,
            FrameAllocation::Source,
            FrameAllocation::Ledger,
            FrameAllocation::Claim,
        ] {
            let surface = WebSurface::localhost(0).unwrap();
            let handle = surface.handle();
            let old = example_frame(1);
            handle.publish_frame("reserved", 1, 2.0, 1.0, &old).unwrap();
            handle.set_state_json(json!({"sessionId":"reserved","traceCount":7}));
            handle.set_presentation(json!({"revision":1,"generation":1}));
            let before = handle.state();
            let old_wire = Arc::clone(
                &handle
                    .shared
                    .lock()
                    .unwrap()
                    .frame
                    .as_ref()
                    .unwrap()
                    .response,
            );
            let mut applied = false;
            let rejected = (|| -> Result<(), String> {
                let reservation = handle.reserve_frame_using(
                    "reserved",
                    2,
                    2.0,
                    1.0,
                    2,
                    1,
                    old.pixels.len(),
                    |allocation| {
                        if allocation == failure {
                            Err(format!("injected {allocation:?} allocation failure"))
                        } else {
                            Ok(())
                        }
                    },
                )?;
                applied = true;
                reservation.publish(&old, 2, 1.0)
            })();
            assert!(rejected.unwrap_err().contains("injected"));
            assert!(!applied, "{failure:?} failed before the runtime boundary");
            assert_eq!(handle.state(), before);
            {
                let shared = handle.shared.lock().unwrap();
                assert_eq!(shared.next_transport_frame, 2);
                assert_eq!(shared.events.len(), 1);
                assert_eq!(shared.frame.as_ref().unwrap().snapshot, old);
                assert!(Arc::ptr_eq(
                    &old_wire,
                    &shared.frame.as_ref().unwrap().response
                ));
            }
            // A failed source/ledger allocation drops all earlier buffers
            // and its guard. The next ordinary publication still succeeds.
            let mut next = old.clone();
            next.frame_id = 2;
            handle
                .reserve_frame_using("reserved", 2, 2.0, 1.0, 2, 1, next.pixels.len(), |_| Ok(()))
                .unwrap()
                .publish(&next, 2, 1.0)
                .unwrap();
            assert_eq!(
                handle
                    .shared
                    .lock()
                    .unwrap()
                    .frame
                    .as_ref()
                    .unwrap()
                    .metadata["frameId"],
                2
            );
        }
    }

    #[test]
    fn dropped_and_exhausted_frame_reservations_do_not_consume_a_sequence() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let old = example_frame(1);
        handle.publish_frame("reserved", 1, 2.0, 1.0, &old).unwrap();
        drop(handle.reserve_frame("reserved", 2, 2.0, 1.0, 2, 1).unwrap());
        assert_eq!(handle.shared.lock().unwrap().next_transport_frame, 2);
        handle.shared.lock().unwrap().next_transport_frame = u64::MAX;
        assert!(
            matches!(handle.reserve_frame("reserved",2,2.0,1.0,2,1),Err(error) if error.contains("sequence exhausted"))
        );
        assert!(
            matches!(handle.reserve_frame(&"x".repeat(MAX_FRAME_SESSION_BYTES+1),2,2.0,1.0,2,1),Err(error) if error.contains("invalid"))
        );
        let shared = handle.shared.lock().unwrap();
        assert_eq!(shared.frame.as_ref().unwrap().snapshot, old);
        assert_eq!(shared.events.len(), 1);
    }

    #[test]
    fn reserved_metadata_bounds_cover_fully_escaped_session_ids_and_maximum_counters() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let session = "\u{0001}".repeat(MAX_FRAME_SESSION_BYTES);
        let source = RenderSnapshot {
            frame_id: u64::MAX,
            width: 1,
            height: 1,
            stride: 4,
            format: "rgba8".into(),
            pixels: vec![1, 2, 3, 4],
        };
        handle
            .reserve_frame(&session, u64::MAX, 1.0, 1.0, 1, 1)
            .unwrap()
            .publish(&source, u64::MAX, f64::MAX)
            .unwrap();
        let shared = handle.shared.lock().unwrap();
        let frame = shared.frame.as_ref().unwrap();
        assert_eq!(frame.metadata["sessionId"], session);
        assert!(frame.response.len() <= frame.response.capacity());
        assert_eq!(frame.metadata["sourceFrameId"], u64::MAX);
    }

    #[test]
    fn scrolling_publishes_changed_pixels_with_the_same_source_frame_id() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let mut source = example_frame(41);
        assert!(handle
            .publish_frame_with_revision("scroll", 1, 2.0, 1.0, &source, 10)
            .unwrap());
        let first = handle
            .shared
            .lock()
            .unwrap()
            .frame
            .as_ref()
            .unwrap()
            .metadata
            .clone();
        source.pixels[0] = 32;
        assert!(handle
            .publish_frame_with_revision("scroll", 1, 2.0, 1.0, &source, 11)
            .unwrap());
        let shared = handle.shared.lock().unwrap();
        let second = shared.frame.as_ref().unwrap();
        assert_eq!(first["sourceFrameId"], second.metadata["sourceFrameId"]);
        assert_eq!(first["frameId"], 1);
        assert_eq!(second.metadata["frameId"], 2);
        assert_eq!(second.metadata["renderRevision"], 11);
        assert_eq!(second.snapshot.pixels[0], 32);
        drop(shared);
        assert!(!handle
            .publish_frame_with_revision("scroll", 1, 2.0, 1.0, &source, 11)
            .unwrap());
        handle.clear_snapshot();
        assert!(handle
            .publish_frame_with_revision("scroll", 2, 2.0, 1.0, &source, 12)
            .unwrap());
        assert_eq!(
            handle
                .shared
                .lock()
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .metadata["frameId"],
            3,
            "clearing a cached image must not reset the session sequence"
        );
        assert!(handle
            .publish_frame_with_revision("new-session", 2, 2.0, 1.0, &source, 1)
            .unwrap());
        assert_eq!(
            handle
                .shared
                .lock()
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .metadata["frameId"],
            1
        );
    }

    #[test]
    fn invalid_frame_preserves_previous_binary_and_source_snapshot() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let source = example_frame(1);
        handle.publish_frame("a", 0, 2.0, 1.0, &source).unwrap();
        let old_wire = Arc::clone(
            &handle
                .shared
                .lock()
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .response,
        );
        let mut invalid = source.clone();
        invalid.frame_id = 2;
        invalid.width = 4097;
        assert!(handle.publish_frame("a", 1, 2.0, 1.0, &invalid).is_err());
        let shared = handle.shared.lock().unwrap();
        assert_eq!(shared.frame.as_ref().unwrap().snapshot, source);
        assert!(Arc::ptr_eq(
            &old_wire,
            &shared.frame.as_ref().unwrap().response
        ));
    }

    #[test]
    fn retained_slow_client_frames_have_a_global_cache_budget() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let mut frame = RenderSnapshot {
            frame_id: 0,
            width: 2048,
            height: 1024,
            stride: 8192,
            format: "rgba8-premultiplied".into(),
            pixels: vec![255; 2048 * 1024 * 4],
        };
        let mut slow_clients = Vec::new();
        for id in 1..=5 {
            frame.frame_id = id;
            handle
                .publish_frame("bounded", 0, 375.0, 667.0, &frame)
                .unwrap();
            slow_clients.push(Arc::clone(
                &handle
                    .shared
                    .lock()
                    .unwrap()
                    .frame
                    .as_ref()
                    .unwrap()
                    .response,
            ));
        }
        frame.frame_id = 6;
        assert!(handle
            .check_frame_capacity(frame.width, frame.height)
            .is_err());
        assert!(handle
            .publish_frame("bounded", 0, 375.0, 667.0, &frame)
            .unwrap_err()
            .contains("cache budget"));
        assert_eq!(
            handle
                .shared
                .lock()
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .snapshot
                .frame_id,
            5
        );
        drop(slow_clients);
        assert!(handle
            .publish_frame("bounded", 0, 375.0, 667.0, &frame)
            .unwrap());
        let shared = handle.shared.lock().unwrap();
        let retained = shared
            .retained_response_bytes
            .iter()
            .filter(|entry| entry.bytes.strong_count() > 0)
            .map(|entry| entry.length)
            .sum::<usize>()
            + shared.frame.as_ref().unwrap().snapshot.pixels.len();
        assert!(retained <= MAX_FRAME_CACHE_BYTES);
    }

    #[test]
    fn oversized_legacy_json_is_rejected_without_expanding_the_frame() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let frame = RenderSnapshot {
            frame_id: 1,
            width: 2048,
            height: 1024,
            stride: 8192,
            format: "rgba8-premultiplied".into(),
            pixels: vec![255; 2048 * 1024 * 4],
        };
        surface
            .handle()
            .publish_frame("large-json", 0, 375.0, 667.0, &frame)
            .unwrap();
        let address = surface.local_addr();
        let client = thread::spawn(move || {
            request(
                address,
                b"GET /api/snapshot HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        while !client.is_finished() {
            surface.poll().unwrap();
            surface.wait(Duration::from_millis(2)).unwrap();
        }
        let wire = String::from_utf8(client.join().unwrap()).unwrap();
        assert!(wire.starts_with("HTTP/1.1 503"));
        assert!(wire.contains("use /api/frame"));
        assert!(surface.handle().shared.lock().unwrap().snapshot.is_none());
    }

    #[test]
    fn legacy_json_capacity_stays_bounded_with_retained_slow_client_frames() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let mut source = RenderSnapshot {
            frame_id: 0,
            width: 512,
            height: 512,
            stride: 2048,
            format: "rgba8-premultiplied".into(),
            pixels: vec![255; 1024 * 1024],
        };
        let mut slow_clients = Vec::new();
        for id in 1..=54 {
            source.frame_id = id;
            handle
                .publish_frame("legacy-boundary", 1, 512.0, 512.0, &source)
                .unwrap();
            slow_clients.push(Arc::clone(
                &handle
                    .shared
                    .lock()
                    .unwrap()
                    .frame
                    .as_ref()
                    .unwrap()
                    .response,
            ));
        }
        {
            let shared = handle.shared.lock().unwrap();
            let snapshot = &shared.frame.as_ref().unwrap().snapshot;
            let retained = shared
                .retained_response_bytes
                .iter()
                .filter(|entry| entry.bytes.strong_count() > 0)
                .map(|entry| entry.length)
                .sum::<usize>();
            let body = bounded_snapshot_json(snapshot, retained).unwrap();
            // One MiB of 255s plus metadata crosses the 4 MiB power-of-two
            // boundary. serde_json::to_vec used to grow this buffer to 8 MiB.
            assert!(body.len() > 4 * 1024 * 1024);
            assert!(body.capacity() < 5 * 1024 * 1024);
            let response = encode_response(200, "application/json", &body);
            assert!(
                retained + snapshot.pixels.capacity() + body.capacity() + response.capacity()
                    <= MAX_FRAME_CACHE_BYTES
            );
            let body_start = find_bytes(&response, b"\r\n\r\n").unwrap() + 4;
            assert_eq!(&response[body_start..], body);
        }
        source.frame_id = 55;
        handle
            .publish_frame("legacy-boundary", 1, 512.0, 512.0, &source)
            .unwrap();
        slow_clients.push(Arc::clone(
            &handle
                .shared
                .lock()
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .response,
        ));
        {
            let shared = handle.shared.lock().unwrap();
            let retained = shared
                .retained_response_bytes
                .iter()
                .filter(|entry| entry.bytes.strong_count() > 0)
                .map(|entry| entry.length)
                .sum();
            assert!(
                bounded_snapshot_json(&shared.frame.as_ref().unwrap().snapshot, retained).is_err()
            );
            assert_eq!(shared.frame.as_ref().unwrap().snapshot.frame_id, 55);
            assert!(shared.snapshot.is_none());
        }
        drop(slow_clients);
        let shared = handle.shared.lock().unwrap();
        let retained = shared
            .retained_response_bytes
            .iter()
            .filter(|entry| entry.bytes.strong_count() > 0)
            .map(|entry| entry.length)
            .sum();
        assert!(bounded_snapshot_json(&shared.frame.as_ref().unwrap().snapshot, retained).is_ok());
    }

    #[test]
    fn presentation_http_receipt_is_not_a_commit_and_stale_writes_are_rejected() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.set_presentation(json!({"schemaVersion":1,"revision":4,"generation":8,"logicalWidth":375,"logicalHeight":667,"renderScale":2,"effectiveScale":2,"fps":60}));
        for (revision, status) in [(3, 409), (4, 202)] {
            let address = surface.local_addr();
            let body =
                json!({"revision":revision,"requestId":"density","renderScale":3}).to_string();
            let wire=format!("POST /api/presentation HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",body.len(),body);
            let client = thread::spawn(move || request(address, wire.as_bytes()));
            while !client.is_finished() {
                surface.poll().unwrap();
                surface.wait(Duration::from_millis(2)).unwrap();
            }
            let response = String::from_utf8(client.join().unwrap()).unwrap();
            assert!(
                response.starts_with(&format!("HTTP/1.1 {status}")),
                "{response}"
            );
        }
        let requests = handle.take_presentation_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["renderScale"], 3);
        assert_eq!(
            handle.presentation()["effectiveScale"],
            2,
            "HTTP receipt cannot apply runtime configuration"
        );
        assert!(handle.take_presentation_requests().is_empty());
    }

    #[test]
    fn readiness_drains_large_frame_without_a_fixed_sleep_per_write_budget() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let frame = RenderSnapshot {
            frame_id: 1,
            width: 750,
            height: 1334,
            stride: 3000,
            format: "rgba8-premultiplied".into(),
            pixels: vec![255; 750 * 1334 * 4],
        };
        handle
            .publish_frame("readiness", 0, 375.0, 667.0, &frame)
            .unwrap();
        let address = surface.local_addr();
        let client = thread::spawn(move || {
            request(
                address,
                b"GET /api/frame HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while !client.is_finished() && Instant::now() < deadline {
            surface.poll().unwrap();
            surface.wait(Duration::from_millis(16)).unwrap();
        }
        let response = client.join().unwrap();
        let start = find_bytes(&response, b"\r\n\r\n").unwrap() + 4;
        let metadata_len =
            u32::from_le_bytes(response[start..start + 4].try_into().unwrap()) as usize;
        assert_eq!(response.len() - start - 4 - metadata_len, 750 * 1334 * 4);
        assert!(surface.pending_responses.is_empty());
    }

    #[test]
    fn serves_state_and_snapshot() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let handle = surface.handle();
        handle.set_state_json(json!({"revision": 3, "status": "ready"}));
        handle.set_snapshot(json!({"width": 1, "height": 1, "pixels": [1,2,3,255]}));
        let client = thread::spawn(move || {
            request(
                address,
                b"GET /api/state HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let state = client.join().unwrap();
        assert!(String::from_utf8_lossy(&state).contains("\"revision\":3"));
        let client = thread::spawn(move || {
            request(
                address,
                b"GET /api/snapshot HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let snapshot = client.join().unwrap();
        assert!(String::from_utf8_lossy(&snapshot).contains("\"pixels\":[1,2,3,255]"));
    }

    #[test]
    fn repeated_readiness_waits_preserve_standard_socket_io() {
        let mut surface = WebSurface::localhost(0).unwrap();
        for _ in 0..3 {
            for _ in 0..3 {
                surface.wait(Duration::from_millis(1)).unwrap();
                surface.poll().unwrap();
            }
            let address = surface.local_addr();
            let client = thread::spawn(move || {
                request(address, b"GET /api/state HTTP/1.1\r\nHost: localhost\r\n\r\n")
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            while !client.is_finished() && Instant::now() < deadline {
                surface.poll().unwrap();
                surface.wait(Duration::from_millis(2)).unwrap();
            }
            assert!(client.is_finished(), "HTTP stalled after a readiness wait");
            let response = String::from_utf8(client.join().unwrap()).unwrap();
            assert!(response.starts_with("HTTP/1.1 200"), "{response}");
            assert!(response.contains("\"status\":\"starting\""), "{response}");
        }
    }

    #[test]
    fn formats_ipv6_url_with_authority_brackets() {
        let surface = WebSurface::bind(IpAddr::V6(std::net::Ipv6Addr::LOCALHOST), 0).unwrap();
        assert!(
            surface.url().starts_with("http://[::1]:"),
            "{}",
            surface.url()
        );
        assert!(surface.url().ends_with('/'));
    }

    #[test]
    fn serves_same_origin_web_embedding_placeholder() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let client = thread::spawn(move || {
            request(address, b"GET /embed HTTP/1.1\r\nHost: localhost\r\n\r\n")
        });
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let response = String::from_utf8(client.join().unwrap()).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.contains("<title>Portable runtime embed</title>"));
    }

    #[test]
    fn admitted_http_and_sse_connections_disable_nagle() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let mut peer = TcpStream::connect(surface.local_addr()).unwrap();
        let peer_address = peer.local_addr().unwrap();
        peer.write_all(b"GET /api/st").unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let admitted = surface.poll().unwrap();
            if !surface.pending_requests.is_empty() {
                break;
            }
            // A connect/write does not promise that this nonblocking accept
            // already observes the connection. Only wait before admission;
            // losing an admitted fragmented request remains a hard failure.
            assert_eq!(admitted, 0, "an admitted HTTP request disappeared");
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "HTTP admission readiness timed out");
            surface.wait(remaining).unwrap();
        }
        assert_eq!(surface.pending_requests.len(), 1);
        assert_eq!(
            surface.pending_requests[0].stream.peer_addr().unwrap(),
            peer_address,
            "the inspected HTTP owner must belong to this client"
        );
        assert!(surface.pending_requests[0].stream.nodelay().unwrap());
        let response_owner = surface.pending_requests[0].stream.try_clone().unwrap();
        assert!(
            response_owner.nodelay().unwrap(),
            "HTTP response clones must retain low-latency TCP configuration"
        );
        let mut events = TcpStream::connect(surface.local_addr()).unwrap();
        let events_address = events.local_addr().unwrap();
        events
            .write_all(b"GET /api/events HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut events_admitted = false;
        loop {
            events_admitted |= surface.poll().unwrap() != 0;
            if !surface.clients.is_empty() {
                break;
            }
            let events_pending = surface
                .pending_requests
                .iter()
                .any(|request| request.stream.peer_addr().unwrap() == events_address);
            assert!(
                !events_admitted || events_pending,
                "an admitted SSE request disappeared before ownership transfer"
            );
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "SSE admission readiness timed out");
            surface.wait(remaining).unwrap();
        }
        assert_eq!(surface.clients.len(), 1);
        assert_eq!(
            surface.clients[0].stream.peer_addr().unwrap(),
            events_address,
            "the inspected SSE owner must belong to this client"
        );
        assert!(
            surface.clients[0].stream.nodelay().unwrap(),
            "SSE notices must not wait for Nagle/delayed ACK"
        );
        assert_eq!(surface.pending_requests.len(), 1);
        assert_eq!(
            surface.pending_requests[0].stream.peer_addr().unwrap(),
            peer_address,
            "SSE admission must retain the original fragmented HTTP request"
        );
    }

    #[test]
    fn retains_a_fragmented_http_request_until_complete() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let mut client = TcpStream::connect(address).unwrap();
        client.write_all(b"GET /api/st").unwrap();
        // The first poll accepts the connection before the request headers
        // arrive. The server must retain the socket rather than resetting it.
        surface.poll().unwrap();
        client
            .write_all(b"ate HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();

        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut response = Vec::new();
        for _ in 0..20 {
            surface.poll().unwrap();
            let mut chunk = [0_u8; 4096];
            match client.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => response.extend_from_slice(&chunk[..read]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) if error.kind() == ErrorKind::TimedOut => break,
                Err(error) => panic!("fragmented request failed: {error}"),
            }
            if response
                .windows(b"\r\n\r\n".len())
                .any(|window| window == b"\r\n\r\n")
            {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(String::from_utf8_lossy(&response).contains("HTTP/1.1 200 OK"));
    }

    #[test]
    fn retains_a_fragmented_bridge_body_until_complete() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        surface.set_local_bridge_handler(Box::new(|body| {
            assert_eq!(
                body,
                br#"{"op":"diagnostic","payload":{"part":"complete"}}"#
            );
            Ok(br#"{"ok":true,"received":"complete"}"#.to_vec())
        }));

        let body = br#"{"op":"diagnostic","payload":{"part":"complete"}}"#;
        let header = format!(
            "POST /api/bridge HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let split = body.len() / 2;
        let mut client = TcpStream::connect(address).unwrap();
        client.write_all(header.as_bytes()).unwrap();
        client.write_all(&body[..split]).unwrap();

        // The server must keep the accepted socket pending while the body is
        // incomplete.  A real browser can split a JSON request across several
        // TCP packets even when the headers arrived in one packet.
        surface.poll().unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let mut partial = [0_u8; 256];
        assert!(matches!(
            client.read(&mut partial),
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
        ));

        client.write_all(&body[split..]).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut response = Vec::new();
        for _ in 0..40 {
            surface.poll().unwrap();
            let mut chunk = [0_u8; 4096];
            match client.read(&mut chunk) {
                Ok(0) => break,
                Ok(read) => response.extend_from_slice(&chunk[..read]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) if error.kind() == ErrorKind::TimedOut => {}
                Err(error) => panic!("fragmented bridge request failed: {error}"),
            }
            if response
                .windows(b"received".len())
                .any(|window| window == b"received")
            {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        let text = String::from_utf8_lossy(&response);
        assert!(
            text.contains("HTTP/1.1 200 OK"),
            "unexpected response: {text}"
        );
        assert!(text.contains("received"), "missing bridge result: {text}");
    }

    #[test]
    fn serves_large_snapshot_without_truncation() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let handle = surface.handle();
        let pixels = vec![255_u8; 375 * 667 * 4];
        handle.set_snapshot(json!({
            "width": 375,
            "height": 667,
            "stride": 1500,
            "format": "rgba8-premultiplied",
            "frame_id": 1,
            "pixels": pixels,
        }));
        let client = thread::spawn(move || {
            request(
                address,
                b"GET /api/snapshot HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        for _ in 0..40 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let response = client.join().unwrap();
        let header_end = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("HTTP response headers");
        let body = response.len() - header_end - 4;
        assert!(body > 375 * 667 * 4);
        let wire = String::from_utf8(response).unwrap();
        assert!(wire.contains("\"width\":375"));
        assert!(wire.contains("\"height\":667"));
    }

    fn assert_partial_snapshot_disconnect_is_isolated(reset: bool) {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        surface
            .handle()
            .set_state_json(json!({"status": "ready", "revision": 7}));
        surface.handle().set_snapshot(json!({
            "width": 512, "height": 512, "stride": 2048,
            "pixels": vec![255_u8; 512 * 512 * 4],
        }));
        surface.listener.set_nonblocking(false).unwrap();
        let client = thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            stream
                .write_all(b"GET /api/snapshot HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .unwrap();
            let mut prefix = vec![0_u8; 8192];
            stream.read_exact(&mut prefix).unwrap();
            let header_end = find_bytes(&prefix, b"\r\n\r\n").unwrap();
            assert!(prefix.starts_with(b"HTTP/1.1 200 OK"));
            assert!(parse_content_length(&prefix[..header_end]) > prefix.len());
            #[cfg(unix)]
            if reset {
                use std::os::fd::AsRawFd;
                let linger = nix::libc::linger {
                    l_onoff: 1,
                    l_linger: 0,
                };
                // Abort the real TCP connection after part of the HTTP body
                // has arrived; this deterministically exercises ECONNRESET.
                let result = unsafe {
                    nix::libc::setsockopt(
                        stream.as_raw_fd(),
                        nix::libc::SOL_SOCKET,
                        nix::libc::SO_LINGER,
                        (&linger as *const nix::libc::linger).cast(),
                        std::mem::size_of_val(&linger) as nix::libc::socklen_t,
                    )
                };
                assert_eq!(result, 0);
            }
            if !reset {
                stream.shutdown(std::net::Shutdown::Both).unwrap();
            }
            drop(stream);
            request(
                address,
                b"GET /api/state HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        let (stream, _) = surface.listener.accept().unwrap();
        surface.listener.set_nonblocking(true).unwrap();
        stream.set_nonblocking(true).unwrap();
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let send_buffer: nix::libc::c_int = 4096;
            // Keep the response larger than the send buffer so the client
            // closes while write_all is still sending, on every test run.
            let result = unsafe {
                nix::libc::setsockopt(
                    stream.as_raw_fd(),
                    nix::libc::SOL_SOCKET,
                    nix::libc::SO_SNDBUF,
                    (&send_buffer as *const nix::libc::c_int).cast(),
                    std::mem::size_of_val(&send_buffer) as nix::libc::socklen_t,
                )
            };
            assert_eq!(result, 0);
        }
        surface.pending_requests.push(PendingRequest {
            stream,
            buffer: Vec::new(),
            accepted_at: Instant::now(),
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !client.is_finished() && Instant::now() < deadline {
            surface
                .poll()
                .expect("one cancelled snapshot must not stop the HTTP surface");
            thread::sleep(Duration::from_millis(2));
        }
        let response = String::from_utf8(client.join().unwrap()).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.contains("\"revision\":7"));
        assert!(surface.pending_requests.is_empty());
    }

    #[test]
    fn partial_snapshot_close_does_not_stop_other_http_clients() {
        assert_partial_snapshot_disconnect_is_isolated(false);
    }

    #[cfg(unix)]
    #[test]
    fn partial_snapshot_reset_does_not_stop_other_http_clients() {
        assert_partial_snapshot_disconnect_is_isolated(true);
    }

    #[test]
    fn stalled_snapshot_client_does_not_block_state_sse_or_shutdown() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let handle = surface.handle();
        handle.set_state_json(json!({"status": "ready", "revision": 9}));
        // This opaque field keeps serialization cheap while producing a
        // response much larger than a TCP send window, like real RGBA JSON.
        handle.set_snapshot(json!({"pixels": "x".repeat(4 * 1024 * 1024)}));

        let mut stalled = TcpStream::connect(address).unwrap();
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let receive_buffer: nix::libc::c_int = 4096;
            let result = unsafe {
                nix::libc::setsockopt(
                    stalled.as_raw_fd(),
                    nix::libc::SOL_SOCKET,
                    nix::libc::SO_RCVBUF,
                    (&receive_buffer as *const nix::libc::c_int).cast(),
                    std::mem::size_of_val(&receive_buffer) as nix::libc::socklen_t,
                )
            };
            assert_eq!(result, 0);
        }
        stalled
            .write_all(b"GET /api/snapshot HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        surface.listener.set_nonblocking(false).unwrap();
        let (stream, _) = surface.listener.accept().unwrap();
        surface.listener.set_nonblocking(true).unwrap();
        stream.set_nonblocking(true).unwrap();
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let send_buffer: nix::libc::c_int = 4096;
            let result = unsafe {
                nix::libc::setsockopt(
                    stream.as_raw_fd(),
                    nix::libc::SOL_SOCKET,
                    nix::libc::SO_SNDBUF,
                    (&send_buffer as *const nix::libc::c_int).cast(),
                    std::mem::size_of_val(&send_buffer) as nix::libc::socklen_t,
                )
            };
            assert_eq!(result, 0);
        }
        surface.pending_requests.push(PendingRequest {
            stream,
            buffer: Vec::new(),
            accepted_at: Instant::now(),
        });
        // A bounded watchdog makes a regression fail instead of hanging the
        // test runner forever inside the old blocking write_all call.
        let watchdog_stream = stalled.try_clone().unwrap();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let watchdog = thread::spawn(move || {
            let _ = stop_rx.recv_timeout(Duration::from_secs(2));
            let _ = watchdog_stream.shutdown(std::net::Shutdown::Both);
        });
        let started = Instant::now();
        surface.poll().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "a stopped snapshot reader blocked the shared event loop"
        );
        assert_eq!(surface.pending_responses.len(), 1);

        let state_client = thread::spawn(move || {
            request(
                address,
                b"GET /api/state HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        let mut events = TcpStream::connect(address).unwrap();
        events
            .write_all(b"GET /api/events HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        events.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut wire = Vec::new();
        let mut published = false;
        while Instant::now() < deadline {
            surface.poll().unwrap();
            let mut chunk = [0_u8; 4096];
            match events.read(&mut chunk) {
                Ok(read) => wire.extend_from_slice(&chunk[..read]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => panic!("SSE read failed: {error}"),
            }
            if !published && find_bytes(&wire, b"\r\n\r\n").is_some() {
                handle.publish("reload", json!({"revision": 10}));
                published = true;
            }
            if state_client.is_finished()
                && String::from_utf8_lossy(&wire).contains("event: reload\n")
            {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(String::from_utf8_lossy(&state_client.join().unwrap()).contains("\"revision\":9"));
        assert!(String::from_utf8_lossy(&wire).contains("event: reload\n"));
        // Dropping a surface must immediately close its queued sockets. This
        // is the path taken after the supervisor observes a shutdown signal.
        let shutdown_started = Instant::now();
        drop(surface);
        assert!(shutdown_started.elapsed() < Duration::from_secs(1));
        stop_tx.send(()).unwrap();
        watchdog.join().unwrap();
    }

    #[test]
    fn unfinished_http_connections_are_bounded_and_expire() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let mut peers = Vec::new();
        for _ in 0..MAX_HTTP_CONNECTIONS {
            peers.push(TcpStream::connect(surface.local_addr()).unwrap());
        }
        surface.poll().unwrap();
        assert_eq!(surface.pending_requests.len(), MAX_HTTP_CONNECTIONS);
        let mut excess = TcpStream::connect(surface.local_addr()).unwrap();
        excess.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut rejected = false;
        while Instant::now() < deadline {
            surface.poll().unwrap();
            match excess.read(&mut [0_u8; 1]) {
                Ok(0) => {
                    rejected = true;
                    break;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                outcome => panic!("unexpected excess-connection result: {outcome:?}"),
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(rejected, "excess HTTP connection was not closed");
        for request in &mut surface.pending_requests {
            request.accepted_at = Instant::now() - HTTP_DEADLINE;
        }
        surface.poll().unwrap();
        assert!(surface.pending_requests.is_empty());

        let peer = TcpStream::connect(surface.local_addr()).unwrap();
        surface.listener.set_nonblocking(false).unwrap();
        let (stream, _) = surface.listener.accept().unwrap();
        surface.listener.set_nonblocking(true).unwrap();
        surface
            .queue_response(&stream, 200, "text/plain", b"expired")
            .unwrap();
        surface.pending_responses[0].queued_at = Instant::now() - HTTP_DEADLINE;
        surface.flush_responses();
        assert!(surface.pending_responses.is_empty());
        drop((peer, peers));
    }

    #[cfg(unix)]
    #[test]
    fn writable_clients_receive_multiple_fair_quanta_in_one_io_slice() {
        use std::os::fd::AsRawFd;
        let mut surface = WebSurface::localhost(0).unwrap();
        surface.listener.set_nonblocking(false).unwrap();
        let mut readers = Vec::new();
        const CLIENTS: usize = 2;
        const BODY: usize = 4 * 1024 * 1024;
        for byte in 0..CLIENTS {
            let mut peer = TcpStream::connect(surface.local_addr()).unwrap();
            let (stream, _) = surface.listener.accept().unwrap();
            let capacity: nix::libc::c_int = 1024 * 1024;
            // Ensure the test exercises writable fairness turns rather than
            // the OS default's smaller send window. Real browser throughput
            // acceptance is measured independently on the development loop.
            let result = unsafe {
                nix::libc::setsockopt(
                    stream.as_raw_fd(),
                    nix::libc::SOL_SOCKET,
                    nix::libc::SO_SNDBUF,
                    (&capacity as *const nix::libc::c_int).cast(),
                    std::mem::size_of_val(&capacity) as nix::libc::socklen_t,
                )
            };
            assert_eq!(result, 0);
            surface
                .queue_response_bytes(&stream, vec![byte as u8; BODY])
                .unwrap();
            readers.push(thread::spawn(move || {
                peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut bytes = Vec::new();
                peer.read_to_end(&mut bytes).unwrap();
                assert_eq!(bytes, vec![byte as u8; BODY]);
            }));
        }
        surface.listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut largest_slice = 0;
        while !surface.pending_responses.is_empty() && Instant::now() < deadline {
            let remaining = |surface: &WebSurface| {
                surface
                    .pending_responses
                    .iter()
                    .map(|response| response.body.bytes().len() - response.offset)
                    .sum::<usize>()
            };
            let before = remaining(&surface);
            surface.flush_responses();
            largest_slice = largest_slice.max(before - remaining(&surface));
            surface.wait(Duration::from_millis(1)).unwrap();
        }
        assert!(surface.pending_responses.is_empty());
        for reader in readers {
            reader.join().unwrap();
        }
        assert!(largest_slice>CLIENTS*RESPONSE_WRITE_BUDGET,"writable responses paid a complete host iteration for every fairness quantum: {largest_slice}");
    }

    #[test]
    fn queued_http_responses_reject_snapshot_byte_budget_overflow() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let _peer = TcpStream::connect(surface.local_addr()).unwrap();
        surface.listener.set_nonblocking(false).unwrap();
        let (stream, _) = surface.listener.accept().unwrap();
        surface.listener.set_nonblocking(true).unwrap();
        // Represent occupied response capacity without transmitting it. The
        // next request must receive a bounded rejection, not retain another
        // full frame for a client that may never read it.
        surface
            .queue_response_bytes(&stream, vec![0; MAX_RESPONSE_BYTES - 512])
            .unwrap();
        surface
            .queue_response(&stream, 200, "image/raw", &[255; 1024])
            .unwrap();
        let rejection = surface.pending_responses[1].body.bytes();
        assert!(rejection.len() < 512);
        assert!(rejection.starts_with(b"HTTP/1.1 503 Service Unavailable"));
        assert!(String::from_utf8_lossy(rejection).contains("byte budget exceeded"));
        assert!(
            surface
                .pending_responses
                .iter()
                .map(|response| response.body.bytes().len())
                .sum::<usize>()
                <= MAX_RESPONSE_BYTES
        );
    }

    #[test]
    fn only_connection_loss_errors_are_suppressed() {
        for kind in [
            ErrorKind::BrokenPipe,
            ErrorKind::ConnectionReset,
            ErrorKind::ConnectionAborted,
            ErrorKind::NotConnected,
            ErrorKind::UnexpectedEof,
            ErrorKind::WriteZero,
        ] {
            assert!(is_client_disconnect(&io::Error::from(kind)));
        }
        for kind in [
            ErrorKind::InvalidInput,
            ErrorKind::PermissionDenied,
            ErrorKind::OutOfMemory,
            ErrorKind::Unsupported,
            ErrorKind::Other,
        ] {
            assert!(!is_client_disconnect(&io::Error::from(kind)));
        }
    }

    #[test]
    fn queues_bridge_request_and_publishes_sse_event() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let handle = surface.handle();
        let body = br#"{"op":"app.init"}"#;
        let wire_request = format!(
            "POST /api/bridge HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            std::str::from_utf8(body).unwrap()
        );
        let client = thread::spawn(move || request(address, wire_request.as_bytes()));
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let response = client.join().unwrap();
        assert!(String::from_utf8_lossy(&response).contains("queued"));
        assert_eq!(handle.take_bridge_requests(), vec![body.to_vec()]);
    }

    #[test]
    fn direct_bridge_handler_publishes_response_to_sse_observers() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        surface.set_bridge_handler(Box::new(|body| {
            assert_eq!(body, br#"{"op":"app.init"}"#);
            Ok(br#"{"ok":true,"messages":[]}"#.to_vec())
        }));

        let body = br#"{"op":"app.init"}"#;
        let wire_request = format!(
            "POST /api/bridge HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            std::str::from_utf8(body).unwrap()
        );
        let client = thread::spawn(move || request(address, wire_request.as_bytes()));
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let response = String::from_utf8(client.join().unwrap()).unwrap();
        assert!(response.contains("\"ok\":true"));

        // The handler path must be observable by a newly connected inspector
        // just like the queued path. Requesting since=0 replays the retained
        // response event without requiring a live client during POST.
        let mut sse = TcpStream::connect(surface.local_addr()).unwrap();
        sse.write_all(b"GET /api/events?since=0 HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        sse.set_nonblocking(true).unwrap();
        let mut wire = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            surface.poll().unwrap();
            let mut chunk = [0_u8; 4096];
            loop {
                match sse.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => wire.extend_from_slice(&chunk[..read]),
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(error) => panic!("SSE bridge response read failed: {error}"),
                }
            }
            if wire
                .windows(b"event: bridge\n".len())
                .any(|window| window == b"event: bridge\n")
            {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        let text = String::from_utf8_lossy(&wire);
        assert!(
            text.contains("event: bridge\n"),
            "missing bridge SSE event: {text}"
        );
        assert!(
            text.contains("\"ok\":true"),
            "missing bridge payload: {text}"
        );
    }

    #[test]
    fn local_bridge_handler_supports_thread_affine_runtime_callbacks() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        surface.set_local_bridge_handler(Box::new(|body| {
            assert_eq!(body, br#"{"op":"diagnostic"}"#);
            Ok(br#"{"ok":true,"local":true}"#.to_vec())
        }));

        let body = br#"{"op":"diagnostic"}"#;
        let wire_request = format!(
            "POST /api/bridge HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            std::str::from_utf8(body).unwrap()
        );
        let client = thread::spawn(move || request(address, wire_request.as_bytes()));
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let response = String::from_utf8(client.join().unwrap()).unwrap();
        assert!(
            response.contains("\"local\":true"),
            "unexpected local bridge response: {response}"
        );
    }

    #[test]
    fn retains_diagnostics_in_state_until_successful_reload_clears_them() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.set_state_json(json!({"revision": 4, "status": "ready"}));
        handle.publish_diagnostic(DevDiagnostic::error(4, "BUILD_FAILED", "invalid manifest"));

        let state = handle.state();
        assert_eq!(state["revision"], 4);
        assert_eq!(state["diagnostics"][0]["code"], "BUILD_FAILED");

        handle.clear_diagnostics();
        assert_eq!(handle.state()["diagnostics"], json!([]));
        handle.set_state_json(json!({"revision": 5, "status": "ready"}));
        let state = handle.state();
        assert_eq!(state["status"], "ready");
        assert_eq!(state["diagnosticHistory"]["schemaVersion"], 1);
        assert_eq!(
            state["diagnosticHistory"]["records"][0]["code"],
            "BUILD_FAILED"
        );
        assert_eq!(state["diagnosticHistory"]["totalRecords"], 1);
        assert_eq!(state["diagnosticHistory"]["complete"], true);
    }

    #[test]
    fn active_errors_survive_ready_frame_publication_until_recovery() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        handle.set_state_json(json!({"revision": 4, "status": "ready"}));
        handle.publish_diagnostic(DevDiagnostic::error(4, "ERR_ENGINE", "timer failed"));
        handle.set_state_json(json!({"revision": 4, "status": "ready", "traceCount": 9}));
        assert_eq!(handle.state()["status"], "error");
        assert_eq!(handle.state()["traceCount"], 9);
        handle.set_state_json(json!({"status": "stopped"}));
        assert_eq!(handle.state()["status"], "stopped");
        handle.clear_diagnostics();
        handle.set_state_json(json!({"revision": 5, "status": "ready"}));
        assert_eq!(handle.state()["status"], "ready");
        assert_eq!(
            handle.state()["diagnosticHistory"]["records"][0]["message"],
            "timer failed"
        );
    }

    #[test]
    fn diagnostic_journal_is_bounded_and_reports_evicted_history() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        for revision in 0..300 {
            handle.publish_diagnostic(DevDiagnostic::error(revision, "BUILD_FAILED", "bad build"));
        }
        let state = handle.state();
        let history = &state["diagnosticHistory"];
        assert_eq!(state["diagnostics"].as_array().unwrap().len(), 64);
        assert_eq!(history["records"].as_array().unwrap().len(), 256);
        assert_eq!(history["records"][0]["revision"], 44);
        assert_eq!(history["totalRecords"], 300);
        assert_eq!(history["droppedRecords"], 44);
        assert_eq!(history["complete"], false);
        handle.clear_diagnostics();
        assert_eq!(handle.state()["diagnosticHistory"], *history);
    }

    #[test]
    fn diagnostic_journal_limits_bytes_and_preserves_recent_small_records() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        for revision in 0..3 {
            handle.publish_diagnostic(DevDiagnostic::error(
                revision,
                "LARGE_ERROR",
                "x".repeat(200 * 1024),
            ));
        }
        // An oversized record is still an active overlay diagnostic, but
        // cannot evict the complete useful journal merely by arriving last.
        handle.publish_diagnostic(DevDiagnostic::error(
            3,
            "OVERSIZED_ERROR",
            "x".repeat(MAX_DIAGNOSTIC_HISTORY_BYTES),
        ));
        let state = handle.state();
        assert_eq!(state["diagnostics"].as_array().unwrap().len(), 4);
        let history = &state["diagnosticHistory"];
        assert_eq!(history["records"].as_array().unwrap().len(), 2);
        assert_eq!(history["records"][0]["revision"], 1);
        assert_eq!(history["records"][1]["revision"], 2);
        assert_eq!(history["totalRecords"], 4);
        assert_eq!(history["droppedRecords"], 2);
        assert_eq!(history["complete"], false);
    }

    #[test]
    fn snapshot_history_retains_only_latest_frame_and_one_small_notice() {
        let surface = WebSurface::localhost(0).unwrap();
        let handle = surface.handle();
        let mut previous = None;
        for frame in 0..64 {
            handle.publish(
                "snapshot",
                json!({
                    "frame_id": frame,
                    "width": 64,
                    "height": 64,
                    "stride": 256,
                    "format": "rgba8-premultiplied",
                    "pixels": vec![frame as u8; 64 * 64 * 4],
                }),
            );
            if let Some(previous) = previous {
                assert!(std::sync::Weak::upgrade(&previous).is_none());
            }
            let shared = handle.shared.lock().unwrap();
            let snapshot = shared.snapshot.as_ref().unwrap();
            assert_eq!(Arc::strong_count(snapshot), 1);
            assert_eq!(shared.events.len(), 1);
            assert!(shared.event_bytes < 512);
            let notice = std::str::from_utf8(&shared.events[0].wire).unwrap();
            assert!(!notice.contains("pixels"));
            let payload: Value = serde_json::from_str(
                notice
                    .lines()
                    .find_map(|line| line.strip_prefix("data: "))
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(payload["frameId"], frame);
            assert_eq!(payload["url"], "/api/snapshot");
            assert_eq!(payload["width"], 64);
            previous = Some(Arc::downgrade(snapshot));
        }
    }

    #[test]
    fn published_frame_is_available_through_snapshot_endpoint() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let handle = surface.handle();
        handle.publish("snapshot", json!({"frame_id": 1, "pixels": [0, 0, 0, 255]}));
        handle.publish("snapshot", json!({"frameId": 2, "pixels": [2, 3, 4, 255]}));
        let client = thread::spawn(move || {
            request(
                address,
                b"GET /api/snapshot HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let response = client.join().unwrap();
        let body = find_bytes(&response, b"\r\n\r\n").unwrap() + 4;
        let snapshot: Value = serde_json::from_slice(&response[body..]).unwrap();
        assert_eq!(snapshot["frameId"], 2);
        assert_eq!(snapshot["pixels"], json!([2, 3, 4, 255]));
        let shared = handle.shared.lock().unwrap();
        assert!(String::from_utf8_lossy(&shared.events[0].wire).contains("\"frameId\":2"));
    }

    #[test]
    fn replay_has_a_byte_budget_and_reports_oversized_events() {
        let mut shared = Shared::default();
        for _ in 0..300 {
            shared.publish(
                "diagnostic".into(),
                json!({"message": "x".repeat(16 * 1024)}),
            );
        }
        assert!(shared.events.len() < MAX_EVENTS);
        assert!(shared.event_bytes <= MAX_EVENT_BYTES);
        assert_eq!(
            shared.event_bytes,
            shared
                .events
                .iter()
                .map(|event| event.wire.len())
                .sum::<usize>()
        );
        shared.publish(
            "bridge".into(),
            json!({"data": "x".repeat(MAX_EVENT_BYTES)}),
        );
        let last = shared.events.back().unwrap();
        assert_eq!(last.kind, "error");
        assert!(String::from_utf8_lossy(&last.wire).contains("ERR_DEV_EVENT_TOO_LARGE"));
        assert!(shared.event_bytes <= MAX_EVENT_BYTES);
    }

    #[test]
    fn slow_sse_client_keeps_one_shared_bounded_batch() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let _peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let mut client = SseClient {
            stream,
            cursor: 0,
            pending: VecDeque::new(),
            binding: None,
        };
        let mut shared = Shared::default();
        for _ in 0..200 {
            shared.publish(
                "diagnostic".into(),
                json!({"message": "x".repeat(16 * 1024)}),
            );
        }
        client.queue_events(&shared.events);
        let queued = client.pending.len();
        let retained = Arc::downgrade(&client.pending[0].bytes);
        let bytes: usize = client
            .pending
            .iter()
            .map(|pending| pending.bytes.len())
            .sum();
        assert!(bytes <= MAX_EVENT_BYTES);
        assert!(Arc::ptr_eq(
            &client.pending[0].bytes,
            &shared.events[0].wire
        ));
        for _ in 0..200 {
            shared.publish(
                "diagnostic".into(),
                json!({"message": "y".repeat(16 * 1024)}),
            );
            client.queue_events(&shared.events);
        }
        assert_eq!(client.pending.len(), queued);
        assert_eq!(
            client
                .pending
                .iter()
                .map(|pending| pending.bytes.len())
                .sum::<usize>(),
            bytes
        );
        assert!(retained.upgrade().is_some());
        client.pending.clear();
        assert!(retained.upgrade().is_none());
        client.queue_events(&shared.events);
        assert!(Arc::ptr_eq(
            &client.pending[0].bytes,
            &shared.events[0].wire
        ));
    }

    #[test]
    fn sse_rejects_clients_over_connection_budget() {
        let mut surface = WebSurface::localhost(0).unwrap();
        // This test admits sockets directly without the nonblocking poll
        // loop; wait for each connect to reach the listener before accept.
        surface.listener.set_nonblocking(false).unwrap();
        let mut peers = Vec::new();
        for _ in 0..MAX_SSE_CLIENTS {
            let peer = TcpStream::connect(surface.local_addr()).unwrap();
            let (mut stream, _) = surface.listener.accept().unwrap();
            surface.start_sse(&mut stream, None).unwrap();
            peers.push(peer);
        }
        let mut peer = TcpStream::connect(surface.local_addr()).unwrap();
        let (mut stream, _) = surface.listener.accept().unwrap();
        surface.start_sse(&mut stream, None).unwrap();
        drop(stream);
        surface.flush_responses();
        peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let mut response = String::new();
        peer.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 503 Service Unavailable"));
        assert_eq!(surface.clients.len(), MAX_SSE_CLIENTS);
        drop(peers);
        // Closed, idle EventSource connections must release their admission
        // slots even when no new render events need to be written.
        let deadline = Instant::now() + Duration::from_secs(1);
        while !surface.clients.is_empty() && Instant::now() < deadline {
            surface.flush_events();
            thread::sleep(Duration::from_millis(2));
        }
        assert!(surface.clients.is_empty());
    }

    #[test]
    fn sse_keeps_reload_after_large_snapshot() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let handle = surface.handle();
        let mut client = TcpStream::connect(address).unwrap();
        client
            .write_all(b"GET /api/events HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();

        // Let the nonblocking server accept the stream before publishing the
        // large frame. Its pixels must never enter the event queue or delay
        // the reload notification behind a multi-megabyte SSE transfer.
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let pixels = vec![255_u8; 375 * 667 * 4];
        handle.publish(
            "snapshot",
            json!({"frame_id": 42, "width": 375, "height": 667, "pixels": pixels}),
        );
        handle.publish("reload", json!({"revision": 2}));
        client.set_nonblocking(true).unwrap();

        let mut wire = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            surface.poll().unwrap();
            let mut chunk = [0_u8; 16 * 1024];
            loop {
                match client.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => wire.extend_from_slice(&chunk[..read]),
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) => panic!("SSE read failed: {error}"),
                }
            }
            if wire
                .windows(b"event: reload\n".len())
                .any(|window| window == b"event: reload\n")
            {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(
            wire.windows(b"event: snapshot\n".len())
                .any(|window| window == b"event: snapshot\n"),
            "large snapshot event was not delivered"
        );
        assert!(
            wire.windows(b"event: reload\n".len())
                .any(|window| window == b"event: reload\n"),
            "reload event was dropped after large snapshot"
        );
        let text = String::from_utf8(wire).unwrap();
        assert!(text.contains("\"frameId\":42"));
        assert!(text.contains("\"url\":\"/api/snapshot\""));
        assert!(!text.contains("pixels"));
        assert!(text.len() < 1024);
    }

    #[test]
    fn sse_replays_retained_events_from_last_event_id() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let handle = surface.handle();
        let first_id = handle.publish("reload", json!({"revision": 2}));
        handle.publish("diagnostic", json!({"code": "BUILD_FAILED"}));

        let mut client = TcpStream::connect(address).unwrap();
        client
            .write_all(
                format!(
                    "GET /api/events HTTP/1.1\r\nHost: localhost\r\nLast-Event-ID: {}\r\n\r\n",
                    first_id.saturating_sub(1)
                )
                .as_bytes(),
            )
            .unwrap();
        client.set_nonblocking(true).unwrap();

        let mut wire = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            surface.poll().unwrap();
            let mut chunk = [0_u8; 4096];
            loop {
                match client.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => wire.extend_from_slice(&chunk[..read]),
                    Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                    Err(error) => panic!("SSE replay read failed: {error}"),
                }
            }
            if wire
                .windows(b"event: diagnostic\n".len())
                .any(|window| window == b"event: diagnostic\n")
            {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        let text = String::from_utf8_lossy(&wire);
        assert!(text.contains("event: reload\n"));
        assert!(text.contains("event: diagnostic\n"));
    }

    #[test]
    fn options_response_advertises_bridge_and_event_headers() {
        let mut surface = WebSurface::localhost(0).unwrap();
        let address = surface.local_addr();
        let client = thread::spawn(move || {
            request(
                address,
                b"OPTIONS /api/bridge HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
        });
        for _ in 0..20 {
            surface.poll().unwrap();
            thread::sleep(Duration::from_millis(2));
        }
        let response = String::from_utf8(client.join().unwrap()).unwrap();
        assert!(response.starts_with("HTTP/1.1 204 No Content"));
        assert!(response.contains("Access-Control-Allow-Methods: GET, POST, OPTIONS"));
        assert!(response.contains("Last-Event-ID"));
    }
