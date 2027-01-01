//! Local experiment on fixed, trusted fixtures. No external JS or native images.
//! Run `cargo run --locked --release --manifest-path examples/hosts/nshs-probe/Cargo.toml`
//! and add `--features jit` on a desktop that permits native code generation.
//! Add `-- --migration` for the bootstrap survey and boundary benchmarks (Node 24).
//! A compiler rejection is a compatibility finding, not a successful migration.
mod bench;
mod board_cost;
mod boundary_cost;
mod compute;
mod game;
mod migration;
mod workloads;

use container_core::{CallTarget, EngineExecutionBudget, JsEngine, ModuleId};
use container_engine_quickjs::{QuickJsConfig, QuickJsEngine};
use nshs::{ExecMode, Vm};
use serde_json::{json, Value};
use std::time::Duration;

type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;
const APP: &str = include_str!("../../../apps/dataset-values-app/app.js");
const PAGE: &str = include_str!("../../../apps/dataset-values-app/pages/index/index.js");
const SHARED: &str = include_str!("../../../apps/modern-view-app/view/shared.ts");

fn vm(mode: ExecMode) -> Vm {
    Vm::with_config(workloads::config(mode))
}

// Compile the exact bytes independently, even after a preceding stage fails.
// Missing host declarations alone are not evidence of missing language features.
fn compatibility() -> Result<()> {
    for (name, source) in [
        ("timers", container_core::TIMER_TASKS_BOOTSTRAP),
        ("commonjs", container_core::COMMONJS_MODULE_BOOTSTRAP),
        ("app", APP),
        ("page", PAGE),
        (
            "tap-counter",
            include_str!("../../../apps/tap-counter-game/game.js"),
        ),
        ("untyped", "function record(owner, event) { return owner; }"),
        ("dynamic-function", "new Function('return 42')();"),
        ("reflect", "Reflect.get({x: 1}, 'x');"),
    ] {
        migration::report(name, source)?;
    }
    Ok(())
}

fn check_vm(mode: ExecMode) -> Result<()> {
    let mut guest = vm(mode);
    guest.load("shared.ts", SHARED)?;
    let next = guest.get_func::<(), i32>("next")?;
    let current = guest.get_func::<(), i32>("current")?;
    assert_eq!(current.call(&mut guest, ())?, 0);
    assert_eq!(next.call(&mut guest, ())?, 1);
    assert_eq!(next.call(&mut guest, ())?, 2);
    assert_eq!(current.call(&mut guest, ())?, 2);
    let mut bounded = vm(mode);
    bounded.load(
        "jobs.ts",
        r#"
        let value = 0;
        Promise.resolve(41).then((n: number): void => { value = n + 1; });
        export function read(): number { return value; }
        export function spin(n: number): number { let i = 0; while (i < n) i++; return i; }
        "#,
    )?;
    let read = bounded.get_func::<(), i32>("read")?;
    assert_eq!(read.call(&mut bounded, ())?, 0);
    bounded.run_microtasks()?;
    assert_eq!(read.call(&mut bounded, ())?, 42);
    let spin = bounded.get_func::<(i32,), i32>("spin")?;
    bounded.set_fuel(100);
    assert!(spin
        .call(&mut bounded, (100_000,))
        .is_err_and(|e| e.is_interrupt()));
    println!("nshs {mode:?}: shared.ts state, Promise checkpoint and fuel exhaustion passed");
    Ok(())
}

/// Keep the real AppService as owner of page identity, lifecycle and effects.
struct Page {
    engine: QuickJsEngine,
    bridge: ModuleId,
}

