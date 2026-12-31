use super::*;

/// Resolve a navigation URL exactly once at the runtime boundary.  WeChat
/// accepts both `url: "pages/detail?id=7"` and an explicit `query` object;
/// the path used by the page stack excludes the query and fragment while the
/// page's onLoad argument contains stringified values.  Explicit query keys
/// win over URL keys, matching the options object used by the native APIs.
pub(super) fn navigation_target(
    manifest: &ContainerManifestV1,
    name: &str,
    raw_path: Option<&str>,
    explicit_query: Option<&Value>,
) -> Result<(Option<String>, Value), BridgeError> {
    navigation_target_impl(manifest, name, raw_path, explicit_query, true)
}

pub(super) fn navigation_target_unchecked(
    manifest: &ContainerManifestV1,
    name: &str,
    raw_path: Option<&str>,
    explicit_query: Option<&Value>,
) -> Result<(Option<String>, Value), BridgeError> {
    navigation_target_impl(manifest, name, raw_path, explicit_query, false)
}

pub(super) fn navigation_target_impl(
    manifest: &ContainerManifestV1,
    name: &str,
    raw_path: Option<&str>,
    explicit_query: Option<&Value>,
    check_route: bool,
) -> Result<(Option<String>, Value), BridgeError> {
    let Some(raw_path) = raw_path else {
        return Ok((None, json!({})));
    };
    let raw_path = raw_path.trim();
    if raw_path.is_empty() {
        return Err(BridgeError::invalid("navigation path cannot be empty"));
    }
    let (without_fragment, _) = raw_path.split_once('#').unwrap_or((raw_path, ""));
    let (path, query_text) = without_fragment
        .split_once('?')
        .map_or((without_fragment, ""), |(path, query)| (path, query));
    let path = path.trim_start_matches('/').to_owned();
    if path.is_empty() {
        return Err(BridgeError::invalid("navigation path cannot be empty"));
    }

    let mut query = Map::new();
    for pair in query_text.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode_query(key)?;
        if key.is_empty() {
            return Err(BridgeError::invalid("navigation query key cannot be empty"));
        }
        query.insert(key, Value::String(percent_decode_query(value)?));
    }
    if let Some(value) = explicit_query {
        let object = value
            .as_object()
            .ok_or_else(|| BridgeError::invalid("query must be an object"))?;
        for (key, value) in object {
            query.insert(key.clone(), Value::String(stringify_query_value(value)));
        }
    }

    if check_route && !manifest.routes.is_empty() {
        let route = manifest
            .routes
            .iter()
            .find(|route| route.path == path)
            .ok_or_else(|| BridgeError::invalid(format!("unknown route {path}")))?;
        if name == "wx.switchTab" && route.kind != container_ir::RouteKind::Tab {
            return Err(BridgeError::invalid(format!(
                "wx.switchTab requires a tab route, got {path}"
            )));
        }
        // Tab-bar pages are roots that can only be selected with switchTab.
        // WeChat rejects navigateTo/redirectTo before touching the page stack;
        // accepting them here would create a second tab instance and emit
        // lifecycle callbacks that the host could never observe in DevTools.
        if matches!(name, "wx.navigateTo" | "wx.redirectTo")
            && route.kind == container_ir::RouteKind::Tab
        {
            return Err(BridgeError::invalid(format!(
                "{name} cannot target a tab route, use wx.switchTab for {path}"
            )));
        }
    }
    Ok((Some(path), Value::Object(query)))
}

