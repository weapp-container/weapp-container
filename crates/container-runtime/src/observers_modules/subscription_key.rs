type SubscriptionKey = (String, String);
type GeometryIndex = HashMap<*const RenderNode, usize>;

#[derive(Default)]
pub(super) struct ObserverRegistry {
    subscriptions: BTreeMap<SubscriptionKey, Subscription>,
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    media_revision: Option<u64>,
    #[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
    intersection_revision: Option<u64>,
    #[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
    media_test_failure: Option<MediaTestBoundary>,
    #[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
    intersection_test_reject_failure: bool,
}

#[cfg(all(test, any(feature = "quickjs-native", feature = "v8-native")))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaTestBoundary {
    Capture,
    Dispatch,
}

struct Subscription {
    api: String,
    page: Option<PageId>,
    scope: Option<String>,
    kind: Observation,
    media_identity: Option<(String, String)>,
    intersection_identity: Option<(String, String, Option<String>)>,
    state: ObservationState,
}

enum Observation {
    Intersection(Intersection),
    Media(MediaQuery),
}

#[derive(Default)]
struct ObservationState {
    ratios: BTreeMap<String, f64>,
    matches: Option<bool>,
}

#[derive(PartialEq)]
struct Intersection {
    selector: String,
    roots: Vec<RelativeRoot>,
    thresholds: Vec<f64>,
    initial_ratio: f64,
    all: bool,
    native: bool,
}

#[derive(PartialEq)]
struct RelativeRoot {
    selector: Option<String>,
    margins: [f64; 4], // top, right, bottom, left
}

#[derive(Default)]
struct ResolvedRoots<Id = usize> {
    relative: Geometry,
    native_root: Option<Id>,
    available: bool,
}

#[derive(PartialEq)]
struct MediaQuery {
    dimensions: [Option<f64>; 6],
    landscape: Option<bool>,
}