impl Page {
    fn new(bridge: &str) -> Result<Self> {
        let mut engine = QuickJsEngine::try_new_with_budget(
            QuickJsConfig::default(),
            EngineExecutionBudget {
                timeout: Some(Duration::from_secs(2)),
                cancellation: None,
            },
        )?;
        engine.load_module(APP.as_bytes())?;
        engine.load_module(PAGE.as_bytes())?;
        let bridge = engine.load_module(bridge.as_bytes())?;
        let mut page = Self { engine, bridge };
        page.global(
            "__container_set_current_pages",
            vec![
                json!([0]),
                json!([{"index":0,"instanceId":1,"route":"pages/index/index"}]),
            ],
        )?;
        page.global(
            "__container_invoke_page",
            vec![json!(0), json!("onLoad"), json!([{}])],
        )?;
        page.global(
            "__container_invoke_page",
            vec![
                json!(0),
                json!("onCaptureStart"),
                json!([{
                    "type":"touchstart", "target":{"id":"tile","dataset":{"index":7}},
                    "currentTarget":{"id":"grid","dataset":{}}, "mark":{}
                }]),
            ],
        )?;
        let batch = page.drain()?;
        assert_eq!(batch["errors"], json!([]));
        let patches = batch["events"]
            .as_array()
            .ok_or("missing events")?
            .iter()
            .find(|event| event["type"] == "data.patch.batch")
            .ok_or("missing setData")?;
        assert_eq!(patches["pageId"], 1);
        assert!(patches["patches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["path"] == "phase" && p["value"] == "changed"));
        let state = page.call("inspect", vec![])?;
        assert_eq!(
            state,
            vec![json!({"trace":["load"], "index":7, "nested":"after"})]
        );
        assert_eq!(page.call("schedule", vec![])?, [json!(0)]);
        assert_eq!(page.call("read", vec![])?, [json!(42)]);
        Ok(page)
    }

    fn global(&mut self, name: &str, args: Vec<Value>) -> Result<()> {
        self.engine
            .call(CallTarget::Global { name: name.into() }, args)?;
        self.engine.drain_microtasks()?;
        Ok(())
    }

    fn call(&mut self, export: &str, args: Vec<Value>) -> Result<Vec<Value>> {
        let output = self.engine.call(
            CallTarget::Module {
                id: self.bridge,
                export: export.into(),
            },
            args,
        )?;
        self.engine.drain_microtasks()?;
        Ok(output)
    }

    fn drain(&mut self) -> Result<Value> {
        let [batch]: [Value; 1] = self
            .engine
            .drain_host_events()
            .map_err(|e| format!("effect drain: {e:?}"))?
            .try_into()
            .map_err(|_| "expected a single effect batch")?;
        Ok(batch)
    }
}

fn check_guests(page: &mut Page) -> Result<()> {
    check_vm(ExecMode::Interpreter)?;
    #[cfg(feature = "jit")]
    check_vm(ExecMode::Jit)?;
    let game = compute::Images::game()?;
    for &mode in compute::MODES {
        bench::check_board(page, mode, &game.get(mode).module)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None, None) => {}
        (Some("--migration"), None) => {
            compatibility()?;
            migration::run()?;
            boundary_cost::run()?;
            return board_cost::run();
        }
        _ => return Err("usage: weapp-nshs-probe [--migration]".into()),
    }
    let mut page = Page::new(&bench::page_module())?;
    println!("QuickJS: dataset-values-app lifecycle, event, setData and Promise checkpoint passed");
    compatibility()?;
    check_guests(&mut page)?;
    bench::run()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Both original bootstraps capture Reflect.apply before invoking it.
    // Check the receiver and arguments independently of the remaining JS gaps.
    #[test]
    fn captured_reflect_apply_preserves_receiver_and_arguments() -> Result<()> {
        let mut guest = vm(ExecMode::Interpreter);
        guest.load("callback.ts", boundary_cost::APPLY)?;
        let invoke = guest.get_func::<(i32, i32), i32>("applyOnce")?;
        assert_eq!(invoke.call(&mut guest, (40, 2))?, 42);
        assert_eq!(invoke.call(&mut guest, (3, -7))?, -4);
        Ok(())
    }

    #[test]
    fn malformed_result_cannot_publish_a_partial_patch() -> Result<()> {
        let mut page = Page::new(&bench::page_module())?;
        let error = page
            .call("publishItems", vec![json!("{\"labels\":[")])
            .unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<container_core::EngineError>()
                .map(|e| e.code),
            Some(container_core::EngineErrorCode::Call)
        );
        let batch = page.drain()?;
        assert_eq!(batch["events"], json!([]));
        assert!(!batch["errors"].as_array().unwrap().is_empty());
        Ok(())
    }

    #[test]
    fn compiled_guests_isolate_state_and_reject_foreign_function_handles() -> Result<()> {
        let mut first = vm(ExecMode::Interpreter);
        let bytes = first.compile("shared.ts", SHARED)?.to_bytes()?;
        let compiled = nshs::CompiledModule::from_bytes(&bytes)?;
        first.load_compiled(&compiled)?;
        let mut second = vm(ExecMode::Interpreter);
        second.load_compiled(&compiled)?;
        let next = first.get_func::<(), i32>("next")?;
        assert_eq!(next.call(&mut first, ())?, 1);
        assert!(matches!(
            next.call(&mut second, ()),
            Err(nshs::Error::State(_))
        ));
        assert_eq!(
            second
                .get_func::<(), i32>("current")?
                .call(&mut second, ())?,
            0
        );
        Ok(())
    }

    #[test]
    fn checked_guests_publish_real_game_moves_after_job_and_limit_checks() -> Result<()> {
        check_guests(&mut Page::new(&bench::page_module())?)
    }
}