pub(super) fn stringify_query_value(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

pub(super) fn percent_decode_query(value: &str) -> Result<String, BridgeError> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            b'%' => {
                if index + 2 >= bytes.len() {
                    return Err(BridgeError::invalid(
                        "navigation query has incomplete percent escape",
                    ));
                }
                let high = hex_nibble(bytes[index + 1]).ok_or_else(|| {
                    BridgeError::invalid("navigation query has invalid percent escape")
                })?;
                let low = hex_nibble(bytes[index + 2]).ok_or_else(|| {
                    BridgeError::invalid("navigation query has invalid percent escape")
                })?;
                output.push((high << 4) | low);
                index += 3;
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(output)
        .map_err(|_| BridgeError::invalid("navigation query is not valid UTF-8"))
}

pub(super) fn hex_nibble(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

pub(super) fn page_payload(
    runtime: &ContainerRuntime,
    id: PageId,
    ok: bool,
) -> Result<Value, BridgeError> {
    let page = runtime
        .pages()
        .get(id)
        .ok_or_else(|| BridgeError::invalid("page not found after navigation"))?;
    Ok(json!({"ok": ok, "page": page, "pageId": id.0}))
}

pub(super) fn with_page_hooks(mut page: Value, hooks: Value) -> Result<Value, BridgeError> {
    let object = page
        .as_object_mut()
        .ok_or_else(|| BridgeError::invalid("page payload must be an object"))?;
    object.insert("hooks".into(), hooks);
    Ok(page)
}

pub(super) fn runtime_error(error: RuntimeError, code: BridgeErrorCode) -> BridgeError {
    BridgeError::new(code, error.to_string())
}

pub(super) fn provider_bridge_error(error: ProviderError) -> BridgeError {
    let code = match error.code {
        ProviderErrorCode::InvalidRequest => BridgeErrorCode::InvalidRequest,
        ProviderErrorCode::PermissionDenied => BridgeErrorCode::PermissionDenied,
        ProviderErrorCode::Timeout => BridgeErrorCode::Timeout,
        ProviderErrorCode::Cancelled => BridgeErrorCode::Cancelled,
        ProviderErrorCode::Unsupported => BridgeErrorCode::UnsupportedCapability,
    };
    let mut bridge = BridgeError::new(code, error.message);
    bridge.retryable = error.retryable;
    bridge
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
pub(super) fn complete_engine_task<T>(
    result: Result<T, EngineError>,
    checkpoint: Result<(), EngineError>,
) -> Result<T, EngineError> {
    match (result, checkpoint) {
        (_, Err(error))
            if matches!(
                error.code,
                EngineErrorCode::Timeout
                    | EngineErrorCode::Cancelled
                    | EngineErrorCode::RequiresRestart
                    | EngineErrorCode::Interrupted
            ) =>
        {
            Err(error)
        }
        (Err(error), _) | (Ok(_), Err(error)) => Err(error),
        (Ok(values), Ok(())) => Ok(values),
    }
}

pub(super) fn engine_bridge_error(error: EngineError, fallback: BridgeErrorCode) -> BridgeError {
    let code = match error.code {
        EngineErrorCode::ModuleLoad => BridgeErrorCode::ModuleLoad,
        EngineErrorCode::Call
        | EngineErrorCode::Microtasks
        | EngineErrorCode::Snapshot
        | EngineErrorCode::Interrupted => fallback,
        EngineErrorCode::Timeout => BridgeErrorCode::Timeout,
        EngineErrorCode::Cancelled => BridgeErrorCode::Cancelled,
        EngineErrorCode::RequiresRestart | EngineErrorCode::UnsupportedExecutionBudget => {
            BridgeErrorCode::Engine
        }
    };
    BridgeError::new(code, error.to_string())
}

pub(super) fn is_storage_api(name: &str) -> bool {
    matches!(
        name,
        "wx.setStorage"
            | "wx.setStorageSync"
            | "wx.getStorage"
            | "wx.getStorageSync"
            | "wx.getStorageInfo"
            | "wx.getStorageInfoSync"
            | "wx.removeStorage"
            | "wx.removeStorageSync"
            | "wx.clearStorage"
            | "wx.clearStorageSync"
            | "wx.batchSetStorage"
            | "wx.batchSetStorageSync"
            | "wx.batchGetStorage"
            | "wx.batchGetStorageSync"
    )
}

pub(super) fn batch_get_storage_response(
    storage: &container_core::MemoryStorage,
    name: &str,
    support: CapabilitySupport,
    payload: &Map<String, Value>,
) -> Result<Value, BridgeError> {
    use container_core::StorageValueRef;

    let keys = payload
        .get("keyList")
        .and_then(Value::as_array)
        .filter(|keys| keys.len() <= 100_000)
        .ok_or_else(|| BridgeError::invalid("storage batch requires a bounded keyList array"))?;
    // Match the guest's aggregate read budget before cloning any repeated values.
    let mut remaining = 64 * 1024 * 1024u64;
    for key in keys {
        let key = key
            .as_str()
            .filter(|key| !key.trim().is_empty())
            .ok_or_else(|| BridgeError::invalid("key must be a non-empty string"))?;
        let size = storage.entry_usage(key).map_or(2, |usage| usage.value_bytes);
        remaining = remaining.checked_sub(size).ok_or_else(|| {
            BridgeError::invalid("storage batch read exceeds result byte limit")
        })?;
    }

    // JSON arrays encode undefined as null. Keep the scalar getStorage flags
    // positional too, so missing, empty string, null and undefined stay distinct.
    let mut values = Vec::with_capacity(keys.len());
    let mut found = Vec::with_capacity(keys.len());
    let mut undefined = Vec::with_capacity(keys.len());
    for key in keys {
        let entry = storage.value(key.as_str().expect("validated storage key"));
        found.push(Value::Bool(entry.is_some()));
        undefined.push(Value::Bool(matches!(entry, Some(StorageValueRef::Undefined))));
        values.push(match entry {
            Some(StorageValueRef::Json(value)) => value.clone(),
            Some(StorageValueRef::Undefined) => Value::Null,
            None => Value::String(String::new()),
        });
    }
    let err_msg = format!("{name}:ok");
    let mut response = json!({"ok":true,"name":name,"support":support,"errMsg":err_msg});
    response["found"] = Value::Array(found);
    response["undefined"] = Value::Array(undefined);
    if name.ends_with("Sync") {
        response["result"] = Value::Array(values);
    } else {
        response["result"] = json!({"errMsg":err_msg});
        response["result"]["dataList"] = Value::Array(values);
    }
    Ok(response)
}

pub(super) fn is_observer_api(name: &str) -> bool {
    matches!(
        name,
        "wx.createIntersectionObserver" | "wx.createMediaQueryObserver"
    )
}

pub(super) fn effect_continuation_stopped(message: &BridgeEnvelope) -> bool {
    message
        .payload
        .get("error")
        .is_some_and(|error| error["code"] == "ERR_TIMEOUT")
}

pub(super) fn is_timer_api(name: &str) -> bool {
    matches!(
        name,
        "setTimeout" | "clearTimeout" | "setInterval" | "clearInterval"
    )
}

pub(super) fn is_navigation_api(name: &str) -> bool {
    matches!(
        name,
        "wx.navigateTo"
            | "wx.redirectTo"
            | "wx.reLaunch"
            | "wx.switchTab"
            | "wx.navigateBack"
            | "wx.preloadPage"
            | "wx.setNavigationBarTitle"
            | "wx.setNavigationBarColor"
    )
}

pub(super) fn is_provider_api(name: &str) -> bool {
    matches!(
        name,
        "wx.getSystemInfoSync"
            | "wx.getSystemInfo"
            | "wx.getSystemInfoAsync"
            | "wx.getAppBaseInfo"
            | "wx.getDeviceInfo"
            | "wx.getWindowInfo"
            | "wx.getSystemSetting"
            | "wx.getMenuButtonBoundingClientRect"
            | "wx.getAccountInfoSync"
            | "wx.getExtConfigSync"
            | "wx.getExtConfig"
            | "wx.getAppAuthorizeSetting"
            | "wx.getLaunchOptionsSync"
            | "wx.getEnterOptionsSync"
            | "wx.getBatteryInfo"
            | "wx.getBatteryInfoSync"
            | "wx.getScreenBrightness"
            | "wx.setScreenBrightness"
            | "wx.authorize"
            | "wx.openSetting"
            | "wx.getSetting"
            | "wx.request"
            | "wx.uploadFile"
            | "wx.downloadFile"
            | "wx.connectSocket"
            | "wx.socketTask.send"
            | "wx.socketTask.close"
            | "wx.getFileSystemManager"
            | "wx.saveFile"
            | "wx.removeSavedFile"
            | "wx.getFileInfo"
            | "wx.getSavedFileInfo"
            | "wx.getSavedFileList"
            | "wx.canvas.draw"
            | "wx.setClipboardData"
            | "wx.getClipboardData"
            | "wx.setKeepScreenOn"
            | "wx.getNetworkType"
            | "wx.vibrateShort"
            | "wx.vibrateLong"
            | "wx.login"
            | "wx.checkSession"
            | "wx.getUserProfile"
            | "wx.redirectToMiniProgram"
            | "wx.shareAppMessage"
            | "wx.shareTimeline"
            | "wx.chooseMedia"
            | "wx.chooseImage"
            | "wx.innerAudioContext"
            | "wx.audioContext"
            | "wx.createCameraContext"
            | "wx.cameraContext"
            | "wx.videoContext"
            | "wx.getLocation"
            | "wx.chooseLocation"
            | "wx.openLocation"
            | "wx.createIntersectionObserver"
            | "wx.createMediaQueryObserver"
            | "wx.startLocationUpdate"
            | "wx.stopLocationUpdate"
            | "wx.scanCode"
            | "wx.showToast"
            | "wx.hideToast"
            | "wx.showLoading"
            | "wx.hideLoading"
            | "wx.showModal"
            | "wx.showActionSheet"
            | "wx.pageScrollTo"
            | "wx.setNavigationBarColor"
            | "wx.fs.readFile"
            | "wx.fs.writeFile"
            | "wx.fs.access"
            | "wx.fs.unlink"
            | "wx.fs.readdir"
            | "wx.fs.readdirSync"
    )
}

pub(super) fn is_selector_query_api(name: &str) -> bool {
    matches!(name, "wx.createSelectorQuery" | "SelectorQuery")
}

pub(super) fn pin_touch_route(value: Value, route: &TouchRoute) -> Result<Value, BridgeError> {
    let mut object = object_payload(&value)?.clone();
    for key in ["x", "y", "clientX", "clientY"] {
        if let Some(value) = object.get(key) {
            let coordinate = value
                .as_f64()
                .ok_or_else(|| BridgeError::invalid("touch coordinates must be numeric"))?;
            if !(coordinate as f32).is_finite() {
                return Err(BridgeError::invalid(
                    "touch coordinates must be finite f32 values",
                ));
            }
        }
    }
    let target = route
        .nodes
        .last()
        .ok_or_else(|| BridgeError::invalid("touch route is empty"))?;
    object.insert("target".into(), json!(target.identity));
    object.insert(
        "path".into(),
        json!(route
            .nodes
            .iter()
            .map(|node| &node.identity)
            .collect::<Vec<_>>()),
    );
    pin_event_receiver(&mut object, route.page);
    Ok(Value::Object(object))
}

pub(super) fn pin_event_receiver(object: &mut Map<String, Value>, page: Option<PageId>) {
    for key in [
        "pageIndex",
        "page_index",
        "page_id",
        "handler",
        "handlers",
        "method",
        "ownerScopeId",
        "dataset",
        "mark",
    ] {
        object.remove(key);
    }
    if let Some(page) = page {
        object.insert("pageId".into(), json!(page.0));
    } else {
        object.remove("pageId");
    }
}

pub(super) fn find_render_path<'a>(node: &'a RenderNode, id: &str) -> Option<Vec<&'a RenderNode>> {
    fn find<'a>(
        node: &'a RenderNode,
        id: &str,
        identity: bool,
        path: &mut Vec<&'a RenderNode>,
    ) -> bool {
        path.push(node);
        if (identity && node.event_identity.as_deref() == Some(id)) || (!identity && node.id == id)
        {
            return true;
        }
        for child in &node.children {
            if find(child, id, identity, path) {
                return true;
            }
        }
        path.pop();
        false
    }
    let mut path = Vec::new();
    if find(node, id, true, &mut path) || find(node, id, false, &mut path) {
        Some(path)
    } else {
        None
    }
}

