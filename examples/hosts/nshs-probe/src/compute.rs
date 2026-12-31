use super::{workloads, Result};
use nshs::{CompiledModule, ExecMode, TypedFunc, Vm};
use std::time::Instant;
#[cfg(feature = "jit")]
use std::{sync::mpsc, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Interpreter,
    #[cfg(feature = "jit")]
    Lazy,
    #[cfg(feature = "jit")]
    Aot,
}

pub(super) const MODES: &[Mode] = &[
    Mode::Interpreter,
    #[cfg(feature = "jit")]
    Mode::Lazy,
    #[cfg(feature = "jit")]
    Mode::Aot,
];

// Make promotion depend on calls, not loop length. In AOT mode no workload
// reaches either dynamic threshold: a native first call must use the image.
const HOT_CALLS: u32 = 3;

impl Mode {
    pub(super) fn guest(self) -> Vm {
        let mut config = workloads::config(ExecMode::Interpreter);
        config.jit_loop_rounds = u32::MAX;
        match self {
            Self::Interpreter => (),
            #[cfg(feature = "jit")]
            Self::Lazy => {
                config.exec_mode = ExecMode::Jit;
                config.jit_tier_calls = HOT_CALLS;
            }
            #[cfg(feature = "jit")]
            Self::Aot => {
                config.exec_mode = ExecMode::Jit;
                config.jit_tier_calls = u32::MAX;
                config.jit_ready_calls = 0;
                config.jit_background = false;
            }
        }
        Vm::with_config(config)
    }

    pub(super) fn prebuilt(self) -> bool {
        #[cfg(feature = "jit")]
        return self == Self::Aot;
        #[cfg(not(feature = "jit"))]
        false
    }

    pub(super) fn check_first(self, vm: &Vm, name: &str) {
        let (native, interpreted) = vm.function_tiers();
        let tier = if self.prebuilt() { native } else { interpreted };
        assert!(
            tier.contains(&name),
            "{name}: wrong first tier for {self:?}"
        );
    }
}

// nshs does not verify native code. Only decode the images emitted into this
// build's OUT_DIR, never a path or a blob supplied by a mini-program.
pub(super) struct Image {
    pub bytes: &'static [u8],
    pub module: CompiledModule,
}

impl Image {
    fn decode(bytes: &'static [u8]) -> Result<Self> {
        Ok(Self {
            bytes,
            module: CompiledModule::from_bytes(bytes)?,
        })
    }
}

pub(super) struct Images {
    portable: Image,
    #[cfg(feature = "jit")]
    native: Image,
}

impl Images {
    pub(super) fn game() -> Result<Self> {
        Ok(Self {
            portable: Image::decode(include_bytes!(concat!(env!("OUT_DIR"), "/play.nshsc")))?,
            #[cfg(feature = "jit")]
            native: Image::decode(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/play-native.nshsc"
            )))?,
        })
    }

    pub(super) fn kernel() -> Result<Self> {
        Ok(Self {
            portable: Image::decode(include_bytes!(concat!(env!("OUT_DIR"), "/kernel.nshsc")))?,
            #[cfg(feature = "jit")]
            native: Image::decode(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/kernel-native.nshsc"
            )))?,
        })
    }

    pub(super) fn get(&self, mode: Mode) -> &Image {
        match mode {
            Mode::Interpreter => &self.portable,
            #[cfg(feature = "jit")]
            Mode::Lazy => &self.portable,
            #[cfg(feature = "jit")]
            Mode::Aot => &self.native,
        }
    }
}

// Only pure, fixed kernels live across page lifetimes. No page, promise or JS
// value is retained; typed handles never leave the VM which created them.
pub(super) struct Compute {
    guest: Vm,
    project: TypedFunc<(f64, f64), f64>,
    items: TypedFunc<(f64,), String>,
}

impl Compute {
    pub(super) fn bind(guest: Vm) -> Result<Self> {
        Ok(Self {
            project: guest.get_func("project")?,
            items: guest.get_func("items")?,
            guest,
        })
    }

    pub(super) fn load(mut guest: Vm, module: &CompiledModule) -> Result<Self> {
        guest.load_compiled(module)?;
        Self::bind(guest)
    }

    pub(super) fn project(&mut self, count: u32, tick: u32) -> Result<f64> {
        self.guest.set_fuel(workloads::FUEL);
        Ok(self
            .project
            .call(&mut self.guest, (count.into(), tick.into()))?)
    }

    pub(super) fn items(&mut self, tick: u32) -> Result<String> {
        self.guest.set_fuel(workloads::FUEL);
        Ok(self.items.call(&mut self.guest, (tick.into(),))?)
    }

    // Benchmark barrier only. Ordinary requests never wait for compilation.
    // Require both the worker notification and the installed native entries.
    pub(super) fn resident(mode: Mode, module: &CompiledModule) -> Result<Self> {
        let mut guest = mode.guest();
        #[cfg(feature = "jit")]
        let ready = (mode == Mode::Lazy).then(|| {
            let (done, ready) = mpsc::sync_channel(1);
            guest.on_compiled(move || {
                let _ = done.try_send(());
            });
            ready
        });
        guest.load_compiled(module)?;
        let mut service = Self::bind(guest)?;
        let start = Instant::now();
        for tick in 0..=HOT_CALLS {
            service.check_result(tick)?;
            if tick == 0 {
                for name in ["project", "items"] {
                    mode.check_first(&service.guest, name);
                }
            }
        }
        #[cfg(feature = "jit")]
        if let Some(ready) = ready {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                ready
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .map_err(|e| format!("background compilation of project/items: {e}"))?;
                service.guest.work_while_idle();
                let (native, _) = service.guest.function_tiers();
                if native.contains(&"project") && native.contains(&"items") {
                    break;
                }
            }
        }
        let elapsed = start.elapsed();
        service.check_result(HOT_CALLS + 1)?;
        println!(
            "{mode:?}: verified project/items startup through warm tier ({} ticks)={} ns",
            HOT_CALLS + 1,
            elapsed.as_nanos()
        );
        Ok(service)
    }

    pub(super) fn check_result(&mut self, tick: u32) -> Result<()> {
        assert_eq!(
            self.project(32, tick)?,
            f64::from(super::bench::reference(32, tick))
        );
        let model: serde_json::Value = serde_json::from_str(&self.items(tick)?)?;
        assert_eq!(model["labels"][63], format!("item-{}", tick + 63));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_request_does_not_starve_later_work_or_another_vm() -> Result<()> {
        let images = Images::kernel()?;
        for &mode in MODES {
            let module = &images.get(mode).module;
            let mut service = Compute::resident(mode, module)?;
            let mut other = Compute::load(mode.guest(), module)?;
            service.guest.set_fuel(1);
            let interrupted = service.project.call(&mut service.guest, (4096.0, 7.0));
            assert!(interrupted.is_err_and(|e| e.is_interrupt()), "{mode:?}");
            other.check_result(11)?;
            service.check_result(12)?;
        }
        Ok(())
    }

    #[cfg(feature = "jit")]
    #[test]
    fn portable_image_cannot_pass_as_aot_on_first_call() -> Result<()> {
        let images = Images::kernel()?;
        let mut guest = Compute::load(Mode::Aot.guest(), &images.portable.module)?;
        guest.check_result(1)?;
        let (native, _) = guest.guest.function_tiers();
        assert!(!native.contains(&"project") && !native.contains(&"items"));
        Ok(())
    }
}
