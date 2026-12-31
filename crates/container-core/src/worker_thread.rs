//! 小程序 Worker 是独立的 OS 线程。macOS 默认不把创建线程的前台 QoS
//! 传给新线程，可能让显示线程等待优先级更低的物理任务。
use std::thread::{Builder, JoinHandle};

/// 启动单个专用 Worker，不更改线程池、调用线程或进程的策略。
pub fn spawn_worker_thread<T: Send + 'static>(
    name: String,
    task: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<JoinHandle<T>> {
    #[cfg(target_os = "macos")]
    let foreground = mac::capture();
    Builder::new().name(name).spawn(move || {
        #[cfg(target_os = "macos")]
        if foreground {
            mac::inherit();
        }
        task()
    })
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_int, c_uint, OsStr};
    const INTERACTIVE: c_uint = 0x21;
    #[link(name = "System")]
    unsafe extern "C" {
        fn qos_class_self() -> c_uint;
        fn pthread_set_qos_class_self_np(class: c_uint, relative_priority: c_int) -> c_int;
    }

    pub(super) fn capture() -> bool {
        // 仅跟随宿主已显式开启且实际生效的前台作用域；不向客体暴露设置入口。
        std::env::var_os("WEAPP_CONTAINER_MACOS_FOREGROUND_QOS").as_deref() == Some(OsStr::new("1"))
            && unsafe { qos_class_self() } == INTERACTIVE
    }
    pub(super) fn inherit() {
        // 只作用于此专用线程，退出即释放；不支持调级时保留系统默认值。
        let rc = unsafe { pthread_set_qos_class_self_np(INTERACTIVE, 0) };
        if std::env::var_os("WEAPP_CONTAINER_WEBGL_TRACE").as_deref() == Some(OsStr::new("1")) {
            eprintln!("macos-qos: worker thread=0x{:02x} rc={rc}", unsafe {
                qos_class_self()
            });
        }
    }
    #[cfg(test)]
    #[test]
    fn dedicated_worker_follows_enabled_parent_without_changing_caller() {
        let before = unsafe { qos_class_self() };
        // 单独的父线程模拟已进入的前台作用域，不改测试进程环境或用例执行线程。
        let (observed, default) = std::thread::spawn(|| {
            assert_eq!(unsafe { pthread_set_qos_class_self_np(INTERACTIVE, 0) }, 0);
            let default = std::thread::spawn(|| unsafe { qos_class_self() })
                .join()
                .unwrap();
            let worker =
                super::spawn_worker_thread("qos-check".into(), || unsafe { qos_class_self() })
                    .unwrap()
                    .join()
                    .unwrap();
            assert_eq!(unsafe { qos_class_self() }, INTERACTIVE);
            (worker, default)
        })
        .join()
        .unwrap();
        let enabled = std::env::var_os("WEAPP_CONTAINER_MACOS_FOREGROUND_QOS").as_deref()
            == Some(OsStr::new("1"));
        assert_eq!(observed, if enabled { INTERACTIVE } else { default });
        assert_eq!(unsafe { qos_class_self() }, before);
    }
}
