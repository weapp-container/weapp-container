impl Drop for ArtifactJob {
    fn drop(&mut self) {
        if !matches!(self.shutdown(), Ok(true)) {
            // Never remove an unresolved child's working files. This is an
            // exceptional abandonment, not a cleanup receipt or released disk
            // reservation; the explicit owner loop must retain/retry instead.
            self.files
                .preserve_after_cleanup_failure
                .store(true, Ordering::Release);
            if let Some(tools) = &self._tool_snapshot {
                tools
                    .files
                    .preserve_after_cleanup_failure
                    .store(true, Ordering::Release);
            }
            eprintln!(
                "weapp-simulator: unresolved artifact cleanup; retained {} for recovery",
                self.files.root.display()
            );
        }
    }
}

// Test-only construction must stay below this private-field boundary. The
// sibling runtime-receipt tests can request one fixed transport child, never
// choose a production entrypoint, command, request or tool_snapshot override.
#[cfg(all(test, unix))]
pub(crate) mod runtime_receipt_test_support {
    use super::*;

    pub(crate) const REQUEST_ID: &str = "synthetic-runtime-1";
    pub(crate) const JOB_NAME: &str = "receipt-owned-job";
    const SCRIPT: &[u8] = b"exec /bin/cat \"$0.result\" > \"$4\"\n";