pub(super) fn find_render_node<'a>(node: &'a RenderNode, id: &str) -> Option<&'a RenderNode> {
    fn find<'a>(node: &'a RenderNode, id: &str, identity: bool) -> Option<&'a RenderNode> {
        if (identity && node.event_identity.as_deref() == Some(id)) || (!identity && node.id == id)
        {
            return Some(node);
        }
        node.children
            .iter()
            .find_map(|child| find(child, id, identity))
    }
    find(node, id, true).or_else(|| find(node, id, false))
}

#[derive(Debug, Default)]
pub(super) struct SelectorFields {
    pub(super) id: bool,
    pub(super) dataset: bool,
    pub(super) mark: bool,
    pub(super) rect: bool,
    pub(super) size: bool,
    pub(super) scroll_offset: bool,
    pub(super) context: bool,
    pub(super) node: bool,
    pub(super) geometry: Vec<String>,
    pub(super) properties: Vec<String>,
    pub(super) computed_style: Vec<String>,
}

/// Keep capture and eventual geometry projection on exactly the same scope.
/// A present camelCase key (including null or an invalid value) takes priority;
/// snake_case is the compatibility alias only when camelCase is absent.
pub(super) fn selector_query_scope_id(
    query: &Map<String, Value>,
) -> Result<Option<&str>, BridgeError> {
    match query.get("scopeId").or_else(|| query.get("scope_id")) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(scope)) if !scope.trim().is_empty() => Ok(Some(scope.as_str())),
        _ => Err(BridgeError::invalid(
            "selector query scopeId must be a nonempty string",
        )),
    }
}

