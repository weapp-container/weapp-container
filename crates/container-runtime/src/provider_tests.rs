use super::*;
use crate::HostKind;

#[test]
fn sandbox_request_and_file_are_deterministic() {
    let mut provider = SandboxProvider::new()
        .with_response("https://example.test/data", json!({"ok": true}))
        .seed_file("/hello.txt", "hello");
    let context = ProviderContext {
        session_id: "test".into(),
        host: HostMetadata::default(),
        now_ns: 1,
        ..ProviderContext::default()
    };
    let request = provider
        .call(
            "wx.request",
            json!({"url": "https://example.test/data"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(request["statusCode"], 200);
    let read = provider
        .call(
            "wx.fs.readFile",
            json!({"filePath": "/hello.txt"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(read["data"], "hello");
}

#[test]
fn redirect_to_mini_program_validates_and_records_target() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let result = provider
        .call(
            "wx.redirectToMiniProgram",
            json!({
                "appId": "wx-target",
                "path": "pages/home/index?from=weapp-container",
                "extraData": {"source": "fixture"},
                "envVersion": "trial"
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .expect("valid target is accepted");
    assert_eq!(result, json!({"errMsg": "redirectToMiniProgram:ok"}));
    assert_eq!(
        provider.last_mini_program_redirect(),
        Some(&MiniProgramRedirectRequest {
            app_id: "wx-target".into(),
            path: "pages/home/index?from=weapp-container".into(),
            extra_data: json!({"source": "fixture"}),
            env_version: "trial".into(),
        })
    );

    let invalid_env = provider
        .call(
            "wx.redirectToMiniProgram",
            json!({"appId": "wx-target", "envVersion": "preview"})
                .as_object()
                .unwrap(),
            &context,
        )
        .expect_err("unknown environment is rejected");
    assert_eq!(invalid_env.code, ProviderErrorCode::InvalidRequest);

    let denied = SandboxProvider::new().deny("miniProgram");
    let mut denied = denied;
    let error = denied
        .call(
            "wx.redirectToMiniProgram",
            json!({"appId": "wx-target"}).as_object().unwrap(),
            &context,
        )
        .expect_err("explicit navigation denial is preserved");
    assert_eq!(error.code, ProviderErrorCode::PermissionDenied);
}

#[test]
fn canvas_provider_validates_line_dash_pattern_and_offset() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let accepted = provider
        .call(
            "wx.canvas.draw",
            json!({
                "canvasId": "dash",
                "commands": [{"op": "setLineDash", "args": [[2, 1, 3], -4]}]
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .expect("valid line dash command is accepted");
    assert_eq!(accepted["errMsg"], "draw:ok");

    let invalid_pattern = provider
        .call(
            "wx.canvas.draw",
            json!({
                "canvasId": "dash",
                "commands": [{"op": "setLineDash", "args": [[2, -1]]}]
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .expect_err("negative dash lengths are rejected");
    assert_eq!(invalid_pattern.code, ProviderErrorCode::InvalidRequest);

    let invalid_offset = provider
        .call(
            "wx.canvas.draw",
            json!({
                "canvasId": "dash",
                "commands": [{"op": "setLineDash", "args": [[2, 1], "offset"]}]
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .expect_err("non-numeric dash offsets are rejected");
    assert_eq!(invalid_offset.code, ProviderErrorCode::InvalidRequest);
}

#[test]
fn canvas_provider_admits_transform_and_clip_commands() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let accepted = provider
        .call(
            "wx.canvas.draw",
            json!({
                "canvasId": "game",
                "commands": [
                    {"op": "setTransform", "args": [1, 0, 0, 1, 0, 667]},
                    {"op": "transform", "args": [1, 0, 0, -1, 0, 0]},
                    {"op": "beginPath", "args": []},
                    {"op": "arcTo", "args": [0, 0, 10, 10, 4]},
                    {"op": "clip", "args": []}
                ]
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .expect("renderer-supported transform commands reach canvas admission");
    assert_eq!(accepted["errMsg"], "draw:ok");
}

#[test]
fn filesystem_access_checks_existing_normalized_paths() {
    let mut provider = SandboxProvider::new().seed_file("wxfile:///tmp/input.txt", "hello");
    let context = ProviderContext::default();

    let existing = provider
        .call(
            "wx.fs.access",
            json!({"path": "wxfile:///tmp/input.txt"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(existing["errMsg"], "access:ok");

    let missing = provider
        .call(
            "wx.fs.access",
            json!({"path": "/tmp/missing.txt"}).as_object().unwrap(),
            &context,
        )
        .expect_err("access must fail for a path absent from the sandbox");
    assert_eq!(missing.code, ProviderErrorCode::InvalidRequest);
    assert_eq!(
        missing.message,
        "access:fail no such file or directory, access 'tmp/missing.txt'"
    );
}

#[test]
fn synchronous_filesystem_operations_share_the_sandbox_namespace() {
    let mut provider = SandboxProvider::new().seed_file("/hello.txt", "hello");
    let context = ProviderContext::default();
    let read = provider
        .call(
            "wx.fs.readFileSync",
            json!({"filePath": "/hello.txt", "encoding": "utf8"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(read["data"], "hello");
    provider
        .call(
            "wx.fs.writeFileSync",
            json!({"filePath": "/written.txt", "data": "world"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    provider
        .call(
            "wx.fs.accessSync",
            json!({"filePath": "/written.txt"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    provider
        .call(
            "wx.fs.unlinkSync",
            json!({"filePath": "/written.txt"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert!(!provider.sync_file_snapshot().contains_key("written.txt"));
}

#[test]
fn save_file_copies_temp_bytes_to_explicit_or_content_addressed_path() {
    let mut provider = SandboxProvider::new().seed_file("wxfile:///tmp/source.txt", "hello");
    let context = ProviderContext::default();

    let explicit = provider
        .call(
            "wx.saveFile",
            json!({
                "tempFilePath": "wxfile:///tmp/source.txt",
                "filePath": "wxfile:///saved/report.txt"
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(explicit["errMsg"], "saveFile:ok");
    assert_eq!(explicit["savedFilePath"], "saved/report.txt");
    let explicit_read = provider
        .call(
            "wx.fs.readFile",
            json!({"filePath": "wxfile:///saved/report.txt"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(explicit_read["data"], "hello");

    let generated = provider
        .call(
            "wx.saveFile",
            json!({"tempFilePath": "/tmp/source.txt"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    let expected = format!("saved/{}", container_ir::hex_digest(b"hello"));
    assert_eq!(generated["savedFilePath"], expected);
    let generated_read = provider
        .call(
            "wx.fs.readFile",
            json!({"filePath": generated["savedFilePath"]})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(generated_read["data"], "hello");
}

#[test]
fn save_file_reports_missing_source_and_honors_cancel_and_deadline() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let missing = provider
        .call(
            "wx.saveFile",
            json!({"tempFilePath": "/tmp/missing.txt"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(missing.code, ProviderErrorCode::InvalidRequest);
    assert!(missing.message.contains("tempFilePath not found"));

    provider = provider.seed_file("/tmp/source.txt", "hello");
    provider.cancel("save-request");
    let cancelled = provider
        .call(
            "wx.saveFile",
            json!({"tempFilePath": "/tmp/source.txt", "cancelToken": "save-request"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(cancelled.code, ProviderErrorCode::Cancelled);

    let deadline = ProviderContext {
        now_ns: 10,
        deadline_ns: Some(10),
        ..ProviderContext::default()
    };
    let timed_out = provider
        .call(
            "wx.saveFile",
            json!({"tempFilePath": "/tmp/source.txt"})
                .as_object()
                .unwrap(),
            &deadline,
        )
        .unwrap_err();
    assert_eq!(timed_out.code, ProviderErrorCode::Timeout);
}

#[test]
fn file_info_and_saved_file_metadata_match_public_shapes() {
    let mut provider = SandboxProvider::new()
        .seed_file("/tmp/source.txt", "hello")
        .seed_file("/package.txt", "package");
    let context = ProviderContext {
        now_ns: 2_000_000,
        ..ProviderContext::default()
    };

    let md5 = provider
        .call(
            "wx.getFileInfo",
            json!({"filePath": "wxfile:///tmp/source.txt"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(md5["digest"], "5d41402abc4b2a76b9719d911017c592");
    assert_eq!(md5["size"], 5);
    assert_eq!(md5["errMsg"], "getFileInfo:ok");

    let sha1 = provider
        .call(
            "wx.getFileInfo",
            json!({"filePath": "/tmp/source.txt", "digestAlgorithm": "sha1"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(sha1["digest"], "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d");

    provider
        .call(
            "wx.saveFile",
            json!({"tempFilePath": "/tmp/source.txt", "filePath": "/saved/z.txt"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    provider
        .call(
            "wx.saveFile",
            json!({"tempFilePath": "/package.txt", "filePath": "/saved/a.txt"})
                .as_object()
                .unwrap(),
            &ProviderContext {
                now_ns: 3_000_000,
                ..context.clone()
            },
        )
        .unwrap();

    let list = provider
        .call("wx.getSavedFileList", &Map::new(), &context)
        .unwrap();
    assert_eq!(list["errMsg"], "getSavedFileList:ok");
    let files = list["fileList"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["filePath"], "saved/a.txt");
    assert_eq!(files[0]["createTime"], 3);
    assert_eq!(files[0]["size"], 7);
    assert_eq!(files[1]["filePath"], "saved/z.txt");
    assert_eq!(files[1]["createTime"], 2);

    let info = provider
        .call(
            "wx.getSavedFileInfo",
            json!({"filePath": "wxfile:///saved/z.txt"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(info["createTime"], 2);
    assert_eq!(info["size"], 5);

    provider
        .call(
            "wx.removeSavedFile",
            json!({"filePath": "/saved/z.txt"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(
        provider
            .call("wx.getSavedFileList", &Map::new(), &context)
            .unwrap()["fileList"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let missing = provider
        .call(
            "wx.removeSavedFile",
            json!({"filePath": "/saved/z.txt"}).as_object().unwrap(),
            &context,
        )
        .expect_err("removing an unknown saved file must fail");
    assert_eq!(missing.code, ProviderErrorCode::InvalidRequest);
    assert!(missing.message.contains("removeSavedFile:fail"));
}

#[test]
fn sensitive_apis_require_explicit_permission() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let error = provider
        .call("wx.getLocation", &Map::new(), &context)
        .unwrap_err();
    assert_eq!(error.code, ProviderErrorCode::PermissionDenied);
}

#[test]
fn authorize_and_open_setting_share_scope_permission_state() {
    let mut denied = SandboxProvider::new();
    let context = ProviderContext::default();
    let error = denied
        .call(
            "wx.authorize",
            json!({"scope": "scope.userLocation"}).as_object().unwrap(),
            &context,
        )
        .expect_err("ungranted scopes must be denied");
    assert_eq!(error.code, ProviderErrorCode::PermissionDenied);

    let mut granted = SandboxProvider::new().grant("location");
    let result = granted
        .call(
            "wx.authorize",
            json!({"scope": "scope.userLocation"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(result["errMsg"], "authorize:ok");
    let settings = granted
        .call("wx.openSetting", &Map::new(), &context)
        .unwrap();
    assert_eq!(settings["authSetting"]["scope.userLocation"], true);
    assert_eq!(settings["authSetting"]["scope.camera"], false);
}

#[test]
fn subscription_settings_are_returned_only_when_requested_and_validated() {
    let mut item_settings = BTreeMap::new();
    item_settings.insert("tmpl-accepted".to_owned(), "accept".to_owned());
    item_settings.insert("tmpl-rejected".to_owned(), "reject".to_owned());
    let mut provider = SandboxProvider::new()
        .with_subscription_setting(SubscriptionSettingSnapshot {
            main_switch: true,
            item_settings,
        })
        .expect("valid subscription snapshot");
    let context = ProviderContext::default();

    let without = provider
        .call("wx.getSetting", &Map::new(), &context)
        .expect("getSetting without subscriptions");
    assert!(without.get("subscriptionsSetting").is_none());

    let with = provider
        .call(
            "wx.getSetting",
            json!({"withSubscriptions": true}).as_object().unwrap(),
            &context,
        )
        .expect("getSetting with subscriptions");
    assert_eq!(with["subscriptionsSetting"]["mainSwitch"], true);
    assert_eq!(
        with["subscriptionsSetting"]["itemSettings"]["tmpl-accepted"],
        "accept"
    );

    let opened = provider
        .call(
            "wx.openSetting",
            json!({"withSubscriptions": true}).as_object().unwrap(),
            &context,
        )
        .expect("openSetting with subscriptions");
    assert_eq!(opened["subscriptionsSetting"]["mainSwitch"], true);

    for name in ["wx.getSetting", "wx.openSetting"] {
        let error = provider
            .call(
                name,
                json!({"withSubscriptions": "yes"}).as_object().unwrap(),
                &context,
            )
            .expect_err("withSubscriptions must be boolean");
        assert_eq!(error.code, ProviderErrorCode::InvalidRequest);
    }
    assert!(SandboxProvider::new()
        .with_subscription_setting(SubscriptionSettingSnapshot {
            main_switch: false,
            item_settings: BTreeMap::from([(String::new(), "accept".to_owned())]),
        })
        .is_err());
}

#[test]
fn app_authorize_setting_reports_authorized_denied_and_undetermined_states() {
    let context = ProviderContext::default();
    let mut provider = SandboxProvider::new();
    let initial = provider
        .call("wx.getAppAuthorizeSetting", &Map::new(), &context)
        .unwrap();
    assert_eq!(initial["cameraAuthorized"], "not determined");
    assert_eq!(initial["locationAuthorized"], "not determined");
    assert_eq!(initial["notificationAuthorized"], "not determined");
    assert_eq!(initial["albumAuthorized"], "not determined");

    provider = provider
        .grant("photos/camera")
        .deny("location")
        .grant("microphone")
        .grant("notification");
    let state = provider
        .call("wx.getAppAuthorizeSetting", &Map::new(), &context)
        .unwrap();
    assert_eq!(state["cameraAuthorized"], "authorized");
    assert_eq!(state["albumAuthorized"], "authorized");
    assert_eq!(state["locationAuthorized"], "denied");
    assert_eq!(state["microphoneAuthorized"], "authorized");
    assert_eq!(state["notificationAuthorized"], "authorized");
    assert_eq!(state["notificationAlertAuthorized"], "authorized");
    assert_eq!(state["notificationBadgeAuthorized"], "authorized");
    assert_eq!(state["notificationSoundAuthorized"], "authorized");

    let expired = ProviderContext {
        now_ns: 10,
        deadline_ns: Some(10),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .call("wx.getAppAuthorizeSetting", &Map::new(), &expired)
            .unwrap_err()
            .code,
        ProviderErrorCode::Timeout
    );
    let cancelled = ProviderContext {
        cancelled: true,
        cancel_token: Some("permission-state".into()),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .call("wx.getAppAuthorizeSetting", &Map::new(), &cancelled)
            .unwrap_err()
            .code,
        ProviderErrorCode::Cancelled
    );
}

#[test]
fn share_requests_validate_and_record_without_claiming_user_completion() {
    let context = ProviderContext::default();
    let mut provider = SandboxProvider::new();
    let result = provider
        .call(
            "wx.shareAppMessage",
            json!({
                "title": "Fixture",
                "path": "/pages/home/index?from=share",
                "imageUrl": "https://example.invalid/share.png",
                "extraData": {"source": "test"}
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .expect("valid app-message share should be accepted by sandbox");
    assert_eq!(result["errMsg"], "wx.shareAppMessage:ok");
    assert_eq!(result.as_object().unwrap().len(), 1);
    let request = provider.last_share().expect("share request is recorded");
    assert_eq!(request.api, "wx.shareAppMessage");
    assert_eq!(
        request.path.as_deref(),
        Some("/pages/home/index?from=share")
    );
    assert_eq!(request.extra_data, Some(json!({"source": "test"})));

    let timeline = provider
        .call(
            "wx.shareTimeline",
            json!({
                "title": "Timeline",
                "query": "from=timeline",
                "templateId": "tmpl-1",
                "menus": ["shareAppMessage", "favorite"]
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .expect("valid timeline share should be accepted by sandbox");
    assert_eq!(timeline["errMsg"], "wx.shareTimeline:ok");
    let request = provider.last_share().expect("timeline request is recorded");
    assert_eq!(request.api, "wx.shareTimeline");
    assert_eq!(request.query.as_deref(), Some("from=timeline"));
    assert_eq!(
        request.menus,
        Some(vec!["shareAppMessage".into(), "favorite".into()])
    );
}

#[test]
fn share_requests_reject_invalid_payload_permission_and_context() {
    let context = ProviderContext::default();
    let mut provider = SandboxProvider::new();
    for (name, payload, fragment) in [
        (
            "wx.shareAppMessage",
            json!({"path": ""}),
            "path must be non-empty",
        ),
        (
            "wx.shareAppMessage",
            json!({"extraData": "invalid"}),
            "extraData must be an object",
        ),
        (
            "wx.shareTimeline",
            json!({"menus": ["favorite", 1]}),
            "menus must contain strings",
        ),
    ] {
        let error = provider
            .call(name, payload.as_object().unwrap(), &context)
            .expect_err("invalid share payload must fail");
        assert_eq!(error.code, ProviderErrorCode::InvalidRequest);
        assert!(error.message.contains(fragment), "{}", error.message);
    }
    let denied = SandboxProvider::new()
        .deny("share")
        .call("wx.shareTimeline", &Map::new(), &context)
        .expect_err("denied share must fail explicitly");
    assert_eq!(denied.code, ProviderErrorCode::PermissionDenied);

    let expired = ProviderContext {
        now_ns: 10,
        deadline_ns: Some(10),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .call("wx.shareAppMessage", &Map::new(), &expired)
            .expect_err("expired share must fail before recording")
            .code,
        ProviderErrorCode::Timeout
    );
}

#[test]
fn location_validates_options_and_returns_documented_shape() {
    let mut provider = SandboxProvider::new().grant("location");
    let context = ProviderContext::default();
    let result = provider
        .call(
            "wx.getLocation",
            json!({"type": "gcj02", "altitude": true})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(result["errMsg"], "getLocation:ok");
    assert_eq!(result["latitude"], 0.0);
    assert_eq!(result["longitude"], 0.0);
    assert_eq!(result["speed"], 0.0);
    assert_eq!(result["accuracy"], 0.0);
    assert_eq!(result["altitude"], 0.0);
    assert_eq!(result["verticalAccuracy"], 0.0);
    assert_eq!(result["horizontalAccuracy"], 0.0);

    let invalid_type = provider
        .call(
            "wx.getLocation",
            json!({"type": "bd09"}).as_object().unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(invalid_type.code, ProviderErrorCode::InvalidRequest);

    let invalid_altitude = provider
        .call(
            "wx.getLocation",
            json!({"altitude": "true"}).as_object().unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(invalid_altitude.code, ProviderErrorCode::InvalidRequest);
}

#[test]
fn choose_and_open_location_use_the_location_permission_and_documented_shape() {
    let context = ProviderContext::default();
    let denied = SandboxProvider::new().call("wx.chooseLocation", &Map::new(), &context);
    assert_eq!(
        denied.unwrap_err().code,
        ProviderErrorCode::PermissionDenied
    );

    let mut provider = SandboxProvider::new().grant("location");
    let chosen = provider
        .call(
            "wx.chooseLocation",
            json!({"latitude": 31.2304, "longitude": 121.4737})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(chosen["errMsg"], "chooseLocation:ok");
    assert_eq!(chosen["name"], "");
    assert_eq!(chosen["address"], "");
    assert_eq!(chosen["latitude"], 0.0);
    assert_eq!(chosen["longitude"], 0.0);

    let opened = provider
        .call(
            "wx.openLocation",
            json!({"latitude": 31.2304, "longitude": 121.4737, "name": "Bund", "scale": 16})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(opened["errMsg"], "openLocation:ok");

    let missing = provider
        .call("wx.openLocation", &Map::new(), &context)
        .unwrap_err();
    assert_eq!(missing.code, ProviderErrorCode::InvalidRequest);

    let invalid = provider
        .call(
            "wx.chooseLocation",
            json!({"latitude": 120}).as_object().unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(invalid.code, ProviderErrorCode::InvalidRequest);
}

#[test]
fn scan_and_location_updates_use_explicit_permissions_and_stable_results() {
    let context = ProviderContext::default();
    let mut provider = SandboxProvider::new()
        .grant("photos/camera")
        .grant("location");
    let scan = provider
        .call(
            "wx.scanCode",
            json!({"onlyFromCamera": true, "scanType": ["qrCode"]})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(scan["errMsg"], "scanCode:ok");
    assert_eq!(scan["scanType"], "QR_CODE");
    assert_eq!(scan["result"], "");
    assert_eq!(
        provider
            .call(
                "wx.startLocationUpdate",
                json!({"type": "gcj02"}).as_object().unwrap(),
                &context,
            )
            .unwrap()["errMsg"],
        "startLocationUpdate:ok"
    );
    assert!(provider.device_state().location_updates);
    assert!(provider.location_updates_active());
    provider
        .call("wx.stopLocationUpdate", &Map::new(), &context)
        .unwrap();
    assert!(!provider.device_state().location_updates);
    assert!(!provider.location_updates_active());
    provider.replace_clipboard("from-launcher".into()).unwrap();
    assert_eq!(provider.clipboard_text(), "from-launcher");
    assert_eq!(provider.device_state().network_type, NetworkType::Wifi);
    assert_eq!(
        provider
            .call("wx.getClipboardData", &Map::new(), &context)
            .unwrap()["data"],
        "from-launcher"
    );

    let invalid = provider.call(
        "wx.scanCode",
        json!({"scanType": ["pdf"]}).as_object().unwrap(),
        &context,
    );
    assert_eq!(invalid.unwrap_err().code, ProviderErrorCode::InvalidRequest);
    let denied = SandboxProvider::new().call("wx.scanCode", &Map::new(), &context);
    assert_eq!(
        denied.unwrap_err().code,
        ProviderErrorCode::PermissionDenied
    );
}

#[test]
fn location_honors_deadline_and_cancellation_before_permission() {
    let mut provider = SandboxProvider::new().grant("location");
    let deadline = ProviderContext {
        now_ns: 10,
        deadline_ns: Some(10),
        ..ProviderContext::default()
    };
    let timed_out = provider
        .call("wx.getLocation", &Map::new(), &deadline)
        .unwrap_err();
    assert_eq!(timed_out.code, ProviderErrorCode::Timeout);

    provider.cancel("location-request");
    let cancelled = ProviderContext {
        cancel_token: Some("location-request".into()),
        ..ProviderContext::default()
    };
    let cancelled = provider
        .call("wx.getLocation", &Map::new(), &cancelled)
        .unwrap_err();
    assert_eq!(cancelled.code, ProviderErrorCode::Cancelled);
}

#[test]
fn network_operations_validate_payload_and_use_content_addressed_files() {
    let mut provider = SandboxProvider::new()
        .with_response(
            "https://example.test/upload",
            json!({
                "statusCode": 201,
                "header": {"x-test": "ok"},
                "data": "uploaded"
            }),
        )
        .with_response("https://example.test/download", json!("downloaded"))
        .seed_file("/tmp/input.txt", "payload");
    let context = ProviderContext::default();

    let upload = provider
        .call(
            "wx.uploadFile",
            json!({
                "url": "https://example.test/upload",
                "filePath": "wxfile:///tmp/input.txt",
                "name": "file"
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(
        upload,
        json!({
            "data": "uploaded",
            "errMsg": "uploadFile:ok",
            "statusCode": 201,
        })
    );

    let download = provider
        .call(
            "wx.downloadFile",
            json!({
                "url": "https://example.test/download",
                "filePath": "/tmp/output.txt"
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(download["tempFilePath"], "tmp/output.txt");
    let read = provider
        .call(
            "wx.fs.readFile",
            json!({"filePath": "/tmp/output.txt"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(read["data"], "downloaded");
}

#[test]
fn network_request_normalizes_method_and_transfer_results_match_public_shapes() {
    let mut provider = SandboxProvider::new()
        .with_response(
            "https://example.test/request",
            json!({"data": {"ok": true}}),
        )
        .with_response(
            "https://example.test/upload",
            json!({"data": 42, "statusCode": 201, "header": {"x-test": "ignored"}}),
        )
        .with_response("https://example.test/download", json!("downloaded"))
        .seed_file("/tmp/input.txt", "payload");
    let context = ProviderContext::default();

    let request = provider
        .call(
            "wx.request",
            json!({"url": "https://example.test/request", "method": " post "})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(request["data"], json!({"ok": true}));
    assert_eq!(request["header"], json!({}));

    let upload = provider
        .call(
            "wx.uploadFile",
            json!({
                "url": "https://example.test/upload",
                "filePath": "/tmp/input.txt",
                "name": "file"
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(
        upload,
        json!({"data": "42", "errMsg": "uploadFile:ok", "statusCode": 201})
    );
    assert!(upload.get("header").is_none());
    assert!(upload.get("filePath").is_none());

    let download = provider
        .call(
            "wx.downloadFile",
            json!({"url": "https://example.test/download"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    let temp_file_path = download["tempFilePath"].as_str().unwrap();
    assert!(temp_file_path.starts_with("temp/"));
    assert_eq!(download["statusCode"], 200);
    assert_eq!(download["errMsg"], "downloadFile:ok");
    let read = provider
        .call(
            "wx.fs.readFile",
            json!({"filePath": temp_file_path}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(read["data"], "downloaded");

    let invalid_method = provider
        .call(
            "wx.request",
            json!({"url": "https://example.test/request", "method": 3})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(invalid_method.code, ProviderErrorCode::InvalidRequest);
}

#[test]
fn network_operations_preserve_timeout_cancellation_and_permission_codes() {
    let mut provider = SandboxProvider::new().deny("network");
    let context = ProviderContext::default();
    let denied = provider
        .call(
            "wx.request",
            json!({"url": "https://example.test"}).as_object().unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(denied.code, ProviderErrorCode::PermissionDenied);

    let mut provider = SandboxProvider::new();
    let timeout = provider
        .call(
            "wx.request",
            json!({"url": "timeout://example.test"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(timeout.code, ProviderErrorCode::Timeout);

    provider.cancel("request-1");
    let cancelled = provider
        .call(
            "wx.request",
            json!({"url": "https://example.test", "cancelToken": "request-1"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(cancelled.code, ProviderErrorCode::Cancelled);

    let deadline = ProviderContext {
        now_ns: 10,
        deadline_ns: Some(10),
        ..ProviderContext::default()
    };
    let expired = provider
        .call(
            "wx.request",
            json!({"url": "https://example.test"}).as_object().unwrap(),
            &deadline,
        )
        .unwrap_err();
    assert_eq!(expired.code, ProviderErrorCode::Timeout);
}

#[test]
fn observer_provider_requires_session_owned_subscriptions_without_fake_measurements() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext {
        now_ns: 12_345_000,
        host: HostMetadata {
            window_width: 412,
            window_height: 915,
            ..HostMetadata::default()
        },
        ..ProviderContext::default()
    };
    for name in [
        "wx.createIntersectionObserver",
        "wx.createMediaQueryObserver",
    ] {
        assert!(
            !provider.capabilities().contains_key(name),
            "a standalone provider must not advertise Session-owned observation"
        );
        for options in [
            json!({"action":"observe", "selector":".hero", "descriptor":{"minWidth":400}}),
            json!({"action":"disconnect", "observerId":1}),
            json!({}),
        ] {
            let error = provider
                .call(name, options.as_object().unwrap(), &context)
                .expect_err("standalone provider cannot supply a view measurement or subscription");
            assert_eq!(error.code, ProviderErrorCode::Unsupported, "{name}");
            assert!(error.message.contains("Session-managed observation"));
            assert!(!error.retryable);
        }
    }
}

#[test]
fn observer_provider_preserves_deadline_and_cancellation_boundary() {
    let mut provider = SandboxProvider::new();
    let expired = ProviderContext {
        now_ns: 10,
        deadline_ns: Some(10),
        ..ProviderContext::default()
    };
    provider.cancel("observer-request");
    let cancelled = ProviderContext {
        cancel_token: Some("observer-request".into()),
        ..ProviderContext::default()
    };
    for name in [
        "wx.createIntersectionObserver",
        "wx.createMediaQueryObserver",
    ] {
        let error = provider
            .call(name, &Map::new(), &expired)
            .expect_err("expired operation fails before standalone capability dispatch");
        assert_eq!(error.code, ProviderErrorCode::Timeout, "{name}");
        let error = provider
            .call(name, &Map::new(), &cancelled)
            .expect_err("cancelled operation fails before standalone capability dispatch");
        assert_eq!(error.code, ProviderErrorCode::Cancelled, "{name}");
    }
}

#[test]
fn media_picker_validates_options_and_returns_stable_empty_selection() {
    let mut provider = SandboxProvider::new().grant("photos/camera");
    let context = ProviderContext::default();
    let selected = provider
        .call(
            "wx.chooseMedia",
            json!({
                "count": 2,
                "mediaType": ["image"],
                "sourceType": ["camera"],
                "camera": "front"
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(selected["tempFiles"], json!([]));
    assert_eq!(selected["tempFilePaths"], json!([]));
    assert_eq!(selected["errMsg"], "wx.chooseMedia:ok");

    let image = provider
        .call(
            "wx.chooseImage",
            json!({"count": 1, "sizeType": ["compressed"]})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(image["tempFilePaths"], json!([]));
    assert_eq!(image["errMsg"], "wx.chooseImage:ok");

    // The option is validated but is not echoed into the documented
    // success result; only the temp-file fields and errMsg cross the
    // provider boundary.
    provider
        .call("wx.chooseMedia", &Map::new(), &context)
        .unwrap();

    let invalid_count = provider.call(
        "wx.chooseMedia",
        json!({"count": 10}).as_object().unwrap(),
        &context,
    );
    assert_eq!(
        invalid_count.unwrap_err().code,
        ProviderErrorCode::InvalidRequest
    );
    let invalid_source = provider.call(
        "wx.chooseImage",
        json!({"sourceType": ["files"]}).as_object().unwrap(),
        &context,
    );
    assert_eq!(
        invalid_source.unwrap_err().code,
        ProviderErrorCode::InvalidRequest
    );
}

#[test]
fn media_picker_checks_permission_deadline_and_cancellation() {
    let provider = SandboxProvider::new();
    let denied = provider
        .clone()
        .call("wx.chooseMedia", &Map::new(), &ProviderContext::default())
        .unwrap_err();
    assert_eq!(denied.code, ProviderErrorCode::PermissionDenied);

    let mut provider = provider.grant("photos/camera");
    let deadline = ProviderContext {
        now_ns: 10,
        deadline_ns: Some(10),
        ..ProviderContext::default()
    };
    let timed_out = provider
        .call("wx.chooseImage", &Map::new(), &deadline)
        .unwrap_err();
    assert_eq!(timed_out.code, ProviderErrorCode::Timeout);

    provider.cancel("media-request");
    let cancelled = ProviderContext {
        cancel_token: Some("media-request".into()),
        ..ProviderContext::default()
    };
    let cancelled = provider
        .call("wx.chooseImage", &Map::new(), &cancelled)
        .unwrap_err();
    assert_eq!(cancelled.code, ProviderErrorCode::Cancelled);
}

#[test]
fn every_provider_operation_honors_context_before_dispatch() {
    let mut provider = SandboxProvider::new().grant("account");
    let expired = ProviderContext {
        now_ns: 50,
        deadline_ns: Some(50),
        ..ProviderContext::default()
    };

    // These operations do not perform network, file, or location work,
    // so they previously bypassed the provider context guard entirely.
    // An expired bridge request must still fail before producing a
    // sandbox value or touching host state.
    for name in [
        "wx.getSystemInfo",
        "wx.getClipboardData",
        "wx.login",
        "wx.createMediaQueryObserver",
    ] {
        let error = provider
            .call(name, &Map::new(), &expired)
            .expect_err("expired provider call must fail");
        assert_eq!(error.code, ProviderErrorCode::Timeout, "{name}");
    }

    provider.cancel("device-request");
    let cancelled = ProviderContext {
        cancel_token: Some("device-request".into()),
        ..ProviderContext::default()
    };
    let error = provider
        .call("wx.getClipboardData", &Map::new(), &cancelled)
        .expect_err("cancelled provider call must fail");
    assert_eq!(error.code, ProviderErrorCode::Cancelled);
}

#[test]
fn battery_info_returns_documented_shape_and_honors_context() {
    let mut provider = SandboxProvider::new().battery(37, true);
    let result = provider
        .call(
            "wx.getBatteryInfo",
            &Map::new(),
            &ProviderContext::default(),
        )
        .expect("battery snapshot should be deterministic");
    assert_eq!(result["level"], 37);
    assert_eq!(result["isCharging"], true);
    assert_eq!(result["errMsg"], "getBatteryInfo:ok");
    let sync_result = provider
        .call(
            "wx.getBatteryInfoSync",
            &Map::new(),
            &ProviderContext::default(),
        )
        .expect("synchronous battery snapshot should be deterministic");
    assert_eq!(sync_result["level"], 37);
    assert_eq!(sync_result["isCharging"], true);
    assert_eq!(sync_result["errMsg"], "getBatteryInfoSync:ok");

    let expired = ProviderContext {
        now_ns: 100,
        deadline_ns: Some(100),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .call("wx.getBatteryInfo", &Map::new(), &expired)
            .expect_err("expired battery call must fail")
            .code,
        ProviderErrorCode::Timeout
    );

    provider.cancel("battery-request");
    let cancelled = ProviderContext {
        cancel_token: Some("battery-request".into()),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .call("wx.getBatteryInfo", &Map::new(), &cancelled)
            .expect_err("cancelled battery call must fail")
            .code,
        ProviderErrorCode::Cancelled
    );
}

#[test]
fn screen_brightness_provider_validates_range_permissions_and_context() {
    let mut provider = SandboxProvider::new()
        .screen_brightness(0.37)
        .expect("fixture brightness should be accepted");
    let context = ProviderContext::default();
    let initial = provider
        .call("wx.getScreenBrightness", &Map::new(), &context)
        .expect("brightness snapshot should be deterministic");
    assert_eq!(
        initial,
        json!({"value": 0.37, "errMsg": "getScreenBrightness:ok"})
    );
    let updated = provider
        .call(
            "wx.setScreenBrightness",
            json!({"value": 0.62}).as_object().unwrap(),
            &context,
        )
        .expect("brightness writes should be deterministic");
    assert_eq!(updated["errMsg"], "setScreenBrightness:ok");
    assert_eq!(provider.screen_brightness_value(), 0.62);

    for invalid in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
        assert!(
            SandboxProvider::new().screen_brightness(invalid).is_err(),
            "invalid fixture brightness {invalid:?} must be rejected"
        );
    }
    for payload in [json!({}), json!({"value": -0.1}), json!({"value": 1.1})] {
        assert_eq!(
            provider
                .call(
                    "wx.setScreenBrightness",
                    payload.as_object().unwrap(),
                    &context
                )
                .expect_err("invalid brightness request must fail")
                .code,
            ProviderErrorCode::InvalidRequest
        );
    }

    let mut denied = SandboxProvider::new().deny("device");
    assert_eq!(
        denied
            .call(
                "wx.setScreenBrightness",
                json!({"value": 0.4}).as_object().unwrap(),
                &context
            )
            .expect_err("device permission denial must be visible")
            .code,
        ProviderErrorCode::PermissionDenied
    );
    let expired = ProviderContext {
        now_ns: 5,
        deadline_ns: Some(5),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .call("wx.getScreenBrightness", &Map::new(), &expired)
            .expect_err("expired brightness call must fail")
            .code,
        ProviderErrorCode::Timeout
    );
}

#[test]
fn account_info_sync_returns_configured_mini_program_snapshot() {
    let mut provider = SandboxProvider::new().with_account_info("wxa-test", "release", "1.2.3");
    assert_eq!(
        provider.capabilities().get("wx.getAccountInfoSync"),
        Some(&CapabilitySupport::Full)
    );
    let result = provider
        .call(
            "wx.getAccountInfoSync",
            &Map::new(),
            &ProviderContext::default(),
        )
        .expect("account info snapshot should be deterministic");
    assert_eq!(
        result,
        json!({
            "miniProgram": {
                "appId": "wxa-test",
                "envVersion": "release",
                "version": "1.2.3",
            },
            "plugin": {},
        })
    );

    let expired = ProviderContext {
        now_ns: 100,
        deadline_ns: Some(100),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .call("wx.getAccountInfoSync", &Map::new(), &expired)
            .expect_err("expired account info call must fail")
            .code,
        ProviderErrorCode::Timeout
    );
}

#[test]
fn account_info_sync_rejects_unknown_environment_versions() {
    let mut provider = SandboxProvider::new().with_account_info("wxa-test", "preview", "1.2.3");
    let error = provider
        .call(
            "wx.getAccountInfoSync",
            &Map::new(),
            &ProviderContext::default(),
        )
        .expect_err("unknown envVersion must not be exposed as success");
    assert_eq!(error.code, ProviderErrorCode::InvalidRequest);
    assert_eq!(
        error.message,
        "getAccountInfoSync:fail envVersion must be develop, trial, or release (got preview)"
    );
}

#[test]
fn login_establishes_account_session_and_check_session_reports_expiry() {
    let context = ProviderContext::default();
    let mut provider = SandboxProvider::new()
        .grant("account")
        .with_login_code("fixture-login-code");

    let before_login = provider
        .call("wx.checkSession", &Map::new(), &context)
        .expect_err("checkSession must fail before login");
    assert_eq!(before_login.code, ProviderErrorCode::InvalidRequest);
    assert_eq!(before_login.message, "checkSession:fail session expired");
    assert!(!provider.account_session_valid());

    let login = provider
        .call("wx.login", &Map::new(), &context)
        .expect("login should establish the sandbox session");
    assert_eq!(
        login,
        json!({
            "code": "fixture-login-code",
            "errMsg": "login:ok",
        })
    );
    assert!(provider.account_session_valid());

    let check = provider
        .call("wx.checkSession", &Map::new(), &context)
        .expect("checkSession should pass after login");
    assert_eq!(check["errMsg"], "checkSession:ok");

    let seeded = SandboxProvider::new()
        .grant("account")
        .with_account_session(true);
    assert_eq!(
        seeded
            .clone()
            .call("wx.checkSession", &Map::new(), &context)
            .expect("host-restored session should pass")["errMsg"],
        "checkSession:ok"
    );
}

#[test]
fn login_and_check_session_keep_permission_timeout_and_cancel_errors() {
    let context = ProviderContext::default();
    let denied = SandboxProvider::new()
        .call("wx.login", &Map::new(), &context)
        .expect_err("login requires explicit account permission");
    assert_eq!(denied.code, ProviderErrorCode::PermissionDenied);

    let provider = SandboxProvider::new().grant("account");
    let expired = ProviderContext {
        now_ns: 100,
        deadline_ns: Some(100),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .clone()
            .call("wx.login", &Map::new(), &expired)
            .expect_err("expired login must fail before changing state")
            .code,
        ProviderErrorCode::Timeout
    );

    let mut cancelled_provider = provider;
    cancelled_provider.cancel("login-request");
    let cancelled = ProviderContext {
        cancel_token: Some("login-request".into()),
        ..ProviderContext::default()
    };
    assert_eq!(
        cancelled_provider
            .call("wx.login", &Map::new(), &cancelled)
            .expect_err("cancelled login must fail before changing state")
            .code,
        ProviderErrorCode::Cancelled
    );
}

#[test]
fn ext_config_sync_and_async_return_the_same_snapshot() {
    let mut provider = SandboxProvider::new().with_ext_config(json!({
        "feature": "enabled",
        "nested": {"count": 2},
    }));
    let sync = provider
        .call(
            "wx.getExtConfigSync",
            &Map::new(),
            &ProviderContext::default(),
        )
        .expect("sync ext config should be deterministic");
    assert_eq!(
        sync,
        json!({
            "extConfig": {"feature": "enabled", "nested": {"count": 2}},
        })
    );
    let asynchronous = provider
        .call("wx.getExtConfig", &Map::new(), &ProviderContext::default())
        .expect("async ext config should be deterministic");
    assert_eq!(
        asynchronous,
        json!({
            "extConfig": {"feature": "enabled", "nested": {"count": 2}},
            "errMsg": "getExtConfig:ok",
        })
    );
}

#[test]
fn system_info_async_result_has_success_envelope_without_polluting_sync_shape() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let synchronous = provider
        .call("wx.getSystemInfoSync", &Map::new(), &context)
        .expect("sync system info should be deterministic");
    assert!(synchronous.get("errMsg").is_none());

    let asynchronous = provider
        .call("wx.getSystemInfo", &Map::new(), &context)
        .expect("async system info should be deterministic");
    assert_eq!(asynchronous["errMsg"], "getSystemInfo:ok");
    assert_eq!(asynchronous["SDKVersion"], synchronous["SDKVersion"]);
}

#[test]
fn system_info_snapshot_injects_typed_fields_and_keeps_host_geometry_dynamic() {
    let mut provider = SandboxProvider::new()
        .with_system_info(SystemInfoSnapshot {
            brand: "Apple".into(),
            model: "iPhone 15 Pro".into(),
            pixel_ratio: 3.0,
            language: "en_US".into(),
            sdk_version: "3.17.3".into(),
            status_bar_height: 59,
            device_orientation: "portrait".into(),
            theme: "dark".into(),
            font_size_setting: 18.0,
        })
        .expect("typed system info snapshot should validate");
    let context = ProviderContext {
        host: HostMetadata {
            kind: HostKind::Ios,
            platform: "ios".into(),
            version: "iOS 17.6".into(),
            user_agent: "weapp-ios-test".into(),
            window_width: 393,
            window_height: 852,
            ..HostMetadata::default()
        },
        ..ProviderContext::default()
    };
    let sync = provider
        .clone()
        .call("wx.getSystemInfoSync", &Map::new(), &context)
        .expect("sync system info should use typed snapshot");
    assert_eq!(sync["brand"], "Apple");
    assert_eq!(sync["model"], "iPhone 15 Pro");
    assert_eq!(sync["pixelRatio"], 3.0);
    assert_eq!(sync["statusBarHeight"], 59);
    assert_eq!(sync["language"], "en_US");
    assert_eq!(sync["theme"], "dark");
    assert_eq!(sync["fontSizeSetting"], 18.0);
    assert_eq!(sync["windowWidth"], 393);
    assert_eq!(sync["windowHeight"], 852);
    assert_eq!(sync["platform"], "ios");
    assert_eq!(sync["system"], "iOS 17.6");
    assert_eq!(sync["userAgent"], "weapp-ios-test");
    assert!(sync.get("errMsg").is_none());

    let asynchronous = provider
        .call("wx.getSystemInfo", &Map::new(), &context)
        .expect("async system info should share the typed snapshot");
    assert_eq!(asynchronous["errMsg"], "getSystemInfo:ok");
    assert_eq!(asynchronous["safeArea"]["width"], 393);
    assert_eq!(asynchronous["safeArea"]["height"], 852);

    let app_base = provider
        .call("wx.getAppBaseInfo", &Map::new(), &context)
        .expect("app base info should derive theme and scale");
    assert_eq!(app_base["theme"], "dark");
    assert_eq!(app_base["fontSizeScaleFactor"], 1.125);
}

#[test]
fn system_info_snapshot_rejects_invalid_numeric_values() {
    let invalid_pixel = SandboxProvider::new().with_system_info(SystemInfoSnapshot {
        pixel_ratio: 0.0,
        ..SystemInfoSnapshot::default()
    });
    assert_eq!(
        invalid_pixel.expect_err("zero pixel ratio must fail").code,
        ProviderErrorCode::InvalidRequest
    );

    let invalid_font = SandboxProvider::new().with_system_info(SystemInfoSnapshot {
        font_size_setting: f64::NAN,
        ..SystemInfoSnapshot::default()
    });
    assert_eq!(
        invalid_font
            .expect_err("non-finite font size must fail")
            .code,
        ProviderErrorCode::InvalidRequest
    );

    for field in ["device_orientation", "theme"] {
        let invalid = if field == "device_orientation" {
            SystemInfoSnapshot {
                device_orientation: "diagonal".into(),
                ..SystemInfoSnapshot::default()
            }
        } else {
            SystemInfoSnapshot {
                theme: "sepia".into(),
                ..SystemInfoSnapshot::default()
            }
        };
        assert_eq!(
            SandboxProvider::new()
                .with_system_info(invalid)
                .expect_err("closed system info enum must fail")
                .code,
            ProviderErrorCode::InvalidRequest,
            "invalid {field} should be rejected"
        );
    }
}

#[test]
fn device_info_returns_host_fields_and_provider_snapshot() {
    let provider = SandboxProvider::new().with_device_info(DeviceInfoSnapshot {
        brand: "Apple".into(),
        model: "iPhone 15 Pro".into(),
        abi: "arm64-v8a".into(),
        cpu_type: "A17 Pro".into(),
        memory_size: 8192,
        benchmark_level: 42,
    });
    let value = provider
        .clone()
        .call(
            "wx.getDeviceInfo",
            &Map::new(),
            &ProviderContext {
                host: HostMetadata {
                    platform: "ios".into(),
                    version: "iOS 17.6".into(),
                    window_width: 393,
                    window_height: 852,
                    ..HostMetadata::default()
                },
                ..ProviderContext::default()
            },
        )
        .expect("device info snapshot should be deterministic");
    assert_eq!(
        value,
        json!({
            "abi": "arm64-v8a",
            "benchmarkLevel": 42,
            "brand": "Apple",
            "cpuType": "A17 Pro",
            "memorySize": 8192,
            "model": "iPhone 15 Pro",
            "platform": "ios",
            "system": "iOS 17.6",
        })
    );
}

#[test]
fn device_info_snapshot_rejects_missing_identity_and_invalid_benchmark() {
    let invalid_brand = SandboxProvider::new().try_with_device_info(DeviceInfoSnapshot {
        brand: " ".into(),
        ..DeviceInfoSnapshot::default()
    });
    assert_eq!(
        invalid_brand
            .expect_err("blank device brand must fail")
            .code,
        ProviderErrorCode::InvalidRequest
    );

    let invalid_benchmark = SandboxProvider::new().try_with_device_info(DeviceInfoSnapshot {
        benchmark_level: -2,
        ..DeviceInfoSnapshot::default()
    });
    assert_eq!(
        invalid_benchmark
            .expect_err("benchmark below -1 must fail")
            .code,
        ProviderErrorCode::InvalidRequest
    );
}

#[test]
fn device_provider_keeps_typed_network_and_side_effect_state() {
    let mut provider = SandboxProvider::new()
        .network_type("4g")
        .expect("4g is a supported public network type")
        .keep_screen_on(false);
    let context = ProviderContext::default();

    let network = provider
        .call("wx.getNetworkType", &Map::new(), &context)
        .expect("network snapshot should be deterministic");
    assert_eq!(network["networkType"], "4g");
    assert_eq!(network["isConnected"], true);
    provider
        .update_network_type(NetworkType::None)
        .expect("sandbox network transition updates snapshot");
    let disconnected = provider
        .call("wx.getNetworkType", &Map::new(), &context)
        .expect("updated network snapshot should be deterministic");
    assert_eq!(
        disconnected,
        json!({
            "networkType": "none",
            "isConnected": false,
            "errMsg": "getNetworkType:ok",
        })
    );

    provider
        .call(
            "wx.setKeepScreenOn",
            json!({"keepScreenOn": true}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    provider
        .call(
            "wx.vibrateShort",
            json!({"type": "heavy"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    provider
        .call("wx.vibrateLong", &Map::new(), &context)
        .unwrap();

    assert!(provider.device_state().keep_screen_on);
    assert_eq!(
        provider.device_state().vibrations,
        vec![
            VibrationRecord {
                kind: "heavy".into(),
                duration_ms: 30,
            },
            VibrationRecord {
                kind: "long".into(),
                duration_ms: 400,
            },
        ]
    );
}

#[test]
fn device_provider_rejects_invalid_options_and_explicit_denials() {
    assert!(SandboxProvider::new().network_type("ethernet").is_err());
    let context = ProviderContext::default();
    let mut provider = SandboxProvider::new().deny("device").deny("clipboard");

    for (name, payload) in [
        ("wx.setKeepScreenOn", json!({"keepScreenOn": true})),
        ("wx.vibrateShort", json!({"type": "heavy"})),
        ("wx.vibrateLong", json!({})),
    ] {
        assert_eq!(
            provider
                .call(name, payload.as_object().unwrap(), &context)
                .unwrap_err()
                .code,
            ProviderErrorCode::PermissionDenied,
            "{name}"
        );
    }

    assert_eq!(
        provider
            .call(
                "wx.setClipboardData",
                json!({"data": "secret"}).as_object().unwrap(),
                &context,
            )
            .unwrap_err()
            .code,
        ProviderErrorCode::PermissionDenied
    );

    let mut provider = SandboxProvider::new();
    assert_eq!(
        provider
            .call(
                "wx.setKeepScreenOn",
                json!({"keepScreenOn": "yes"}).as_object().unwrap(),
                &context,
            )
            .unwrap_err()
            .code,
        ProviderErrorCode::InvalidRequest
    );
    assert_eq!(
        provider
            .call(
                "wx.vibrateShort",
                json!({"type": "none"}).as_object().unwrap(),
                &context,
            )
            .unwrap_err()
            .code,
        ProviderErrorCode::InvalidRequest
    );
    assert_eq!(
        provider
            .call(
                "wx.vibrateLong",
                json!({"type": "short"}).as_object().unwrap(),
                &context,
            )
            .unwrap_err()
            .code,
        ProviderErrorCode::InvalidRequest
    );
}

#[test]
fn ui_provider_records_state_and_validates_public_shapes() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let toast = provider
        .call(
            "wx.showToast",
            json!({"title": "Saved", "icon": "success", "duration": 800})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(toast["errMsg"], "showToast:ok");
    assert_eq!(
        provider.ui_state().toast.as_ref().unwrap()["title"],
        "Saved"
    );
    provider
        .call("wx.hideToast", &Map::new(), &context)
        .unwrap();
    assert!(provider.ui_state().toast.is_none());

    let modal = provider
        .call(
            "wx.showModal",
            json!({"title": "Confirm", "content": "Continue?"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(modal["confirm"], true);
    assert_eq!(modal["cancel"], false);
    let action = provider
        .call(
            "wx.showActionSheet",
            json!({"itemList": ["One", "Two"]}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(action["tapIndex"], 0);
    let invalid = provider.call(
        "wx.setNavigationBarColor",
        json!({"frontColor": "white", "backgroundColor": "#ffffff"})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(invalid.unwrap_err().code, ProviderErrorCode::InvalidRequest);
    provider
        .call(
            "wx.setNavigationBarColor",
            json!({"frontColor": "#ffffff", "backgroundColor": "#000000"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(
        provider.ui_state().navigation_bar.as_ref().unwrap()["frontColor"],
        "#ffffff"
    );

    let title = provider
        .call(
            "wx.setNavigationBarTitle",
            json!({"title": "Saved"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(title["errMsg"], "setNavigationBarTitle:ok");
    assert_eq!(
        provider.ui_state().navigation_bar_title.as_deref(),
        Some("Saved")
    );

    let share = provider
        .call(
            "wx.showShareMenu",
            json!({"withShareTicket": true, "menus": ["shareAppMessage", "shareTimeline"]})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(share["errMsg"], "showShareMenu:ok");
    assert_eq!(
        provider.ui_state().share_menu.as_ref().unwrap()["menus"],
        json!(["shareAppMessage", "shareTimeline"])
    );
    let invalid_menu = provider.call(
        "wx.showShareMenu",
        json!({"menus": ["wechat"]}).as_object().unwrap(),
        &context,
    );
    assert_eq!(
        invalid_menu.unwrap_err().code,
        ProviderErrorCode::InvalidRequest
    );
    provider
        .call("wx.hideShareMenu", &Map::new(), &context)
        .unwrap();
    assert!(provider.ui_state().share_menu.is_none());
    provider
        .call("wx.hideHomeButton", &Map::new(), &context)
        .unwrap();
    assert!(provider.ui_state().home_button_hidden);
}

#[test]
fn get_user_info_returns_empty_public_fields_without_a_wechat_session() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let empty = provider
        .call("wx.getUserInfo", &Map::new(), &context)
        .unwrap();
    assert_eq!(empty["errMsg"], "getUserInfo:ok");
    assert_eq!(empty["userInfo"]["nickName"], "");
    assert_eq!(empty["userInfo"]["avatarUrl"], "");
    assert!(empty.get("signature").is_none());
    assert!(empty.get("encryptedData").is_none());
    assert!(empty.get("iv").is_none());

    let mut denied = provider.deny("profile");
    let error = denied
        .call("wx.getUserInfo", &Map::new(), &context)
        .expect_err("explicit profile denial");
    assert_eq!(error.code, ProviderErrorCode::PermissionDenied);

    let profile = UserProfileSnapshot {
        nick_name: "Ada".into(),
        avatar_url: "https://example.test/avatar.png".into(),
        ..UserProfileSnapshot::default()
    };
    let provided = SandboxProvider::new()
        .grant("profile")
        .with_user_profile(profile)
        .call("wx.getUserInfo", &Map::new(), &context)
        .unwrap();
    assert_eq!(provided["userInfo"]["nickName"], "Ada");
    assert_eq!(
        provided["userInfo"]["avatarUrl"],
        "https://example.test/avatar.png"
    );
    assert!(provided.get("signature").is_none());
}

#[test]
fn inner_audio_provider_models_transport_state_and_rejects_invalid_commands() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let create = provider
        .call(
            "wx.innerAudioContext",
            json!({"contextId": "audio-1", "command": "create"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(create["paused"], true);
    assert_eq!(provider.inner_audio_state("audio-1").unwrap().src, "");

    let set = provider
        .call(
            "wx.innerAudioContext",
            json!({
                "contextId": "audio-1", "command": "set",
                "src": "https://example.test/song.mp3", "volume": 0.5,
                "loop": true, "playbackRate": 1.25
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(set["src"], "https://example.test/song.mp3");
    assert_eq!(set["volume"], 0.5);
    assert_eq!(set["loop"], true);

    let playing = provider
        .call(
            "wx.innerAudioContext",
            json!({"contextId": "audio-1", "command": "play"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(playing["paused"], false);
    assert_eq!(playing["event"], "play");
    let seeked = provider
        .call(
            "wx.innerAudioContext",
            json!({"contextId": "audio-1", "command": "seek", "position": 3.5})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(seeked["currentTime"], 3.5);
    assert_eq!(seeked["event"], "seeked");

    let mut missing = SandboxProvider::new();
    missing
        .call(
            "wx.innerAudioContext",
            json!({"contextId": "audio-2", "command": "create"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    let error = missing
        .call(
            "wx.innerAudioContext",
            json!({"contextId": "audio-2", "command": "play"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(error.code, ProviderErrorCode::InvalidRequest);

    let destroyed = provider
        .call(
            "wx.innerAudioContext",
            json!({"contextId": "audio-1", "command": "destroy"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(destroyed["destroyed"], true);
    assert!(provider.inner_audio_state("audio-1").is_none());
    let after_destroy = provider
        .call(
            "wx.innerAudioContext",
            json!({"contextId": "audio-1", "command": "play"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(after_destroy.code, ProviderErrorCode::InvalidRequest);
}

#[test]
fn audio_context_provider_reuses_component_scoped_inner_audio_state() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let created = provider
        .call(
            "wx.audioContext",
            json!({"contextId": "component-audio-intro", "command": "create"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(created["paused"], true);
    let set = provider
        .call(
            "wx.audioContext",
            json!({
                "contextId": "component-audio-intro",
                "command": "set",
                "src": "https://example.test/intro.mp3"
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(set["src"], "https://example.test/intro.mp3");
    let playing = provider
        .call(
            "wx.audioContext",
            json!({"contextId": "component-audio-intro", "command": "play"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(playing["paused"], false);
    let seeked = provider
        .call(
            "wx.audioContext",
            json!({
                "contextId": "component-audio-intro",
                "command": "seek",
                "position": 2.5
            })
            .as_object()
            .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(seeked["currentTime"], 2.5);
    assert_eq!(
        provider
            .inner_audio_state("component-audio-intro")
            .unwrap()
            .src,
        "https://example.test/intro.mp3"
    );
    let invalid = provider.call(
        "wx.audioContext",
        json!({"contextId": "component-audio-intro", "command": "seek", "position": -1})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(invalid.unwrap_err().code, ProviderErrorCode::InvalidRequest);
}

#[test]
fn video_context_provider_models_transport_ui_and_release() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let create = provider
        .call(
            "wx.videoContext",
            json!({"contextId":"video-1","videoId":"hero","command":"create"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(create["videoId"], "hero");
    let playing = provider
        .call(
            "wx.videoContext",
            json!({"contextId":"video-1","command":"play"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(playing["playing"], true);
    let seeked = provider
        .call(
            "wx.videoContext",
            json!({"contextId":"video-1","command":"seek","position":12.5})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(seeked["position"], 12.5);
    provider
        .call(
            "wx.videoContext",
            json!({"contextId":"video-1","command":"sendDanmu","text":"hello","color":"#fff"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    let fullscreen = provider.call(
        "wx.videoContext",
        json!({"contextId":"video-1","command":"requestFullScreen","direction":"landscape"})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(
        fullscreen.unwrap_err().code,
        ProviderErrorCode::InvalidRequest
    );
    provider
        .call(
            "wx.videoContext",
            json!({"contextId":"video-1","command":"hideStatusBar"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert!(!provider.video_state("video-1").unwrap().status_bar_visible);
    let destroyed = provider
        .call(
            "wx.videoContext",
            json!({"contextId":"video-1","command":"destroy"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(destroyed["destroyed"], true);
    assert!(provider.video_state("video-1").is_none());
    assert!(provider
        .call(
            "wx.videoContext",
            json!({"contextId":"video-1","command":"play"})
                .as_object()
                .unwrap(),
            &context,
        )
        .is_err());
}

#[test]
fn camera_context_provider_validates_permission_options_and_no_device_fallback() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let created = provider
        .call(
            "wx.cameraContext",
            json!({"contextId":"camera-1","command":"create"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(created["contextId"], "camera-1");
    assert_eq!(created["recording"], false);

    let denied = provider.call(
        "wx.cameraContext",
        json!({"contextId":"camera-1","command":"takePhoto","quality":"high"})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(
        denied.unwrap_err().code,
        ProviderErrorCode::PermissionDenied
    );

    provider = provider.grant("photos/camera");
    let invalid_quality = provider.call(
        "wx.cameraContext",
        json!({"contextId":"camera-1","command":"takePhoto","quality":"best"})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(
        invalid_quality.unwrap_err().code,
        ProviderErrorCode::InvalidRequest
    );
    let invalid_timeout = provider.call(
        "wx.cameraContext",
        json!({"contextId":"camera-1","command":"startRecord","timeout":61})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(
        invalid_timeout.unwrap_err().code,
        ProviderErrorCode::InvalidRequest
    );
    let unsupported = provider.call(
        "wx.cameraContext",
        json!({"contextId":"camera-1","command":"takePhoto","quality":"low"})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(
        unsupported.unwrap_err().code,
        ProviderErrorCode::Unsupported
    );
    assert_eq!(
        provider.camera_state("camera-1").unwrap().last_quality,
        "low"
    );

    let frame = provider.call(
        "wx.cameraContext",
        json!({"contextId":"camera-1","command":"frameStart"})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(frame.unwrap_err().code, ProviderErrorCode::Unsupported);
    let destroyed = provider
        .call(
            "wx.cameraContext",
            json!({"contextId":"camera-1","command":"destroy"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(destroyed["destroyed"], true);
    assert!(provider.camera_state("camera-1").is_none());
    let after_destroy = provider.call(
        "wx.cameraContext",
        json!({"contextId":"camera-1","command":"takePhoto"})
            .as_object()
            .unwrap(),
        &context,
    );
    assert_eq!(
        after_destroy.unwrap_err().code,
        ProviderErrorCode::InvalidRequest
    );
}

#[test]
fn menu_button_rect_uses_host_geometry_and_zero_fallback() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext::default();
    let zero = provider
        .call("wx.getMenuButtonBoundingClientRect", &Map::new(), &context)
        .unwrap();
    assert_eq!(
        zero,
        json!({"left": 0.0, "right": 0.0, "top": 0.0, "bottom": 0.0, "width": 0.0, "height": 0.0})
    );

    let host = HostMetadata {
        menu_button_rect: Some(crate::MenuButtonRect {
            left: 278.5,
            right: 365.25,
            top: 56.75,
            bottom: 88.5,
            width: 86.75,
            height: 31.75,
        }),
        ..HostMetadata::default()
    };
    let injected = provider
        .call(
            "wx.getMenuButtonBoundingClientRect",
            &Map::new(),
            &ProviderContext {
                host,
                ..ProviderContext::default()
            },
        )
        .unwrap();
    assert_eq!(injected["left"], 278.5);
    assert_eq!(injected["right"], 365.25);
    assert_eq!(injected["top"], 56.75);
    assert_eq!(injected["bottom"], 88.5);
    assert_eq!(injected["width"], 86.75);
    assert_eq!(injected["height"], 31.75);

    let expired = ProviderContext {
        now_ns: 10,
        deadline_ns: Some(10),
        ..ProviderContext::default()
    };
    assert_eq!(
        provider
            .call("wx.getMenuButtonBoundingClientRect", &Map::new(), &expired)
            .unwrap_err()
            .code,
        ProviderErrorCode::Timeout
    );
}

#[test]
fn system_setting_returns_provider_snapshot_and_checks_deadline() {
    let provider = SandboxProvider::new().with_system_setting(SystemSettingSnapshot {
        bluetooth_enabled: true,
        location_enabled: true,
        wifi_enabled: false,
        device_orientation: "landscape".to_owned(),
    });
    let result = provider
        .clone()
        .call(
            "wx.getSystemSetting",
            &Map::new(),
            &ProviderContext::default(),
        )
        .unwrap();
    assert_eq!(
        result,
        json!({
            "bluetoothEnabled": true,
            "locationEnabled": true,
            "wifiEnabled": false,
            "deviceOrientation": "landscape"
        })
    );

    let expired = ProviderContext {
        now_ns: 42,
        deadline_ns: Some(42),
        ..ProviderContext::default()
    };
    let error = provider
        .clone()
        .call("wx.getSystemSetting", &Map::new(), &expired)
        .expect_err("expired sync calls must fail at provider boundary");
    assert_eq!(error.code, ProviderErrorCode::Timeout);
}

#[test]
fn user_profile_requires_desc_and_returns_documented_snapshot() {
    let profile = UserProfileSnapshot {
        nick_name: "Ada".into(),
        avatar_url: "https://example.test/avatar.png".into(),
        gender: 1,
        country: "US".into(),
        province: "CA".into(),
        city: "San Francisco".into(),
        language: "en".into(),
    };
    let mut provider = SandboxProvider::new()
        .grant("profile")
        .with_user_profile(profile.clone());
    let context = ProviderContext::default();
    let missing_desc = provider
        .call("wx.getUserProfile", &Map::new(), &context)
        .expect_err("getUserProfile requires a consent description");
    assert_eq!(missing_desc.code, ProviderErrorCode::InvalidRequest);
    assert!(missing_desc.message.contains("desc"));

    let blank_desc = provider
        .call(
            "wx.getUserProfile",
            json!({"desc": "   "}).as_object().unwrap(),
            &context,
        )
        .expect_err("whitespace-only consent descriptions are invalid");
    assert_eq!(blank_desc.code, ProviderErrorCode::InvalidRequest);

    let result = provider
        .call(
            "wx.getUserProfile",
            json!({"desc": "Personalize your profile"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(result["errMsg"], "getUserProfile:ok");
    assert_eq!(result["userInfo"], serde_json::to_value(profile).unwrap());
    let raw_data = result["rawData"].as_str().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(raw_data).unwrap(),
        result["userInfo"]
    );
    assert_eq!(result["encryptedData"], "");
    assert_eq!(result["iv"], "");
    assert!(result["signature"]
        .as_str()
        .unwrap()
        .starts_with("weapp-sandbox-signature-"));
}

#[test]
fn user_profile_permission_is_checked_before_consent_validation() {
    let mut provider = SandboxProvider::new();
    let error = provider
        .call(
            "wx.getUserProfile",
            json!({"desc": "Personalize your profile"})
                .as_object()
                .unwrap(),
            &ProviderContext::default(),
        )
        .expect_err("profile access without host permission must fail");
    assert_eq!(error.code, ProviderErrorCode::PermissionDenied);
}

#[test]
fn filesystem_readdir_projects_immediate_children_and_sorts() {
    let mut provider = SandboxProvider::new()
        .seed_file("/docs/z.txt", "z")
        .seed_file("/docs/a.txt", "a")
        .seed_file("/docs/nested/value.json", "{}")
        .seed_file("/root.txt", "root");
    let context = ProviderContext::default();
    let docs = provider
        .call(
            "wx.fs.readdir",
            json!({"dirPath": "/docs"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(docs["errMsg"], "readdir:ok");
    assert_eq!(docs["files"], json!(["a.txt", "nested", "z.txt"]));
    let root = provider
        .call(
            "wx.fs.readdir",
            json!({"dirPath": "/"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(root["files"], json!(["docs", "root.txt"]));
    let empty = provider
        .call(
            "wx.fs.readdir",
            json!({"dirPath": "/missing"}).as_object().unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(empty["files"], json!([]));
    let invalid = provider
        .call("wx.fs.readdir", &Map::new(), &context)
        .expect_err("dirPath is required");
    assert_eq!(invalid.code, ProviderErrorCode::InvalidRequest);
}

#[test]
fn socket_provider_models_open_send_and_close_without_network() {
    let mut provider = SandboxProvider::new();
    let context = ProviderContext {
        session_id: "socket-test".into(),
        host: HostMetadata::default(),
        now_ns: 1,
        ..ProviderContext::default()
    };
    let opened = provider
        .call(
            "wx.connectSocket",
            json!({"url": "wss://example.test/socket", "protocols": ["json"]})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(opened["errMsg"], "connectSocket:ok");
    assert_eq!(opened["readyState"], "OPEN");
    let socket_id = opened["socketId"].as_str().unwrap().to_owned();
    let sent = provider
        .call(
            "wx.socketTask.send",
            json!({"socketId": socket_id, "data": "hello"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(sent["errMsg"], "sendSocketMessage:ok");
    assert_eq!(
        provider.socket_state(&socket_id).unwrap().sent,
        vec![json!("hello")]
    );
    let closed = provider
        .call(
            "wx.socketTask.close",
            json!({"socketId": socket_id, "code": 1001, "reason": "done"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap();
    assert_eq!(closed["errMsg"], "closeSocket:ok");
    assert_eq!(closed["readyState"], "CLOSED");
    assert_eq!(
        provider.socket_state(&socket_id).unwrap().close_code,
        Some(1001)
    );
    let error = provider
        .call(
            "wx.socketTask.send",
            json!({"socketId": socket_id, "data": "after-close"})
                .as_object()
                .unwrap(),
            &context,
        )
        .unwrap_err();
    assert_eq!(error.code, ProviderErrorCode::InvalidRequest);
}