    /// The caller owns a fresh fixture parent and its helper inputs. Spawn
    /// returns the actual ArtifactJob (or its actual construction recovery),
    /// so binding and polling exercise the production ownership path.
    pub(crate) fn spawn(
        parent: &Path,
        original_result: &[u8],
    ) -> std::result::Result<ArtifactJob, ArtifactConstructionError> {
        canonical_directory(parent)?;
        if original_result.len() > MAX_RESULT_BYTES {
            return Err(ArtifactJobError::Invalid("fixture result byte budget exceeded").into());
        }
        let entrypoint = parent.join("runtime-receipt-result-writer.sh");
        let payload = parent.join("runtime-receipt-result-writer.sh.result");
        // create_new + 0600; never overwrite inputs of another fixture/job.
        write_private_bytes(&payload, original_result)?;
        write_private_bytes(&entrypoint, SCRIPT)?;
        ArtifactJob::spawn(
            ArtifactJobConfig {
                node_bin: PathBuf::from("/bin/sh"),
                entrypoint,
                entrypoint_sha256: container_ir::hex_digest(SCRIPT),
                tool_snapshot: None,
                parent: parent.to_path_buf(),
                job_name: JOB_NAME.into(),
                timeout: Duration::from_secs(5),
            },
            serde_json::json!({"schemaVersion":1,"requestId":REQUEST_ID,
                "op":"retain-runtime","runtime":{}}),
        )
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    // These are transport/process tests using an explicitly fake shell child.
    // They do not execute the Node artifact assembler or a Worker runtime.
    struct Fixture {
        root: PathBuf,
        entry: PathBuf,
    }
    impl Fixture {
        fn new(script: &str) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "browser-artifact-job-{}-{nonce}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let root = fs::canonicalize(root).unwrap();
            let entry = root.join("fake-child.sh");
            fs::write(&entry, script).unwrap();
            Self { root, entry }
        }
        fn config(&self) -> ArtifactJobConfig {
            ArtifactJobConfig {
                node_bin: PathBuf::from("/bin/sh"),
                entrypoint: self.entry.clone(),
                entrypoint_sha256: container_ir::hex_digest(&fs::read(&self.entry).unwrap()),
                tool_snapshot: None,
                parent: self.root.clone(),
                job_name: "one-job".into(),
                timeout: Duration::from_secs(5),
            }
        }
        fn request(&self) -> Value {
            json!({"schemaVersion":1,"requestId":"job-1","op":"stage-pack","runtime":{},
                "stage":{"destination":"/must-never-be-owned"}})
        }
        fn spawn(&self) -> ArtifactJob {
            ArtifactJob::spawn(self.config(), self.request()).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).unwrap();
        }
    }
    fn completed(job: &mut ArtifactJob) -> ArtifactJobCompletion {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(result) = job.poll().unwrap() {
                return result;
            }
            assert!(Instant::now() < deadline, "owned job did not terminate");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    const STATIC: &str = "printf '%s' '{\"schemaVersion\":1,\"requestId\":\"job-1\",\"op\":\"stage-pack\",\"status\":\"staged-static\",\"runtimeReady\":false,\"presentedReady\":false}' > \"$4\"\n";

    #[test]
    fn success_is_static_only_and_files_follow_completion_lease() {
        let fixture = Fixture::new(STATIC);
        let mut job = fixture.spawn();
        let root = job.files().root().to_owned();
        let request: Value =
            serde_json::from_slice(&fs::read(root.join("request.json")).unwrap()).unwrap();
        assert_eq!(
            request["stage"]["destination"],
            root.join("output").to_str().unwrap()
        );
        let completion = completed(&mut job);
        assert_eq!(completion.static_result().unwrap()["runtimeReady"], false);
        assert!(job.poll().unwrap().is_none());
        drop(job);
        assert!(
            root.is_dir(),
            "completion must retain its files after the job is dropped"
        );
        drop(completion);
        assert!(!root.exists());
    }

    #[test]
    fn exact_request_and_operation_bind_the_result() {
        for changed in [
            STATIC.replace("job-1", "wrong-job"),
            STATIC.replace("stage-pack", "retain-runtime"),
            STATIC.replace("runtimeReady\":false", "runtimeReady\":true"),
        ] {
            let fixture = Fixture::new(&changed);
            let mut job = fixture.spawn();
            let completion = completed(&mut job);
            assert!(completion.static_result().is_err());
        }
    }

    #[test]
    fn failed_exit_and_malformed_or_oversize_results_never_become_candidates() {
        for script in [
            format!("{STATIC}exit 1\n"),
            "printf broken > \"$4\"\n".into(),
            "dd if=/dev/zero of=\"$4\" bs=1048576 count=17 2>/dev/null\n".into(),
            "exit 0\n".into(),
        ] {
            let fixture = Fixture::new(&script);
            let mut job = fixture.spawn();
            assert!(completed(&mut job).static_result().is_err());
        }
    }

    #[test]
    fn exclusive_job_reservation_never_deletes_preexisting_files() {
        let fixture = Fixture::new(STATIC);
        let existing = fixture.root.join("one-job");
        fs::create_dir(&existing).unwrap();
        fs::write(existing.join("sentinel"), b"unrelated").unwrap();
        assert!(ArtifactJob::spawn(fixture.config(), fixture.request()).is_err());
        assert_eq!(fs::read(existing.join("sentinel")).unwrap(), b"unrelated");
    }

    #[test]
    fn invalid_request_and_entry_pin_fail_before_reserving_files() {
        let fixture = Fixture::new(STATIC);
        let mut config = fixture.config();
        config.entrypoint_sha256 = "0".repeat(64);
        assert!(ArtifactJob::spawn(config, fixture.request()).is_err());
        for request in [
            json!({"schemaVersion":1,"requestId":"job-1","op":"start-runtime","stage":{}}),
            json!({"schemaVersion":1,"requestId":"../wrong","op":"stage-pack","stage":{}}),
            json!({"schemaVersion":1,"requestId":"job-1","op":"stage-pack","stage":{"large":"x".repeat(MAX_REQUEST_BYTES)}}),
        ] {
            assert!(ArtifactJob::spawn(fixture.config(), request).is_err());
        }
        assert!(!fixture.root.join("one-job").exists());
    }

    #[test]
    fn cancellation_supersession_and_deadline_keep_files_until_reaped() {
        for reason in [
            ArtifactJobStop::Cancelled,
            ArtifactJobStop::Superseded,
            ArtifactJobStop::TimedOut,
        ] {
            let fixture = Fixture::new("sleep 30 &\nwait\n");
            let mut config = fixture.config();
            if reason == ArtifactJobStop::TimedOut {
                config.timeout = Duration::from_millis(1);
            }
            let mut job = ArtifactJob::spawn(config, fixture.request()).unwrap();
            let root = job.files().root().to_owned();
            if reason != ArtifactJobStop::TimedOut {
                job.cancel(reason).unwrap();
            }
            assert!(root.is_dir());
            let completion = completed(&mut job);
            assert_eq!(completion.stopped, Some(reason));
            assert!(completion.static_result().is_err());
            drop(job);
            assert!(root.is_dir());
            drop(completion);
            assert!(!root.exists());
        }
    }

    #[test]
    fn late_complete_result_after_explicit_cancellation_cannot_authorize() {
        // Gate this child's leader after publishing the result. This case
        // tests cancellation authority; natural-exit/group-retirement races
        // have separate process-ownership coverage. No writer releases the
        // FIFO, so only the owned cancellation can finish this child.
        let fixture = Fixture::new(&format!(
            "{STATIC}mkfifo \"$4.gate\" && printf ready > \"$4.ready\" && read -r release < \"$4.gate\"\n"
        ));
        let mut job = fixture.spawn();
        // A cancellation remains authoritative even if the child has already
        // written a full result before the next owner-loop poll.
        let expected_result = br#"{"schemaVersion":1,"requestId":"job-1","op":"stage-pack","status":"staged-static","runtimeReady":false,"presentedReady":false}"#;
        let deadline = Instant::now() + Duration::from_secs(5);
        while fs::read(job.files().root().join("result.json"))
            .ok()
            .as_deref()
            != Some(expected_result.as_slice())
            || fs::read(job.files().root().join("result.json.ready"))
                .ok()
                .as_deref()
                != Some(b"ready".as_slice())
        {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        job.cancel(ArtifactJobStop::Superseded).unwrap();
        let completion = completed(&mut job);
        assert_eq!(completion.stopped, Some(ArtifactJobStop::Superseded));
        assert_eq!(
            completion.result.as_ref().unwrap().as_slice(),
            expected_result
        );
        assert!(completion.static_result().is_err());
    }

    #[test]
    fn successful_root_immediately_retires_its_group_and_preserves_another_job() {
        let sentinel_fixture = Fixture::new("sleep 30 &\nwait\n");
        let mut sentinel = sentinel_fixture.spawn();
        let fixture = Fixture::new(&format!("{STATIC}sleep 30 &\nexit 0\n"));
        let mut job = fixture.spawn();
        let started = Instant::now();
        let completion = completed(&mut job);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "successful root must not leave its group until the five-second deadline"
        );
        assert_eq!(completion.stopped, None);
        assert!(completion.static_result().is_ok());
        assert!(
            sentinel.poll().unwrap().is_none(),
            "cleanup must remain inside its exact group"
        );
        sentinel.cancel(ArtifactJobStop::Cancelled).unwrap();
        assert_eq!(
            completed(&mut sentinel).stopped,
            Some(ArtifactJobStop::Cancelled)
        );
    }

    #[test]
    fn source_symlinks_and_result_symlinks_are_rejected() {
        use std::os::unix::fs::symlink;
        let fixture = Fixture::new(STATIC);
        let linked = fixture.root.join("linked.sh");
        symlink(&fixture.entry, &linked).unwrap();
        let mut config = fixture.config();
        config.entrypoint = linked;
        assert!(ArtifactJob::spawn(config, fixture.request()).is_err());
        let fixture = Fixture::new("ln -s \"$2\" \"$4\"\n");
        assert!(completed(&mut fixture.spawn()).result.is_err());
    }

    #[test]
    fn embedded_tools_have_an_exclusive_complete_static_closure() {
        let fixture = Fixture::new(STATIC);
        let tools = ArtifactToolSnapshot::stage(&fixture.root, "tools").unwrap();
        assert_eq!(
            EMBEDDED_TOOL_FILES
                .iter()
                .map(|(path, _)| *path)
                .collect::<Vec<_>>(),
            vec![
                "scripts/browser-dev-artifacts-cli.mjs",
                "scripts/browser-dev-artifacts.mjs",
                "scripts/build-web-wasm.mjs",
                "scripts/generated-package-closure.mjs",
                "scripts/lib/showcase-policy.mjs",
                "examples/hosts/web-wasm/renderer-dependency-pins.json",
            ]
        );
        for (path, expected) in EMBEDDED_TOOL_FILES {
            assert_eq!(fs::read(tools.root().join(path)).unwrap(), *expected);
        }
        tools.verify().unwrap();
        assert!(ArtifactToolSnapshot::stage(&fixture.root, "tools").is_err());
        tools.verify().unwrap();
        let marker = tools.root().join("tool-snapshot.json");
        let manifest: Value = serde_json::from_slice(&fs::read(marker).unwrap()).unwrap();
        assert_eq!(
            manifest["files"].as_array().unwrap().len(),
            EMBEDDED_TOOL_FILES.len()
        );
        let root = tools.root().to_owned();
        let config = ArtifactJobConfig::new(
            "node".into(),
            tools.clone(),
            fixture.root.clone(),
            "job".into(),
            Duration::from_secs(5),
        );
        drop(tools);
        assert!(
            root.is_dir(),
            "configuration retains its exact tool namespace"
        );
        drop(config);
        assert!(!root.exists());
    }

    #[test]
    fn changed_embedded_dependency_fails_before_any_child_or_job_namespace() {
        let fixture = Fixture::new(STATIC);
        let tools = ArtifactToolSnapshot::stage(&fixture.root, "tools").unwrap();
        fs::write(
            tools.root().join("scripts/browser-dev-artifacts.mjs"),
            "export {}\n",
        )
        .unwrap();
        let config = ArtifactJobConfig::new(
            "node".into(),
            tools,
            fixture.root.clone(),
            "job".into(),
            Duration::from_secs(5),
        );
        assert!(ArtifactJob::spawn(config, fixture.request()).is_err());
        assert!(!fixture.root.join("job").exists());
    }

    fn injected_failure(message: &'static str) -> ArtifactJobError {
        io::Error::new(io::ErrorKind::PermissionDenied, message).into()
    }

    fn partial_tool_failure(fixture: &Fixture, name: &str) -> ArtifactConstructionError {
        ArtifactToolSnapshot::stage_with(&fixture.root, name, |files| {
            write_private_bytes(&files.root.join("partial-member"), b"owned partial bytes")?;
            Err(injected_failure("injected tool member write failure"))
        })
        .unwrap_err()
    }

    fn clean_failure(failure: &mut ArtifactConstructionError) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if failure.retry_cleanup().unwrap() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "construction recovery did not retire its actual owner"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn partial_tool_fill_and_cleanup_failure_return_the_retry_owner() {
        let fixture = Fixture::new(STATIC);
        let mut failure = partial_tool_failure(&fixture, "partial-tools");
        let root = failure.retained_root().unwrap().to_owned();
        let original_cause = failure.cause().to_string();
        assert!(failure.requires_cleanup());
        assert_eq!(
            fs::read(root.join("partial-member")).unwrap(),
            b"owned partial bytes"
        );
        let cleanup = failure.retry_cleanup_with(
            |_| {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected remove failure",
                ))
            },
            |_| panic!("no process exists during a tool fill failure"),
        );
        assert!(cleanup.is_err());
        assert!(failure.requires_cleanup());
        assert_eq!(failure.retained_root(), Some(root.as_path()));
        assert_eq!(failure.cause().to_string(), original_cause);
        assert!(root.exists());
        clean_failure(&mut failure);
        assert!(!root.exists());
        assert!(!failure.requires_cleanup());
        assert!(
            failure.retry_cleanup().unwrap(),
            "confirmed cleanup is idempotent"
        );
    }

    #[test]
    fn an_unretired_file_owner_cannot_be_accepted_as_a_cleanup_receipt() {
        let fixture = Fixture::new(STATIC);
        let mut failure = partial_tool_failure(&fixture, "false-cleanup-receipt");
        let root = failure.retained_root().unwrap().to_owned();
        assert!(failure
            .retry_cleanup_with(|_| Ok(()), |_| unreachable!())
            .is_err());
        assert!(failure.requires_cleanup());
        assert!(root.exists());
        clean_failure(&mut failure);
    }

    #[test]
    fn exclusive_construction_files_wait_for_an_actual_borrower_to_release() {
        let fixture = Fixture::new(STATIC);
        let mut failure = partial_tool_failure(&fixture, "borrowed-partial-files");
        let root = failure.retained_root().unwrap().to_owned();
        let borrowed = match &failure.recovery {
            ArtifactConstructionRecovery::Files { files, .. } => files.clone(),
            other => panic!("unexpected recovery: {other:?}"),
        };
        assert!(!failure.retry_cleanup().unwrap());
        assert!(root.exists());
        drop(borrowed);
        clean_failure(&mut failure);
        assert!(!root.exists());
    }

    #[test]
    fn preflight_rejection_returns_last_tool_lease_and_failed_cleanup_can_retry() {
        let fixture = Fixture::new(STATIC);
        let tools = ArtifactToolSnapshot::stage(&fixture.root, "preflight-tools").unwrap();
        let tool_root = tools.root().to_owned();
        let config = ArtifactJobConfig::new(
            "must-not-run".into(),
            tools,
            fixture.root.clone(),
            "../rejected".into(),
            Duration::from_secs(5),
        );
        let mut failure = ArtifactJob::spawn(config, fixture.request()).unwrap_err();
        assert!(matches!(
            &failure.recovery,
            ArtifactConstructionRecovery::Config(_)
        ));
        assert_eq!(failure.retained_root(), Some(tool_root.as_path()));
        assert!(failure.retained_process_id().is_none());
        assert!(failure
            .retry_cleanup_with(
                |_| Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "last tool cleanup denied"
                )),
                |_| unreachable!(),
            )
            .is_err());
        assert_eq!(failure.retained_root(), Some(tool_root.as_path()));
        assert!(tool_root.exists());
        clean_failure(&mut failure);
        assert!(!tool_root.exists());
    }

    #[test]
    fn two_failed_configs_release_shared_tools_without_waiting_on_each_other() {
        let fixture = Fixture::new(STATIC);
        let tools = ArtifactToolSnapshot::stage(&fixture.root, "shared-tools").unwrap();
        let tool_root = tools.root().to_owned();
        let first = ArtifactJobConfig::new(
            "must-not-run".into(),
            tools.clone(),
            fixture.root.clone(),
            "../first".into(),
            Duration::from_secs(5),
        );
        let second = ArtifactJobConfig::new(
            "must-not-run".into(),
            tools,
            fixture.root.clone(),
            "../second".into(),
            Duration::from_secs(5),
        );
        let mut first_error = ArtifactJob::spawn(first, fixture.request()).unwrap_err();
        let mut second_error = ArtifactJob::spawn(second, fixture.request()).unwrap_err();
        assert!(first_error
            .retry_cleanup_with(
                |_| panic!("a borrowed shared tool namespace must not be removed"),
                |_| unreachable!(),
            )
            .unwrap());
        assert!(!first_error.requires_cleanup());
        assert!(
            tool_root.exists(),
            "first receipt releases a borrow, not the shared directory"
        );
        assert!(second_error
            .retry_cleanup_with(
                |_| Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "last shared tool cleanup denied"
                )),
                |_| unreachable!(),
            )
            .is_err());
        assert!(second_error.requires_cleanup());
        assert!(tool_root.exists());
        clean_failure(&mut second_error);
        assert!(!tool_root.exists());
    }

    #[test]
    fn request_write_failure_returns_private_files_without_spawning() {
        let fixture = Fixture::new(STATIC);
        let mut failure = ArtifactJob::spawn_with_writers(
            fixture.config(),
            fixture.request(),
            |path, _| {
                write_private_bytes(path, b"partial request")?;
                Err(injected_failure("injected request write failure"))
            },
            |_, _| panic!("owner writer must not run after request failure"),
        )
        .unwrap_err();
        let root = failure.retained_root().unwrap().to_owned();
        assert!(failure.retained_process_id().is_none());
        assert_eq!(
            fs::read(root.join("request.json")).unwrap(),
            b"partial request"
        );
        assert!(failure.requires_cleanup());
        clean_failure(&mut failure);
        assert!(!root.exists());
    }

    #[test]
    fn reservation_collision_returns_tools_and_never_adopts_existing_namespace() {
        let fixture = Fixture::new(STATIC);
        let existing = fixture.root.join("reserved-job");
        fs::create_dir(&existing).unwrap();
        fs::write(existing.join("sentinel"), b"unrelated existing files").unwrap();
        let tools = ArtifactToolSnapshot::stage(&fixture.root, "collision-tools").unwrap();
        let tool_root = tools.root().to_owned();
        let config = ArtifactJobConfig::new(
            "must-not-run".into(),
            tools,
            fixture.root.clone(),
            "reserved-job".into(),
            Duration::from_secs(5),
        );
        let mut failure = ArtifactJob::spawn(config, fixture.request()).unwrap_err();
        assert!(matches!(
            &failure.recovery,
            ArtifactConstructionRecovery::Config(_)
        ));
        assert_eq!(failure.retained_tool_root(), Some(tool_root.as_path()));
        assert!(failure.retained_process_id().is_none());
        clean_failure(&mut failure);
        assert!(!tool_root.exists());
        assert_eq!(
            fs::read(existing.join("sentinel")).unwrap(),
            b"unrelated existing files"
        );
    }

    #[test]
    fn missing_executable_preserves_its_reserved_files_until_explicit_cleanup() {
        let fixture = Fixture::new(STATIC);
        let mut config = fixture.config();
        config.node_bin = fixture.root.join("no-such-executable");
        let mut failure = ArtifactJob::spawn(config, fixture.request()).unwrap_err();
        let root = failure.retained_root().unwrap().to_owned();
        assert!(failure.retained_process_id().is_none());
        assert!(root.join("request.json").is_file());
        clean_failure(&mut failure);
        assert!(!root.exists());
    }

    #[test]
    fn owner_write_failure_returns_the_actual_child_and_both_namespace_leases() {
        use std::cell::Cell;
        let fixture = Fixture::new("sleep 30 &\nwait\n");
        let tools = ArtifactToolSnapshot::stage(&fixture.root, "live-child-tools").unwrap();
        let tool_root = tools.root().to_owned();
        // The fake shell transport remains cfg(test)-only. Its config still
        // owns a real embedded tool lease so both resource lifetimes are tested.
        let mut config = fixture.config();
        config.tool_snapshot = Some(tools);
        let observed_pid = Cell::new(0_u32);
        let mut failure = ArtifactJob::spawn_with_writers(
            config,
            fixture.request(),
            write_private_bytes,
            |path, bytes| {
                let marker: Value = serde_json::from_slice(bytes)?;
                observed_pid.set(u32::try_from(marker["processId"].as_u64().unwrap()).unwrap());
                write_private_bytes(path, b"partial owner")?;
                Err(injected_failure("injected post-spawn owner write failure"))
            },
        )
        .unwrap_err();
        let root = failure.retained_root().unwrap().to_owned();
        assert!(observed_pid.get() > 0);
        assert_eq!(failure.retained_process_id(), Some(observed_pid.get()));
        assert!(failure
            .retry_cleanup_with(
                |_| panic!("pending shutdown must not remove either namespace"),
                |_| Ok(false),
            )
            .is_ok_and(|complete| !complete));
        assert!(failure
            .retry_cleanup_with(
                |_| panic!("failed shutdown must not remove either namespace"),
                |_| Err(injected_failure("injected shutdown observation failure")),
            )
            .is_err());
        assert_eq!(failure.retained_process_id(), Some(observed_pid.get()));
        assert!(root.exists());
        assert!(tool_root.exists());
        clean_failure(&mut failure);
        assert!(!root.exists());
        assert!(!tool_root.exists());
    }

    #[test]
    fn construction_error_keeps_a_small_nonrecursive_source_chain() {
        assert!(
            std::mem::size_of::<ArtifactConstructionError>() <= 128,
            "large process/config owners belong behind Box"
        );
        let failure = ArtifactConstructionError::from(injected_failure("initial cause"));
        let source = std::error::Error::source(&failure).unwrap();
        assert!(source.downcast_ref::<ArtifactJobError>().is_some());
        assert!(source
            .source()
            .unwrap()
            .downcast_ref::<io::Error>()
            .is_some());
        assert!(!failure.requires_cleanup());
        assert!(failure.retained_root().is_none());
    }
}

