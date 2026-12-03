impl DevSupervisor {
    fn stop_compilation(&mut self) {
        if std::mem::replace(&mut self.stopped, true) {
            return;
        }
        if let Some(child) = self.child.as_mut() {
            stop_owned_watch_process(child);
        }
        for reader in self.output_readers.drain(..) {
            if reader.join().is_err() {
                eprintln!("weapp-simulator: compiler output reader panicked during shutdown");
            }
        }
        if let Some(mut pending) = self.pending_pack.take() {
            stop_owned_watch_process(&mut pending.child);
        }
        self.pending_snapshot = None;
        self.latest_raw_snapshot = None;
        if let Err(error) = fs::remove_dir_all(&self.receipt_root) {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!("weapp-simulator: cannot remove compiler snapshots: {error}");
            }
        }
        remove_owned_directory(&self.build_output);
        self.preparation_root.release();
    }

}