pub(super) fn parse_selector_fields(
    value: Option<&Value>,
) -> Result<Option<SelectorFields>, BridgeError> {
    let Some(value) = value else { return Ok(None) };
    let mut fields = SelectorFields::default();
    match value {
        Value::Null => Ok(None),
        Value::Array(values) => {
            for field in values {
                let field = field.as_str().ok_or_else(|| {
                    BridgeError::invalid("selector query fields array must contain strings")
                })?;
                match field {
                    "id" => fields.id = true,
                    "dataset" => fields.dataset = true,
                    "mark" => fields.mark = true,
                    "rect" | "boundingClientRect" => fields.rect = true,
                    "size" => fields.size = true,
                    "scrollOffset" => fields.scroll_offset = true,
                    "context" => fields.context = true,
                    "node" => fields.node = true,
                    "left" | "top" | "right" | "bottom" | "width" | "height" | "x" | "y" => {
                        fields.geometry.push(field.to_owned())
                    }
                    other => fields.properties.push(other.to_owned()),
                }
            }
            Ok(Some(fields))
        }
        Value::Object(values) => {
            for (field, enabled) in values {
                match field.as_str() {
                    "properties" => {
                        let properties = enabled.as_array().ok_or_else(|| {
                            BridgeError::invalid(
                                "selector query fields.properties must be an array",
                            )
                        })?;
                        for property in properties {
                            fields.properties.push(
                                property.as_str().map(str::to_owned).ok_or_else(|| {
                                    BridgeError::invalid(
                                        "selector query fields.properties must contain strings",
                                    )
                                })?,
                            );
                        }
                    }
                    "computedStyle" => {
                        let styles = enabled.as_array().ok_or_else(|| {
                            BridgeError::invalid(
                                "selector query fields.computedStyle must be an array",
                            )
                        })?;
                        for style in styles {
                            fields.computed_style.push(
                                style.as_str().map(str::to_owned).ok_or_else(|| {
                                    BridgeError::invalid(
                                        "selector query fields.computedStyle must contain strings",
                                    )
                                })?,
                            );
                        }
                    }
                    name => {
                        let enabled = enabled.as_bool().ok_or_else(|| {
                            BridgeError::invalid(format!(
                                "selector query fields.{name} must be boolean"
                            ))
                        })?;
                        if !enabled {
                            continue;
                        }
                        match name {
                            "id" => fields.id = true,
                            "dataset" => fields.dataset = true,
                            "mark" => fields.mark = true,
                            "rect" | "boundingClientRect" => fields.rect = true,
                            "size" => fields.size = true,
                            "scrollOffset" => fields.scroll_offset = true,
                            "context" => fields.context = true,
                            "node" => fields.node = true,
                            "left" | "top" | "right" | "bottom" | "width" | "height" | "x"
                            | "y" => fields.geometry.push(name.to_owned()),
                            _ => {}
                        }
                    }
                }
            }
            Ok(Some(fields))
        }
        _ => Err(BridgeError::invalid(
            "selector query fields must be an array or object",
        )),
    }
}

