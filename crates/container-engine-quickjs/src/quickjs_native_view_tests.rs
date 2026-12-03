    use super::*;
    use container_core::{CallTarget, JsEngine, ViewValue};
    use std::{collections::BTreeMap, sync::atomic::Ordering, time::Duration};

    fn engine() -> QuickJsViewEngine {
        QuickJsViewEngine::new(QuickJsConfig::default()).expect("isolated native View")
    }

    mod render_contract {
        include!("../../container-core/tests/support/view_render.rs");
        view_render_contract_tests!(super::engine());
    }

    fn module(id: &str, source: &str, dependencies: &[&str]) -> ViewModuleSource {
        ViewModuleSource {
            compilation: None,
            id: id.into(),
            source: source.into(),
            dependencies: dependencies.iter().map(|id| (*id).into()).collect(),
        }
    }

    fn task(id: &str, scope: &str, expression: &str) -> ViewExpressionTask {
        ViewExpressionTask {
            task_id: id.into(),
            scope_id: scope.into(),
            document_id: "pages/index.wxml".into(),
            expression: expression.into(),
            data: serde_json::json!({}),
            bindings: BTreeMap::new(),
        }
    }

    fn bound_task(id: &str, scope: &str, expression: &str, target: &str) -> ViewExpressionTask {
        ViewExpressionTask {
            bindings: BTreeMap::from([("tools".into(), target.into())]),
            ..task(id, scope, expression)
        }
    }

    fn evaluate(engine: &mut QuickJsViewEngine, expression: &str) -> ViewValue {
        engine
            .evaluate_batch(
                &[task("result", "constant:page", expression)],
                &ViewExecutionBudget::default(),
            )
            .expect("View expression succeeds")
            .remove(0)
            .value
    }

    fn breakdown_fixture(view: &QuickJsViewEngine, source: &str) {
        view.native
            .as_ref()
            .unwrap()
            .context
            .with(|ctx| ctx.eval::<(), _>(source))
            .unwrap();
    }

    #[test]
    fn native_output_breakdown_counts_actual_unicode_bytes_and_preserves_aggregate() {
        let mut view = engine();
        breakdown_fixture(
            &view,
            "globalThis.__breakdownFixture=function(){return {ok:true,value:'中文'}}",
        );
        view.execute_batch(
            "__breakdownFixture",
            &ViewExecutionBudget::default(),
            || Ok("null".into()),
            |_| Ok(()),
        )
        .unwrap();
        let stages = view.last_timings().unwrap();
        if container_core::view_probe::VIEW_BATCH_DIAGNOSTICS_AVAILABLE {
            let detail = stages.last_batch_breakdown.unwrap();
            assert_eq!(detail.phases.output_bytes.as_deref(), Some("28"));
            assert!(detail.phases.json_stringify_api.unwrap().completed);
            assert!(detail.phases.utf8_copy_api.unwrap().completed);
            assert!(detail.phases.context_call.unwrap().completed);
            assert!(detail.phases.final_deadline_check.unwrap().completed);
            assert!(detail.phases.poison_drop.is_none());
        } else {
            assert!(stages.last_batch_breakdown.is_none());
        }
        assert!(view.native.is_some());
    }

    #[test]
    fn failed_stringify_records_attempt_without_inventing_bytes_or_utf8_work() {
        let mut view = engine();
        breakdown_fixture(&view, "globalThis.__breakdownFixture=function(){return {get value(){throw new Error('stringify fixture')}}}");
        let error = view
            .execute_batch(
                "__breakdownFixture",
                &ViewExecutionBudget::default(),
                || Ok("null".into()),
                |_| Ok(()),
            )
            .unwrap_err();
        assert_eq!(error.code, ViewEngineErrorCode::Execution);
        assert!(view.native.is_some());
        if container_core::view_probe::VIEW_BATCH_DIAGNOSTICS_AVAILABLE {
            let detail = view.last_timings().unwrap().last_batch_breakdown.unwrap();
            assert!(!detail.phases.json_stringify_api.unwrap().completed);
            assert!(detail.phases.utf8_copy_api.is_none());
            assert!(detail.phases.output_bytes.is_none());
            assert!(!detail.phases.context_call.unwrap().completed);
            assert!(detail.phases.final_deadline_check.is_some());
            assert!(detail.phases.poison_drop.is_none());
        }
    }

    #[test]
    fn cancellation_records_final_check_and_poison_cleanup_without_entering_vm() {
        let mut view = engine();
        let budget = ViewExecutionBudget::default();
        budget
            .cancellation
            .store(true, std::sync::atomic::Ordering::Release);
        let error = view
            .execute_batch(
                "__breakdownFixture",
                &budget,
                || Ok("null".into()),
                |_| Ok(()),
            )
            .unwrap_err();
        assert_eq!(error.code, ViewEngineErrorCode::Cancelled);
        assert!(view.native.is_none());
        if container_core::view_probe::VIEW_BATCH_DIAGNOSTICS_AVAILABLE {
            let detail = view.last_timings().unwrap().last_batch_breakdown.unwrap();
            assert!(detail.phases.final_deadline_check.unwrap().completed);
            assert!(detail.phases.poison_drop.unwrap().completed);
            assert!(detail.phases.context_call.is_none());
            assert!(detail.phases.output_bytes.is_none());
        }
    }

    #[test]
    fn modern_output_breakdown_never_claims_a_native_json_writer() {
        let mut view = QuickJsViewEngine::new_modern(QuickJsConfig::default()).unwrap();
        breakdown_fixture(
            &view,
            "globalThis.__breakdownFixture=function(){return '{\"ok\":true}'}",
        );
        view.execute_batch(
            "__breakdownFixture",
            &ViewExecutionBudget::default(),
            || Ok("null".into()),
            |_| Ok(()),
        )
        .unwrap();
        if container_core::view_probe::VIEW_BATCH_DIAGNOSTICS_AVAILABLE {
            let detail = view.last_timings().unwrap().last_batch_breakdown.unwrap();
            assert!(detail.modern);
            assert!(detail.phases.json_stringify_api.is_none());
            assert!(detail.phases.utf8_copy_api.unwrap().completed);
            assert_eq!(detail.phases.output_bytes.as_deref(), Some("11"));
        }
    }

    #[test]
    fn view_has_no_appservice_globals_or_host_bindings() {
        let mut view = engine();
        view.load_modules(
            &[module(
                "wxs:globals.wxs",
                "exports.inspect=function(){return [typeof wx,typeof App,typeof Page,typeof Component,typeof getApp,typeof getCurrentPages,typeof setTimeout,typeof setInterval,typeof __container_storage]}",
                &[],
            )],
            &ViewExecutionBudget::default(),
        )
        .unwrap();
        let result = view
            .evaluate_batch(
                &[bound_task(
                    "globals",
                    "page:1",
                    "tools.inspect()",
                    "wxs:globals.wxs",
                )],
                &ViewExecutionBudget::default(),
            )
            .unwrap();
        assert_eq!(
            result[0].value,
            ViewValue::Array(vec![ViewValue::String("undefined".into()); 9])
        );
    }

    #[test]
    fn modules_require_declared_dependencies_and_cache_per_scope() {
        let mut view = engine();
        view.load_modules(
            &[
                module(
                    "wxs:a.wxs",
                    "exports.before=7;var b=require('./b.wxs');var n=0;module.exports={next:function(){return ++n+b.value},cycle:b.cycle}",
                    &["wxs:b.wxs"],
                ),
                module(
                    "wxs:b.wxs",
                    "exports.value=10;exports.cycle=require('./a.wxs').before",
                    &["wxs:a.wxs"],
                ),
            ],
            &ViewExecutionBudget::default(),
        )
        .unwrap();
        let results = view
            .evaluate_batch(
                &[
                    bound_task("first", "page:1", "tools.next()", "wxs:a.wxs"),
                    bound_task("second", "page:1", "tools.next()", "wxs:a.wxs"),
                    bound_task("cycle", "page:1", "tools.cycle", "wxs:a.wxs"),
                    bound_task("isolated", "page:2", "tools.next()", "wxs:a.wxs"),
                ],
                &ViewExecutionBudget::default(),
            )
            .unwrap();
        assert_eq!(results[0].value, ViewValue::Number(11.0));
        assert_eq!(results[1].value, ViewValue::Number(12.0));
        assert_eq!(results[2].value, ViewValue::Number(7.0));
        assert_eq!(results[3].value, ViewValue::Number(11.0));
    }

    #[test]
    fn data_arguments_are_cloned_and_special_values_are_tagged() {
        let mut view = engine();
        view.load_modules(
            &[module(
                "wxs:values.wxs",
                "exports.change=function(value){value.x=99;return value.x};exports.values=function(){return [undefined,NaN,Infinity,-Infinity,-0,null]}",
                &[],
            )],
            &ViewExecutionBudget::default(),
        )
        .unwrap();
        let mut mutation = bound_task(
            "clone",
            "page:1",
            "[tools.change(item),item.x]",
            "wxs:values.wxs",
        );
        mutation.data = serde_json::json!({"item":{"x":1}});
        let result = view
            .evaluate_batch(
                &[
                    mutation.clone(),
                    bound_task("values", "page:1", "tools.values()", "wxs:values.wxs"),
                ],
                &ViewExecutionBudget::default(),
            )
            .unwrap();
        assert_eq!(mutation.data["item"]["x"], 1);
        assert_eq!(
            result[0].value,
            ViewValue::Array(vec![ViewValue::Number(99.0), ViewValue::Number(1.0)])
        );
        assert_eq!(
            result[1].value,
            ViewValue::Array(vec![
                ViewValue::Undefined,
                ViewValue::NaN,
                ViewValue::PositiveInfinity,
                ViewValue::NegativeInfinity,
                ViewValue::NegativeZero,
                ViewValue::Null,
            ])
        );
    }

    #[test]
    fn ordinary_exceptions_preserve_stack_without_poisoning_realm() {
        let mut view = engine();
        view.load_modules(
            &[module(
                "wxs:error.wxs",
                "exports.run=function(){throw new Error('view boom')}",
                &[],
            )],
            &ViewExecutionBudget::default(),
        )
        .unwrap();
        let error = view
            .evaluate_batch(
                &[bound_task(
                    "error",
                    "page:1",
                    "tools.run()",
                    "wxs:error.wxs",
                )],
                &ViewExecutionBudget::default(),
            )
            .unwrap_err();
        assert_eq!(error.code, ViewEngineErrorCode::Execution);
        assert!(error.message.contains("view boom"));
        assert!(error.stack.is_some());
        assert_eq!(evaluate(&mut view, "2+2"), ViewValue::Number(4.0));
    }

    #[test]
    fn module_initialization_timeout_requires_a_fresh_realm() {
        let mut view = engine();
        view.load_modules(
            &[module("wxs:loop.wxs", "while(true){}", &[])],
            &ViewExecutionBudget::default(),
        )
        .expect("load compiles factories without initializing them");
        let error = view
            .evaluate_batch(
                &[bound_task("loop", "page:1", "tools.value", "wxs:loop.wxs")],
                &ViewExecutionBudget::new(Duration::from_millis(10)),
            )
            .unwrap_err();
        assert_eq!(error.code, ViewEngineErrorCode::Timeout);
        assert_eq!(
            view.load_modules(&[], &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            ViewEngineErrorCode::RequiresReset
        );
        view.reset().unwrap();
        assert_eq!(evaluate(&mut view, "6*7"), ViewValue::Number(42.0));
    }

    #[test]
    fn cancellation_interrupts_running_function_and_poisons_only_view() {
        let mut app = crate::QuickJsEngine::default();
        let app_module = JsEngine::load_module(&mut app, b"exports.run=function(){return 42}")
            .expect("AppService module");
        let mut view = engine();
        view.load_modules(
            &[module(
                "wxs:loop.wxs",
                "exports.run=function(){while(true){}}",
                &[],
            )],
            &ViewExecutionBudget::default(),
        )
        .unwrap();
        let budget = ViewExecutionBudget::new(Duration::from_secs(5));
        let cancellation = std::sync::Arc::clone(&budget.cancellation);
        let cancel = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            cancellation.store(true, Ordering::Release);
        });
        let result = view.evaluate_batch(
            &[bound_task(
                "cancel",
                "page:1",
                "tools.run()",
                "wxs:loop.wxs",
            )],
            &budget,
        );
        cancel.join().unwrap();
        assert_eq!(result.unwrap_err().code, ViewEngineErrorCode::Cancelled);
        assert_eq!(
            view.evaluate_batch(&[], &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            ViewEngineErrorCode::RequiresReset
        );
        let result = JsEngine::call(
            &mut app,
            CallTarget::Module {
                id: app_module,
                export: "run".into(),
            },
            vec![],
        )
        .unwrap();
        assert_eq!(result, vec![serde_json::json!(42)]);
    }

    #[test]
    fn pre_cancelled_and_zero_budget_discard_the_realm() {
        let mut view = engine();
        let budget = ViewExecutionBudget::default();
        budget.cancellation.store(true, Ordering::Release);
        assert_eq!(
            view.load_modules(&[], &budget).unwrap_err().code,
            ViewEngineErrorCode::Cancelled
        );
        view.reset().unwrap();
        assert_eq!(
            view.load_modules(&[], &ViewExecutionBudget::new(Duration::ZERO))
                .unwrap_err()
                .code,
            ViewEngineErrorCode::Timeout
        );
        assert!(view.native.is_none());
    }

    #[test]
    fn error_getters_and_result_getters_are_covered_by_the_same_budget() {
        for source in [
            "exports.run=function(){throw {get message(){while(true){}}}}",
            "exports.run=function(){return {get value(){while(true){}}}}",
        ] {
            let mut view = engine();
            view.load_modules(
                &[module("wxs:getter.wxs", source, &[])],
                &ViewExecutionBudget::default(),
            )
            .unwrap();
            assert_eq!(
                view.evaluate_batch(
                    &[bound_task(
                        "getter",
                        "page:1",
                        "tools.run()",
                        "wxs:getter.wxs"
                    )],
                    &ViewExecutionBudget::new(Duration::from_millis(10)),
                )
                .unwrap_err()
                .code,
                ViewEngineErrorCode::Timeout
            );
            assert!(view.native.is_none());
        }
    }

    #[test]
    fn microtasks_are_never_drained_and_async_results_are_rejected() {
        let mut view = engine();
        view.load_modules(
            &[module(
                "wxs:async.wxs",
                "var ran=false;Promise.resolve().then(function(){ran=true});exports.read=function(){return ran};exports.promise=function(){return Promise.resolve(1)}",
                &[],
            )],
            &ViewExecutionBudget::default(),
        )
        .unwrap();
        for id in ["first", "second"] {
            let result = view
                .evaluate_batch(
                    &[bound_task(id, "page:1", "tools.read()", "wxs:async.wxs")],
                    &ViewExecutionBudget::default(),
                )
                .unwrap();
            assert_eq!(result[0].value, ViewValue::Bool(false));
        }
        assert_eq!(
            view.evaluate_batch(
                &[bound_task(
                    "promise",
                    "page:1",
                    "tools.promise()",
                    "wxs:async.wxs"
                )],
                &ViewExecutionBudget::default(),
            )
            .unwrap_err()
            .code,
            ViewEngineErrorCode::UnsupportedValue
        );
        view.dispose();
        assert_eq!(
            view.load_modules(&[], &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            ViewEngineErrorCode::RequiresReset
        );
        view.reset().unwrap();
        assert_eq!(
            evaluate(&mut view, "typeof wx"),
            ViewValue::String("undefined".into())
        );
    }

    #[test]
    fn module_replacements_and_reset_clear_cached_exports() {
        let mut view = engine();
        let modules = [module(
            "wxs:counter.wxs",
            "var n=0;exports.next=function(){return ++n}",
            &[],
        )];
        view.load_modules(&modules, &ViewExecutionBudget::default())
            .unwrap();
        let call = [bound_task(
            "next",
            "page:1",
            "tools.next()",
            "wxs:counter.wxs",
        )];
        for value in [1.0, 2.0] {
            assert_eq!(
                view.evaluate_batch(&call, &ViewExecutionBudget::default())
                    .unwrap()[0]
                    .value,
                ViewValue::Number(value)
            );
        }
        view.load_modules(&modules, &ViewExecutionBudget::default())
            .unwrap();
        assert_eq!(
            view.evaluate_batch(&call, &ViewExecutionBudget::default())
                .unwrap()[0]
                .value,
            ViewValue::Number(1.0)
        );
        view.reset().unwrap();
        assert_eq!(
            view.evaluate_batch(&call, &ViewExecutionBudget::default())
                .unwrap_err()
                .code,
            ViewEngineErrorCode::InvalidBatch
        );
    }
