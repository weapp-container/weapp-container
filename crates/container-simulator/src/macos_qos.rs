//! macOS 显式 opt-in 前台任务 QoS 与 V8 执行线程调度作用域守卫。
//!
//! 仅在显式设置 `WEAPP_CONTAINER_MACOS_FOREGROUND_QOS=1` 时生效，不修改系统设置、
//! 不绑核、不启用实时调度（real-time），仅提升当前执行线程 QoS 与本进程前台任务覆盖 QoS，
//! 并在作用域结束（`Drop`）时完整恢复原有线程与任务 QoS 策略。

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{c_char, c_int, c_uint, c_void, OsStr};

    /// `QOS_CLASS_USER_INTERACTIVE`（`<sys/qos.h>`）
    pub(super) const QOS_CLASS_USER_INTERACTIVE: c_uint = 0x21;
    /// `TASK_OVERRIDE_QOS_POLICY`（`<mach/task_policy.h>`）
    const TASK_OVERRIDE_QOS_POLICY: c_int = 9;
    /// `LATENCY_QOS_TIER_0`（`<mach/task_policy.h>`）
    pub(super) const LATENCY_QOS_TIER_0: c_int = (0xFF << 16) | 1;
    /// `THROUGHPUT_QOS_TIER_0`（`<mach/task_policy.h>`）
    pub(super) const THROUGHPUT_QOS_TIER_0: c_int = (0xFE << 16) | 1;
    /// `NSActivityIdleSystemSleepDisabled`（`<Foundation/NSProcessInfo.h>`）
    pub(super) const NS_ACTIVITY_IDLE_SYSTEM_SLEEP_DISABLED: u64 = 1u64 << 20;
    /// `NSActivityIdleDisplaySleepDisabled`（`<Foundation/NSProcessInfo.h>`）
    #[cfg(test)]
    pub(super) const NS_ACTIVITY_IDLE_DISPLAY_SLEEP_DISABLED: u64 = 1u64 << 40;
    /// `NSActivityLatencyCritical`（`<Foundation/NSProcessInfo.h>`，仅用于高优先级 IO，本处不启用）
    #[cfg(test)]
    pub(super) const NS_ACTIVITY_LATENCY_CRITICAL: u64 = 0xFF_0000_0000;
    /// `NSActivityUserInitiatedAllowingIdleSystemSleep = (0x00FFFFFF & ~(1 << 20))`
    pub(super) const NS_ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP: u64 =
        0x00FF_FFFF & !NS_ACTIVITY_IDLE_SYSTEM_SLEEP_DISABLED;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct TaskQosPolicy {
        pub(super) latency: c_int,
        pub(super) throughput: c_int,
    }

    const TASK_QOS_POLICY_COUNT: c_uint = 2;

    #[link(name = "System")]
    unsafe extern "C" {
        fn pthread_self() -> *mut c_void;
        fn pthread_get_qos_class_np(
            thread: *mut c_void,
            qos_class: *mut c_uint,
            relative_priority: *mut c_int,
        ) -> c_int;
        fn pthread_set_qos_class_self_np(qos_class: c_uint, relative_priority: c_int) -> c_int;
        fn mach_task_self() -> c_uint;
        fn task_policy_get(
            task: c_uint,
            flavor: c_int,
            policy_info: *mut c_void,
            policy_info_cnt: *mut c_uint,
            get_default: *mut c_int,
        ) -> c_int;
        fn task_policy_set(
            task: c_uint,
            flavor: c_int,
            policy_info: *const c_void,
            policy_info_cnt: c_uint,
        ) -> c_int;
    }

    #[link(name = "objc")]
    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_retain(obj: *mut c_void) -> *mut c_void;
        fn objc_release(obj: *mut c_void);
    }

    pub(super) fn current_thread_qos() -> Option<(c_uint, c_int)> {
        let mut qos: c_uint = 0;
        let mut rel: c_int = 0;
        let rc = unsafe { pthread_get_qos_class_np(pthread_self(), &mut qos, &mut rel) };
        (rc == 0).then_some((qos, rel))
    }

    pub(super) fn current_task_override_qos() -> Option<TaskQosPolicy> {
        let mut policy = TaskQosPolicy {
            latency: 0,
            throughput: 0,
        };
        let mut count = TASK_QOS_POLICY_COUNT;
        let mut get_default: c_int = 0;
        let rc = unsafe {
            task_policy_get(
                mach_task_self(),
                TASK_OVERRIDE_QOS_POLICY,
                (&mut policy as *mut TaskQosPolicy).cast(),
                &mut count,
                &mut get_default,
            )
        };
        (rc == 0).then_some(policy)
    }

    struct ProcessActivity {
        process_info: *mut c_void,
        token: *mut c_void,
    }

    impl ProcessActivity {
        fn begin() -> Option<Self> {
            unsafe {
                let pool = objc_autoreleasePoolPush();
                let cls_pi = objc_getClass(c"NSProcessInfo".as_ptr());
                let cls_str = objc_getClass(c"NSString".as_ptr());
                if cls_pi.is_null() || cls_str.is_null() {
                    objc_autoreleasePoolPop(pool);
                    return None;
                }
                let sel_pi = sel_registerName(c"processInfo".as_ptr());
                let sel_str = sel_registerName(c"stringWithUTF8String:".as_ptr());
                let sel_begin = sel_registerName(c"beginActivityWithOptions:reason:".as_ptr());
                let msg_id: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                    std::mem::transmute(objc_msgSend as *const ());
                let msg_cstr: unsafe extern "C" fn(
                    *mut c_void,
                    *mut c_void,
                    *const c_char,
                ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
                let msg_begin: unsafe extern "C" fn(
                    *mut c_void,
                    *mut c_void,
                    u64,
                    *mut c_void,
                ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());

                let process_info = msg_id(cls_pi, sel_pi);
                let reason = msg_cstr(
                    cls_str,
                    sel_str,
                    c"weapp-simulator foreground execution".as_ptr(),
                );
                let token = if !process_info.is_null() && !reason.is_null() {
                    msg_begin(
                        process_info,
                        sel_begin,
                        NS_ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP,
                        reason,
                    )
                } else {
                    std::ptr::null_mut()
                };
                let retained = if !token.is_null() {
                    objc_retain(token)
                } else {
                    std::ptr::null_mut()
                };
                objc_autoreleasePoolPop(pool);
                (!retained.is_null()).then_some(Self {
                    process_info,
                    token: retained,
                })
            }
        }
    }

    impl Drop for ProcessActivity {
        fn drop(&mut self) {
            unsafe {
                let pool = objc_autoreleasePoolPush();
                let sel_end = sel_registerName(c"endActivity:".as_ptr());
                let msg_end: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                    std::mem::transmute(objc_msgSend as *const ());
                msg_end(self.process_info, sel_end, self.token);
                objc_release(self.token);
                objc_autoreleasePoolPop(pool);
            }
        }
    }

    /// 作用域有限、可恢复的 macOS 前台调度守卫（线程绑定，不可跨线程移动）。
    pub(crate) struct ForegroundQosGuard {
        prev_thread_qos: Option<(c_uint, c_int)>,
        prev_task_qos: Option<TaskQosPolicy>,
        activity: Option<ProcessActivity>,
        trace: bool,
        _not_send: std::marker::PhantomData<std::rc::Rc<()>>,
    }

    impl ForegroundQosGuard {
        /// 仅在显式设置 `WEAPP_CONTAINER_MACOS_FOREGROUND_QOS=1` 时启用前台 QoS 守卫。
        pub(crate) fn from_env() -> Option<Self> {
            if std::env::var_os("WEAPP_CONTAINER_MACOS_FOREGROUND_QOS").as_deref()
                != Some(OsStr::new("1"))
            {
                return None;
            }
            let trace = std::env::var_os("WEAPP_CONTAINER_WEBGL_TRACE").as_deref()
                == Some(OsStr::new("1"));
            Some(Self::enter(trace))
        }

        pub(super) fn enter(trace: bool) -> Self {
            let prev_thread_qos = current_thread_qos().filter(|_| {
                unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) == 0 }
            });
            let prev_task_qos = current_task_override_qos().filter(|_| {
                let target = TaskQosPolicy {
                    latency: LATENCY_QOS_TIER_0,
                    throughput: THROUGHPUT_QOS_TIER_0,
                };
                unsafe {
                    task_policy_set(
                        mach_task_self(),
                        TASK_OVERRIDE_QOS_POLICY,
                        (&target as *const TaskQosPolicy).cast(),
                        TASK_QOS_POLICY_COUNT,
                    ) == 0
                }
            });
            let activity = ProcessActivity::begin();
            if trace {
                let cur_thread = current_thread_qos().map(|(q, _)| q).unwrap_or(0);
                let cur_task = current_task_override_qos().unwrap_or(TaskQosPolicy {
                    latency: 0,
                    throughput: 0,
                });
                eprintln!(
                    "macos-qos: entered thread=0x{:02x} (prev=0x{:02x}) task_latency=0x{:x} task_throughput=0x{:x} activity={}",
                    cur_thread,
                    prev_thread_qos.map(|(q, _)| q).unwrap_or(0),
                    cur_task.latency,
                    cur_task.throughput,
                    activity.is_some(),
                );
            }
            Self {
                prev_thread_qos,
                prev_task_qos,
                activity,
                trace,
                _not_send: std::marker::PhantomData,
            }
        }
    }

    impl Drop for ForegroundQosGuard {
        fn drop(&mut self) {
            drop(self.activity.take());
            if let Some(prev) = self.prev_task_qos.take() {
                unsafe {
                    let _ = task_policy_set(
                        mach_task_self(),
                        TASK_OVERRIDE_QOS_POLICY,
                        (&prev as *const TaskQosPolicy).cast(),
                        TASK_QOS_POLICY_COUNT,
                    );
                }
            }
            if let Some((qos, rel)) = self.prev_thread_qos.take() {
                unsafe {
                    let _ = pthread_set_qos_class_self_np(qos, rel);
                }
            }
            if self.trace {
                let cur_thread = current_thread_qos().map(|(q, _)| q).unwrap_or(0);
                let cur_task = current_task_override_qos().unwrap_or(TaskQosPolicy {
                    latency: 0,
                    throughput: 0,
                });
                eprintln!(
                    "macos-qos: restored thread=0x{:02x} task_latency=0x{:x} task_throughput=0x{:x}",
                    cur_thread, cur_task.latency, cur_task.throughput
                );
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    /// 非 macOS 平台空实现，保持跨平台零开销与默认行为不变。
    pub(crate) struct ForegroundQosGuard;

    impl ForegroundQosGuard {
        pub(crate) fn from_env() -> Option<Self> {
            None
        }
    }
}

pub(crate) use imp::ForegroundQosGuard;

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::imp::{
        current_task_override_qos, current_thread_qos, ForegroundQosGuard, LATENCY_QOS_TIER_0,
        NS_ACTIVITY_IDLE_DISPLAY_SLEEP_DISABLED, NS_ACTIVITY_IDLE_SYSTEM_SLEEP_DISABLED,
        NS_ACTIVITY_LATENCY_CRITICAL, NS_ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP,
        QOS_CLASS_USER_INTERACTIVE, THROUGHPUT_QOS_TIER_0,
    };

    #[test]
    fn activity_options_allow_idle_sleep_and_omit_latency_critical_io() {
        assert_eq!(
            NS_ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP,
            0x00EF_FFFF
        );
        assert_eq!(
            NS_ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP
                & NS_ACTIVITY_IDLE_SYSTEM_SLEEP_DISABLED,
            0
        );
        assert_eq!(
            NS_ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP
                & NS_ACTIVITY_IDLE_DISPLAY_SLEEP_DISABLED,
            0
        );
        assert_eq!(
            NS_ACTIVITY_USER_INITIATED_ALLOWING_IDLE_SYSTEM_SLEEP & NS_ACTIVITY_LATENCY_CRITICAL,
            0
        );
    }

    #[test]
    fn foreground_qos_guard_elevates_current_thread_and_restores_on_drop() {
        let initial_thread = current_thread_qos().expect("thread QoS readable");
        let initial_task = current_task_override_qos().expect("task override QoS readable");

        // 未显式开启开关时为完全无操作。
        if std::env::var_os("WEAPP_CONTAINER_MACOS_FOREGROUND_QOS").is_none() {
            assert!(ForegroundQosGuard::from_env().is_none());
            assert_eq!(current_thread_qos(), Some(initial_thread));
            assert_eq!(current_task_override_qos(), Some(initial_task));
        }

        let guard = ForegroundQosGuard::enter(false);
        assert_eq!(
            current_thread_qos().map(|(qos, _)| qos),
            Some(QOS_CLASS_USER_INTERACTIVE)
        );
        let active_task = current_task_override_qos().expect("active task QoS");
        assert_eq!(active_task.latency, LATENCY_QOS_TIER_0);
        assert_eq!(active_task.throughput, THROUGHPUT_QOS_TIER_0);

        // 其他线程不继承 USER_INTERACTIVE。
        let sibling_qos = std::thread::spawn(|| current_thread_qos().map(|(qos, _)| qos))
            .join()
            .expect("sibling thread joined");
        assert_ne!(sibling_qos, Some(QOS_CLASS_USER_INTERACTIVE));

        drop(guard);
        assert_eq!(current_thread_qos(), Some(initial_thread));
        assert_eq!(current_task_override_qos(), Some(initial_task));
    }
}