pub(super) fn selector_result(
    node: &container_render_skia::RenderNode,
    fields: Option<&SelectorFields>,
    operation: &str,
) -> Value {
    if operation == "node" {
        return json!({"node": {"type": node.tag.as_deref().unwrap_or("unknown"), "id": node.id}});
    }
    if operation == "fields" && fields.is_none() {
        return Value::Object(Map::new());
    }
    if fields.is_none() && operation != "fields" {
        let scroll = node.scroll_offset.unwrap_or_default();
        let (scroll_width, scroll_height) = node.scroll_content_extent();
        return selector_geometry::basic_selector_geometry(
            Some((
                node.attributes.get("id").map(String::as_str).unwrap_or(""),
                &node.dataset,
            )),
            [
                f64::from(node.bounds.x),
                f64::from(node.bounds.y),
                f64::from(node.bounds.width),
                f64::from(node.bounds.height),
            ],
            [f64::from(scroll.scroll_left), f64::from(scroll.scroll_top)],
            Some([f64::from(scroll_width), f64::from(scroll_height)]),
            operation,
        );
    }
    // Query extents use the same accepted native content model as scroll clamping,
    // independent of the node's current scroll offset or its display transform.
    let (scroll_width, scroll_height) = node.scroll_content_extent();
    let scroll = json!({"scrollLeft": node.scroll_offset.unwrap_or_default().scroll_left, "scrollTop": node.scroll_offset.unwrap_or_default().scroll_top,
        "scrollWidth":scroll_width,"scrollHeight":scroll_height});
    if operation == "scrollOffset" {
        let Some(fields) = fields else { return scroll };
        if fields.scroll_offset {
            return scroll;
        }
        return Value::Object(Map::new());
    }
    let rect = json!({
        "left": node.bounds.x,
        "top": node.bounds.y,
        "right": node.bounds.x + node.bounds.width,
        "bottom": node.bounds.y + node.bounds.height,
        "width": node.bounds.width,
        "height": node.bounds.height,
        "x": node.bounds.x,
        "y": node.bounds.y,
    });
    let Some(fields) = fields else {
        let mut rect = rect;
        rect.as_object_mut()
            .unwrap()
            .insert("id".into(), Value::String(node.id.clone()));
        return rect;
    };
    let mut selected = Map::new();
    let rect_object = rect.as_object().unwrap();
    if fields.id {
        selected.insert(
            "id".into(),
            Value::String(node.attributes.get("id").cloned().unwrap_or_default()),
        );
    }
    if fields.dataset {
        selected.insert(
            "dataset".into(),
            Value::Object(
                node.dataset
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
        );
    }
    if fields.mark {
        selected.insert(
            "mark".into(),
            Value::Object(
                node.mark
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            ),
        );
    }
    if fields.rect {
        selected.extend(rect_object.clone());
    }
    if fields.size {
        selected.insert("width".into(), Value::from(node.bounds.width));
        selected.insert("height".into(), Value::from(node.bounds.height));
    }
    for property in &fields.geometry {
        if let Some(value) = rect_object.get(property) {
            selected.insert(property.clone(), value.clone());
        }
    }
    if fields.scroll_offset {
        selected.insert(
            "scrollLeft".into(),
            Value::from(node.scroll_offset.unwrap_or_default().scroll_left),
        );
        selected.insert(
            "scrollTop".into(),
            Value::from(node.scroll_offset.unwrap_or_default().scroll_top),
        );
        selected.insert("scrollWidth".into(), Value::from(scroll_width));
        selected.insert("scrollHeight".into(), Value::from(scroll_height));
    }
    for property in &fields.properties {
        let value = match property.as_str() {
            "id" => node.attributes.get("id").cloned().unwrap_or_default(),
            "class" => node
                .attributes
                .get("class")
                .cloned()
                .unwrap_or_else(|| node.classes.join(" ")),
            _ => match node.attributes.get(property) {
                Some(value) => value.clone(),
                None => continue,
            },
        };
        selected.insert(property.clone(), Value::String(value));
    }
    for property in &fields.computed_style {
        let value = node
            .computed_style
            .get(property)
            .cloned()
            .or_else(|| node.computed_style.get(&camel_to_kebab(property)).cloned())
            .unwrap_or_default();
        selected.insert(property.clone(), Value::String(value));
    }
    if fields.context {
        selected.insert("context".into(), json!({"type": if node.tag.as_deref() == Some("canvas") { "canvas" } else { "unsupported-context" }, "nodeId": node.id}));
    }
    if fields.node {
        selected.insert(
            "node".into(),
            json!({"type": node.tag.as_deref().unwrap_or("unknown"), "id": node.id}),
        );
    }
    Value::Object(selected)
}

pub(super) fn camel_to_kebab(value: &str) -> String {
    value.chars().fold(String::new(), |mut out, ch| {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
        out
    })
}

pub(super) fn reset_selector_viewport_identity(value: Value) -> Value {
    match value {
        Value::Object(mut object) => {
            if object.contains_key("id") {
                object.insert("id".into(), json!(""));
            }
            if object.contains_key("dataset") {
                object.insert("dataset".into(), json!({}));
            }
            Value::Object(object)
        }
        Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(reset_selector_viewport_identity)
                .collect(),
        ),
        other => other,
    }
}

pub(super) fn parse_optional_u64(
    value: Option<&Value>,
    field: &str,
) -> Result<Option<u64>, BridgeError> {
    let Some(value) = value else { return Ok(None) };
    value
        .as_u64()
        .map(Some)
        .ok_or_else(|| BridgeError::invalid(format!("{field} must be an unsigned integer")))
}

pub(super) fn unix_now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
        .unwrap_or(u64::MAX)
}

/// `deadlineNs` is an absolute Unix-epoch timestamp in nanoseconds. Keeping
/// the comparison at the session boundary makes every host enforce the same
/// timeout semantics before an operation mutates AppService, View or
/// Renderer state. Values beyond `u64::MAX` are treated as a future deadline.
pub(super) fn deadline_expired(deadline_ns: u64) -> bool {
    let now_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
        .unwrap_or(u64::MAX);
    deadline_ns <= now_ns
}
