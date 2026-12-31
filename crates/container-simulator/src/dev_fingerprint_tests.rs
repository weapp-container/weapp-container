use super::*;

#[test]
fn watch_fingerprints_distinguish_missing_empty_and_same_size_edits() {
    let fixture = WorkspaceDiscoveryFixture::new();
    let root = fs::canonicalize(&fixture.root).unwrap();
    let path = root.join("helper.js");
    let paths = BTreeSet::from([path.clone()]);
    let tracked = || tracked_input_fingerprint(&paths).unwrap();
    let missing = tracked();
    fs::write(&path, b"").unwrap();
    assert_ne!(tracked(), missing);

    fs::write(&path, b"export default 1").unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let original = tracked();
    let project = project_input_fingerprint(&root, &[]).unwrap();
    let sources = project_input_identities(&root, &[]).unwrap();
    let output = tree_fingerprint(&root).unwrap();
    fs::write(&path, b"export default 2").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_ne!(tracked(), original);
    assert_ne!(project_input_fingerprint(&root, &[]).unwrap(), project);
    assert_ne!(project_input_identities(&root, &[]).unwrap(), sources);
    assert_ne!(tree_fingerprint(&root).unwrap(), output);

    fs::remove_file(path).unwrap();
    assert_eq!(tracked(), missing);
}

#[test]
#[ignore = "benchmark: release-mode simulator watch scans over a warm resource tree"]
fn benchmark_watch_fingerprints() {
    const DIRS: usize = 16;
    const SMALL_FILES: usize = 8;
    const SMALL: usize = 4096;
    const LARGE: usize = 1024 * 1024;
    const PASSES: usize = 8;

    fn measure<T: Eq + std::fmt::Debug>(name: &str, scan: impl Fn() -> T) -> T {
        let expected = scan();
        let mut elapsed = Duration::ZERO;
        for _ in 0..PASSES {
            let start = Instant::now();
            let observed = scan();
            elapsed += start.elapsed();
            assert_eq!(observed, expected);
        }
        eprintln!("{name} passes={PASSES} elapsed_us={}", elapsed.as_micros());
        expected
    }

    let fixture = WorkspaceDiscoveryFixture::new();
    let root = fs::canonicalize(&fixture.root).unwrap();
    let mut paths = BTreeSet::new();
    let mut bytes = vec![0x5a; LARGE];
    for dir in 0..DIRS {
        let directory = root.join(format!("page-{dir}"));
        fs::create_dir(&directory).unwrap();
        bytes[0] = dir as u8;
        let resource = directory.join("atlas.bin");
        fs::write(&resource, &bytes).unwrap();
        paths.insert(resource);
        for index in 0..SMALL_FILES {
            let helper = directory.join(format!("helper-{index}.js"));
            fs::write(&helper, &bytes[..SMALL]).unwrap();
            paths.insert(helper);
        }
    }
    eprintln!(
        "watch files={} bytes={} warmups=1",
        paths.len(),
        DIRS * (LARGE + SMALL_FILES * SMALL)
    );
    let tracked = || tracked_input_fingerprint(&paths).unwrap();
    let project = || project_input_fingerprint(&root, &[]).unwrap();
    let sources = || project_input_identities(&root, &[]).unwrap();
    let output = || tree_fingerprint(&root).unwrap();
    let initial_tracked = measure("tracked", tracked);
    let initial_project = measure("project", project);
    let initial_sources = measure("sources", sources);
    let initial_output = measure("output", output);
    assert_eq!(initial_sources.len(), paths.len());

    // Mutate only the last byte of the last resource, outside the timed scans.
    let changed = format!("page-{}/atlas.bin", DIRS - 1);
    let changed = Path::new(&changed);
    bytes[LARGE - 1] ^= 1;
    fs::write(root.join(changed), bytes).unwrap();
    let new_project = project();
    let new_sources = sources();
    let new_output = output();
    assert_ne!(tracked(), initial_tracked);
    assert_ne!(new_project, initial_project);
    assert_ne!(new_sources[changed], initial_sources[changed]);
    assert_ne!(new_output, initial_output);
    eprintln!(
        "project={initial_project:016x}->{new_project:016x} source={:016x}->{:016x} output={initial_output:016x}->{new_output:016x}",
        initial_sources[changed], new_sources[changed]
    );
}