struct Measurements {
    notifications: Vec<Value>,
    states: Vec<(SubscriptionKey, ObservationState)>,
    media_notifications: Vec<Value>,
    media_states: Vec<(SubscriptionKey, ObservationState)>,
    intersection_notifications: Vec<Value>,
    intersection_states: Vec<(SubscriptionKey, ObservationState)>,
    errors: Vec<BridgeError>,
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MediaDesiredState {
    revision: String,
    #[serde(default)]
    unchanged: bool,
    subscriptions: Option<Vec<MediaDesiredSubscription>>,
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MediaDesiredSubscription {
    observer_id: String,
    subscription_id: String,
    page_id: String,
    scope_id: Option<String>,
    owner_token: String,
    page_token: String,
    descriptor: Map<String, Value>,
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IntersectionDesiredState {
    revision: String,
    #[serde(default)]
    unchanged: bool,
    subscriptions: Option<Vec<IntersectionDesiredSubscription>>,
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IntersectionDesiredSubscription {
    observer_id: String,
    subscription_id: String,
    page_id: String,
    scope_id: Option<String>,
    owner_scope_id: Option<String>,
    owner_token: String,
    page_token: String,
    selector: String,
    options: Map<String, Value>,
}

#[cfg(any(feature = "quickjs-native", feature = "v8-native"))]
fn media_sequence(value: &str, zero: bool) -> Result<u64, BridgeError> {
    value
        .parse::<u64>()
        .ok()
        .filter(|parsed| (zero || *parsed > 0) && parsed.to_string() == value)
        .ok_or_else(|| BridgeError::invalid("invalid native media sequence"))
}

impl ObserverRegistry {
    pub(super) fn release_page(&mut self, page: PageId) {
        self.subscriptions
            .retain(|_, subscription| subscription.page != Some(page));
    }

    pub(super) fn release_scopes(&mut self, scopes: &[String]) {
        self.subscriptions.retain(|_, subscription| {
            !subscription
                .scope
                .as_ref()
                .is_some_and(|scope| scopes.contains(scope))
                && !subscription
                    .intersection_identity
                    .as_ref()
                    .and_then(|(_, _, scope)| scope.as_ref())
                    .is_some_and(|scope| scopes.contains(scope))
        });
    }

    fn measure(
        &self,
        frame: Option<&RenderFrame>,
        browser: Option<&BrowserObservation<'_>>,
        page: Option<PageId>,
        viewport: (f64, f64),
        now_ns: u64,
    ) -> Measurements {
        let geometries = frame.map(RenderFrame::node_geometries).unwrap_or_default();
        // Pointer identity only indexes this borrowed frame. Build it once,
        // rather than scanning every node for each observeAll target/root.
        let indexes: GeometryIndex = geometries
            .iter()
            .enumerate()
            .map(|(index, geometry)| (geometry.node as *const RenderNode, index))
            .collect();
        let mut result = Measurements {
            notifications: Vec::new(),
            states: Vec::new(),
            media_notifications: Vec::new(),
            media_states: Vec::new(),
            intersection_notifications: Vec::new(),
            intersection_states: Vec::new(),
            errors: Vec::new(),
        };
        for (key, subscription) in &self.subscriptions {
            let mut next = ObservationState::default();
            match (&subscription.kind, browser) {
                (Observation::Media(query), _) => {
                    if viewport.0 == 0.0 || viewport.1 == 0.0 {
                        continue;
                    }
                    let matches = query.matches(viewport);
                    if subscription.state.matches != Some(matches) {
                        let mut value = notification(key, json!({"matches":matches}));
                        if let Some((owner, page)) = &subscription.media_identity {
                            value["ownerToken"] = json!(owner);
                            value["pageToken"] = json!(page);
                            result.media_notifications.push(value);
                        } else {
                            result.notifications.push(value);
                        }
                    }
                    next.matches = Some(matches);
                }
                (Observation::Intersection(_), _)
                    if subscription.page.is_some() && subscription.page != page =>
                {
                    continue;
                }
                (Observation::Intersection(options), Some(browser)) => {
                    if !browser.owns(subscription) {
                        continue;
                    }
                    let notifications = result.intersections(subscription);
                    let start = notifications.len();
                    match browser.measure(options, subscription, now_ns, |value| {
                        notifications.push(subscription.intersection_notification(key, value));
                    }) {
                        Ok(state) => next = state,
                        Err(error) => {
                            notifications.truncate(start);
                            result.errors.push(error);
                            continue;
                        }
                    }
                }
                (Observation::Intersection(options), None) => {
                    let Some(frame) = frame else {
                        continue;
                    };
                    let targets = match frame.query_scoped(
                        &options.selector,
                        options.all,
                        subscription.scope.as_deref(),
                    ) {
                        Ok(targets) => targets,
                        Err(error) => {
                            result.errors.push(BridgeError::invalid(error.to_string()));
                            continue;
                        }
                    };
                    // Relative selectors have one meaning for the entire
                    // subscription and frame; resolving them for each target
                    // makes observeAll quadratic even with one simple root.
                    let roots = match options.resolve_roots(
                        frame,
                        &geometries,
                        &indexes,
                        subscription.scope.as_deref(),
                    ) {
                        Ok(roots) => roots,
                        Err(error) => {
                            result.errors.push(error);
                            continue;
                        }
                    };
                    let notifications = result.intersections(subscription);
                    let start = notifications.len();
                    let mut failure = None;
                    for target in targets {
                        let index = *indexes
                            .get(&(target as *const RenderNode))
                            .expect("queried frame node has geometry");
                        match options.measure(&geometries, index, &roots, now_ns) {
                            Ok((ratio, value)) => {
                                // event_identity is the committed occurrence address;
                                // public ids can repeat within and between components.
                                let identity = target
                                    .event_identity
                                    .clone()
                                    .unwrap_or_else(|| format!("node:{index}:{}", target.id));
                                if options.crossed(subscription.state.ratios.get(&identity), ratio) {
                                    notifications
                                        .push(subscription.intersection_notification(key, value));
                                }
                                next.ratios.insert(identity, ratio);
                            }
                            Err(error) => {
                                failure = Some(error);
                                break;
                            }
                        }
                    }
                    if let Some(error) = failure {
                        // A rejected observation must not advance threshold state.
                        notifications.truncate(start);
                        result.errors.push(error);
                        continue;
                    }
                }
            }
            if subscription.media_identity.is_some() {
                result.media_states.push((key.clone(), next));
            } else if subscription.intersection_identity.is_some() {
                result.intersection_states.push((key.clone(), next));
            } else {
                result.states.push((key.clone(), next));
            }
        }
        result
    }
}

impl Measurements {
    fn intersections(&mut self, subscription: &Subscription) -> &mut Vec<Value> {
        if subscription.intersection_identity.is_some() {
            &mut self.intersection_notifications
        } else {
            &mut self.notifications
        }
    }
}

impl Subscription {
    fn intersection_notification(&self, key: &SubscriptionKey, value: Value) -> Value {
        let mut entry = notification(key, value);
        if let Some((owner, page, _)) = &self.intersection_identity {
            entry["ownerToken"] = json!(owner);
            entry["pageToken"] = json!(page);
        }
        entry
    }
}

fn notification(key: &SubscriptionKey, value: Value) -> Value {
    json!({"observerId":key.0,"subscriptionId":key.1,"value":value})
}

