//! Compile original guest text as independent TS inputs. A diagnostic for a
//! missing host global does not establish a language incompatibility.
use super::{vm, workloads, ExecMode, Result};
use std::collections::BTreeMap;

pub(super) fn report(name: &str, source: &str) -> Result<()> {
    match vm(ExecMode::Interpreter).compile(&format!("{name}.ts"), source) {
        Ok(_) => println!("nshs compile {name}: accepted (not executed)"),
        Err(nshs::Error::Compile { diagnostics, .. }) => {
            let errors = diagnostics
                .iter()
                .filter(|d| d.severity == nshs::Severity::Error);
            let mut counts = BTreeMap::new();
            let mut first = None;
            for error in errors {
                first.get_or_insert(error);
                *counts.entry(&error.code).or_insert(0usize) += 1;
            }
            let first = first.ok_or("compiler rejected input without an error")?;
            println!(
                "nshs compile {name}: rejected (errors={}); {}: {}; codes={counts:?}",
                counts.values().sum::<usize>(),
                first.code,
                first.message
            );
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

// Same generated facade and ordering as QuickJsEngine. Do not publish its
// private bootstrap as a new engine API just to scan a fixture.
const FACADE: &str = concat!(
    include_str!("../../../../crates/container-engine-quickjs/generated/guest/bootstrap/bootstrap_runtime.js"),
    "\n",
    include_str!("../../../../crates/container-engine-quickjs/generated/guest/bootstrap/bootstrap_observers.js"),
    "\n",
    include_str!("../../../../crates/container-engine-quickjs/generated/guest/bootstrap/bootstrap_components.js"),
);

// As with CommonJS, diagnose subsystems even when an earlier bootstrap
// failure prevents reaching them. These fragments share the facade scope.
macro_rules! fragment {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!(
                "../../../../crates/container-core/generated/guest/src/",
                $name,
                ".js"
            )),
        )
    };
}

pub(super) fn run() -> Result<()> {
    let facade = container_core::app_service_environment_bootstrap(FACADE);
    let worker = container_core::worker_webassembly_bootstrap();
    for (name, source) in [
        ("api-owner", container_core::API_OWNER_BOOTSTRAP),
        ("app-service", facade.as_str()),
        (
            "host-data-mirror",
            container_core::HOST_DATA_MIRROR_BOOTSTRAP,
        ),
        ("host-bridge", container_core::HOST_BRIDGE_BOOTSTRAP),
        (
            "component",
            include_str!("../../../apps/dataset-values-app/components/probe/index.js"),
        ),
        ("legacy-view", container_core::VIEW_SCRIPT_BOOTSTRAP),
        ("modern-view", container_core::MODERN_VIEW_SCRIPT_BOOTSTRAP),
        ("worker-wasm", worker.as_str()),
        fragment!("component-relations"),
        fragment!("turn-scheduler"),
        fragment!("selector-query"),
        fragment!("storage"),
        fragment!("canvas"),
        fragment!("webgl"),
        fragment!("webgl2"),
        fragment!("worker-api"),
        ("proxy", "new Proxy({x: 1}, {});"),
        ("prototype", "Object.setPrototypeOf({x: 1}, null);"),
    ] {
        report(name, source)?;
    }
    timer_iterator()?;
    rest_and_watch(ExecMode::Interpreter)?;
    #[cfg(feature = "jit")]
    rest_and_watch(ExecMode::Jit)?;
    Ok(())
}

// Compile success is insufficient: timer-tasks.js reads the iterator's
// prototype during installation, before the first callback can be scheduled.
fn timer_iterator() -> Result<()> {
    let source = r#"
        const timers = new Map<number, number>();
        const next = Object.getPrototypeOf(timers.values()).next;
        export function callable(): boolean { return typeof next === "function"; }
    "#;
    let js = source
        .replace("<number, number>", "")
        .replace("export ", "")
        .replace(": boolean", "");
    let runtime = rquickjs::Runtime::new()?;
    runtime.set_memory_limit(64 << 20);
    let baseline =
        rquickjs::Context::full(&runtime)?.with(|ctx| ctx.eval::<bool, _>(js + "\ncallable();"))?;
    assert!(baseline);
    println!("QuickJS: timer iterator prototype capture returned {baseline}");
    let probe = |mode| -> Result<()> {
        let mut config = workloads::config(mode);
        config.jit_lazy = false;
        config.jit_background = false;
        let mut guest = nshs::Vm::with_config(config);
        let module = guest.compile("iterator.ts", source)?;
        match guest.load_compiled(&module) {
            Ok(()) => {
                let callable = guest.get_func::<(), bool>("callable")?;
                assert_eq!(callable.call(&mut guest, ())?, baseline);
                println!("nshs {mode:?}: timer iterator prototype capture passed");
            }
            Err(nshs::Error::Runtime(error)) if !error.is_interrupt() => {
                println!("nshs {mode:?}: timer iterator compiled but FAILED at module initialization: {error}");
            }
            Err(e) => return Err(e.into()),
        }
        Ok(())
    };
    probe(ExecMode::Interpreter)?;
    #[cfg(feature = "jit")]
    probe(ExecMode::Jit)?;
    Ok(())
}

// Test the narrow replacement for `slice.call(arguments, 2)` separately
// from scheduling. This does not replace the container clock or task queue.
fn rest_and_watch(mode: ExecMode) -> Result<()> {
    let mut config = workloads::config(mode);
    config.interruptible = true;
    config.jit_lazy = false;
    config.jit_background = false;
    let mut guest = nshs::Vm::with_config(config);
    guest.load(
        "args.ts",
        r#"
        // Direct access is an option only inside a trusted typed module,
        // not a substitute for captured intrinsics in the shared JS realm.
        export function due(n: number): number {
            const timers = new Map<number, number>();
            timers.set(1, n);
            return Number(timers.values().next().value);
        }
        function capture(id: number, delay: number, ...args: number[]): number[] { return args; }
        export function check(n: number): number {
            const values = capture(99, 100, n, 7);
            return capture(99, 100).length + values[0] * 10 + values[1];
        }
        export function work(n: number): number {
            let sum = 0;
            for (let i = 0; i < n; i++) sum += i;
            return sum;
        }
    "#,
    )?;
    let due = guest.get_func::<(i32,), i32>("due")?;
    let check = guest.get_func::<(i32,), i32>("check")?;
    let work = guest.get_func::<(i32,), i32>("work")?;
    if mode == ExecMode::Jit {
        let (native, _) = guest.function_tiers();
        assert!(native.contains(&"check") && native.contains(&"work") && native.contains(&"due"));
    }
    assert_eq!(due.call(&mut guest, (42,))?, 42);
    assert_eq!(due.call(&mut guest, (7,))?, 7);
    assert_eq!(check.call(&mut guest, (4,))?, 47);
    guest.set_watch(|| Some("host stop".to_owned()));
    assert!(work
        .call(&mut guest, (10_000,))
        .is_err_and(|err| err.is_interrupt()));
    guest.set_watch(|| None);
    assert_eq!(work.call(&mut guest, (4,))?, 6);
    println!("nshs {mode:?}: direct Map iterator, typed rest arguments, watch interrupt and recovery passed");
    Ok(())
}

#[test]
fn typed_rest_excludes_timer_parameters_and_interrupted_vm_recovers() -> Result<()> {
    rest_and_watch(ExecMode::Interpreter)?;
    #[cfg(feature = "jit")]
    rest_and_watch(ExecMode::Jit)?;
    Ok(())
}
