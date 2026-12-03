    // Deliberately test-local: an old bootstrap is never selectable by a
    // production constructor or runtime option.
    fn legacy_from_bootstrap(script: &str) -> super::QuickJsViewEngine {
        use super::{NativeView, QuickJsConfig, QuickJsViewEngine, TurnState};
        let config = QuickJsConfig::default();
        let runtime = rquickjs::Runtime::new().unwrap();
        if let Some(limit) = config.memory_limit_bytes {
            runtime.set_memory_limit(limit);
        }
        if let Some(limit) = config.max_stack_bytes {
            runtime.set_max_stack_size(limit);
        }
        let turn = std::sync::Arc::new(std::sync::Mutex::new(TurnState::default()));
        let interrupt_turn = std::sync::Arc::clone(&turn);
        runtime.set_interrupt_handler(Some(Box::new(move || {
            interrupt_turn
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .check()
                .is_some()
        })));
        let context = rquickjs::Context::full(&runtime).unwrap();
        let native = NativeView {
            context,
            _runtime: runtime,
            turn,
        };
        native
            .context
            .with(|ctx| {
                ctx.eval::<(), _>(script)
                    .map_err(|error| native.native_error(&ctx, error))
            })
            .unwrap();
        QuickJsViewEngine {
            config,
            last_timings: None,
            documents: container_core::ViewDocumentRegistry::default(),
            native: Some(native),
            modern: false,
        }
    }
    include!("../../container-core/tests/support/view_perf.rs");
    view_native_benchmark!(
        "quickjs",
        super::QuickJsViewEngine::new_modern(super::QuickJsConfig::default()).unwrap(),
        super::QuickJsViewEngine::new(super::QuickJsConfig::default()).unwrap(),
        legacy_from_bootstrap
    );
