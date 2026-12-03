impl Default for ViewExecutionPolicy {
    fn default() -> Self {
        Self {
            batch_timeout_ms: 50,
        }
    }
}

impl ViewExecutionPolicy {
    pub(crate) fn validate(&self) -> Result<(), crate::SessionError> {
        if self.batch_timeout_ms == 0 || self.batch_timeout_ms > 86_400_000 {
            return Err(crate::SessionError::Config(
                "view_execution.batch_timeout_ms must be between 1 and 86400000 ms".into(),
            ));
        }
        Ok(())
    }
}

/// Owner-thread timings for the most recent View operations. Provider work is
/// measured as a whole and, when the provider instruments it, at actual native
/// transport boundaries. Compilation inside the VM remains explicitly unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewExecutionMetrics {
    pub preparation: ViewPreparationMetrics,
    pub frontier: ViewFrontierMetrics,
    pub scope_release: ViewScopeReleaseMetrics,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewPreparationMetrics {
    pub elapsed_ns: u64,
    /// Realm construction/bootstrap as a whole; lazy compile is not isolated.
    pub provider_initialization_ns: u64,
    pub validation_encoding_ns: u64,
    pub provider_ns: u64,
    pub provider_stages: Option<ViewEngineTimings>,
    pub cache_hit: bool,
    pub succeeded: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewFrontierMetrics {
    pub elapsed_ns: u64,
    pub document_validation_encoding_ns: u64,
    /// Includes deferred first-use realm construction and empty registry load.
    /// provider_stages begins at native batches and excludes realm construction.
    pub provider_ns: u64,
    pub provider_stages: Option<ViewEngineTimings>,
    pub receipt_validation_ns: u64,
    pub document_cache_hit: bool,
    pub registration_cache_hits: u64,
    pub document_registrations: u64,
    pub succeeded: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewScopeReleaseMetrics {
    pub elapsed_ns: u64,
    pub provider_ns: u64,
    pub provider_stages: Option<ViewEngineTimings>,
    pub succeeded: bool,
}

/// Immutable evidence for the first healthy-to-poisoned operation. The latest
/// metrics remain independently observable and may change after this snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ViewFirstFaultWitness {
    #[serde(serialize_with = "serialize_fault_decimal")]
    fault_sequence: u64,
    #[serde(serialize_with = "serialize_fault_decimal")]
    operation_sequence: u64,
    /// Relative to this ViewExecution instance, never a cross-process clock.
    #[serde(serialize_with = "serialize_fault_decimal")]
    monotonic_elapsed_ns: u64,
    #[serde(flatten)]
    operation: ViewFaultOperationMetrics,
    /// These are taken only from this operation's local provider timings.
    /// Missing observations stay null, including in non-instrumented builds.
    provider: ViewFaultProviderWitness,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "operation", content = "metrics", rename_all = "camelCase")]
enum ViewFaultOperationMetrics {
    Prepare(ViewPreparationMetrics),
    Render(ViewFrontierMetrics),
    Release(ViewScopeReleaseMetrics),
}

impl ViewFaultOperationMetrics {
    fn provider_stages(&self) -> Option<&ViewEngineTimings> {
        match self {
            Self::Prepare(metrics) => metrics.provider_stages.as_ref(),
            Self::Render(metrics) => metrics.provider_stages.as_ref(),
            Self::Release(metrics) => metrics.provider_stages.as_ref(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ViewFaultProviderWitness {
    last_batch: Option<container_core::view_probe::ViewBatchDiagnostics>,
    last_batch_breakdown: Option<container_core::view_probe::ViewBatchBreakdown>,
}

fn serialize_fault_decimal<S: serde::Serializer>(
    value: &u64,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_string())
}

fn collect_provider_timings(
    target: &mut Option<ViewEngineTimings>,
    source: Option<ViewEngineTimings>,
) {
    if let Some(source) = source {
        if let Some(target) = target {
            target.accumulate(&source);
        } else {
            *target = Some(source);
        }
    } else if let Some(target) = target {
        // Preserve legacy cumulative stages when the provider is unknown, but
        // do not attribute an earlier batch's absolute clocks to this call.
        target.last_batch = None;
        target.last_batch_breakdown = None;
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "../view_execution_timing_tests.rs"]
mod timing_collection_tests;

struct VerifiedProgram {
    manifest: ContainerManifestV1,
    // Holding a strong lease makes Arc::get_mut impossible on caller clones;
    // Arc::make_mut produces a new identity and must be verified again.
    resources: crate::RenderResources,
}

struct EncodedDocuments {
    templates: BTreeMap<String, WxmlAst>,
    programs: [Option<std::sync::Arc<ViewDocumentProgram>>; 2],
    document_ids: BTreeSet<String>,
}

struct RegisteredDocuments {
    program: std::sync::Arc<ViewDocumentProgram>,
    handle: ViewDocumentHandle,
}

#[cfg(test)]
type TestProviderFactory =
    Box<dyn FnMut(EngineKind, bool) -> Result<Box<dyn ViewEngine>, BridgeError>>;

pub(crate) struct ViewExecution {
    // Intentionally no Send/Sync bound. Both native realms stay on the Session
    // owner thread; only the budget's atomic cancellation crosses threads.
    engine: Option<Box<dyn ViewEngine>>,
    modern_engine: Option<Box<dyn ViewEngine>>,
    // A verified empty legacy program needs no VM until a document frontier.
    // Existing realms always receive program changes, including empty loads.
    pending_empty_legacy: bool,
    #[cfg(test)]
    provider_factory: Option<TestProviderFactory>,
    engine_kind: EngineKind,
    provider_available: bool,
    source_maps: crate::modern_source_map::ModernSourceMaps,
    module_digest: Option<String>,
    compiled_documents: BTreeMap<String, Vec<ViewCompiledExpression>>,
    scope_leases: BTreeSet<String>,
    poisoned: Option<ViewEngineError>,
    first_fault: Option<ViewFirstFaultWitness>,
    operation_sequence: u64,
    created_at: Instant,
    fault_authority_retired: bool,
    verified_program: Option<VerifiedProgram>,
    encoded_documents: Option<EncodedDocuments>,
    registered_documents: [Option<RegisteredDocuments>; 2],
    metrics: ViewExecutionMetrics,
}

impl std::fmt::Debug for ViewExecution {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ViewExecution")
            .field("available", &self.is_available())
            .field("module_digest", &self.module_digest)
            .field("scope_leases", &self.scope_leases)
            .field("poisoned", &self.poisoned)
            .finish_non_exhaustive()
    }
}

