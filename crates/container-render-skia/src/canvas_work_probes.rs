    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub(super) struct Counts {
        pub(super) software_rasters: usize,
        pub(super) native_surfaces: usize,
        pub(super) native_readbacks: usize,
    }

    thread_local! {
        static COUNTS: Cell<Counts> = const { Cell::new(Counts {
            software_rasters: 0,
            native_surfaces: 0,
            native_readbacks: 0,
        }) };
    }

    pub(super) fn reset() {
        COUNTS.with(|counts| counts.set(Counts::default()));
    }

    pub(super) fn counts() -> Counts {
        COUNTS.with(Cell::get)
    }

    pub(super) fn software_raster() {
        COUNTS.with(|cell| {
            let mut counts = cell.get();
            counts.software_rasters += 1;
            cell.set(counts);
        });
    }

    #[cfg(feature = "skia-backend")]
    pub(super) fn native_surface() {
        COUNTS.with(|cell| {
            let mut counts = cell.get();
            counts.native_surfaces += 1;
            cell.set(counts);
        });
    }

    #[cfg(feature = "skia-backend")]
    pub(super) fn native_readback() {
        COUNTS.with(|cell| {
            let mut counts = cell.get();
            counts.native_readbacks += 1;
            cell.set(counts);
        });
    }
