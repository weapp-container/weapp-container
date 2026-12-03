impl FfiBuffer {
    pub const fn empty() -> Self {
        Self {
            data: std::ptr::null_mut(),
            len: 0,
        }
    }
}

/// Native bindings use negative values for transport/argument failures and
/// zero for a successfully completed operation.  Runtime details are carried
/// in the returned JSON batch where the operation has an output buffer.
pub const FFI_OK: i32 = 0;
pub const FFI_ERR: i32 = -1;
pub const FFI_INVALID_ARGUMENT: i32 = -2;

/// Borrow a byte slice supplied by a C-family caller.
///
/// A null pointer is accepted only for an empty slice.  This is deliberately
/// kept in the common crate so every platform applies the same pointer rules.
///
/// # Safety
///
/// For a non-empty slice, `data` must point to `len` readable bytes that stay
/// valid for the returned borrow's lifetime.
pub unsafe fn ffi_input<'a>(data: *const u8, len: usize) -> Result<&'a [u8], i32> {
    if len == 0 {
        return Ok(&[]);
    }
    if data.is_null() {
        return Err(FFI_INVALID_ARGUMENT);
    }
    // SAFETY: the caller promises that `data` points to `len` readable bytes;
    // null and zero-length inputs are checked above.
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

/// Move an owned byte vector into an FFI buffer using a boxed slice.
///
/// # Safety
///
/// `output` must be a valid, writable pointer to an [`FfiBuffer`] owned by the
/// caller for the duration of this call.
pub unsafe fn ffi_write(output: *mut FfiBuffer, bytes: Vec<u8>) -> i32 {
    if output.is_null() {
        return FFI_INVALID_ARGUMENT;
    }
    // Refuse to overwrite a live allocation.  Native callers must release a
    // previous result before reusing the output slot; silently replacing it
    // would leak across JNI/Swift/N-API boundaries and could corrupt the
    // allocator when the stale pointer is eventually released.
    if unsafe { !(*output).data.is_null() || (*output).len != 0 } {
        return FFI_INVALID_ARGUMENT;
    }
    let boxed = bytes.into_boxed_slice();
    // SAFETY: `output` was checked for null and is exclusively owned by the
    // caller for the duration of this operation.
    unsafe {
        if boxed.is_empty() {
            (*output).data = std::ptr::null_mut();
            (*output).len = 0;
        } else {
            (*output).len = boxed.len();
            (*output).data = Box::into_raw(boxed) as *mut u8;
        }
    }
    FFI_OK
}

/// Write a small, structured error payload while returning `FFI_ERR`.
///
/// # Safety
///
/// `output` follows the same requirements as [`ffi_write`].
pub unsafe fn ffi_write_error(output: *mut FfiBuffer, error: impl std::fmt::Display) -> i32 {
    if output.is_null() {
        return FFI_INVALID_ARGUMENT;
    }
    if unsafe { !(*output).data.is_null() || (*output).len != 0 } {
        return FFI_INVALID_ARGUMENT;
    }
    let payload = serde_json::json!({
        "ok": false,
        "error": error.to_string(),
    });
    let bytes = serde_json::to_vec(&payload).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
    let _ = unsafe { ffi_write(output, bytes) };
    FFI_ERR
}

/// Free a buffer previously returned by [`ffi_write`].
///
/// # Safety
///
/// `buffer` must be null or point to a buffer previously initialized by
/// [`ffi_write`] and not already released.
pub unsafe fn ffi_buffer_free(buffer: *mut FfiBuffer) {
    if buffer.is_null() {
        return;
    }
    // SAFETY: the pointer and length were produced by `ffi_write`; converting
    // the allocation back into a boxed slice runs its allocator exactly once.
    unsafe {
        let data = (*buffer).data;
        let len = (*buffer).len;
        if !data.is_null() {
            let slice = std::ptr::slice_from_raw_parts_mut(data, len);
            drop(Box::from_raw(slice));
        }
        (*buffer) = FfiBuffer::empty();
    }
}

#[derive(Debug, Error)]
pub enum HostSessionError {
    #[error("host session has no loaded manifest")]
    NotLoaded,
    #[error("host session has no committed render frame")]
    NoRenderFrame,
    #[error("session construction failed: {0}")]
    Session(#[from] SessionError),
    #[error("bridge envelope JSON is invalid: {0}")]
    EnvelopeJson(#[from] serde_json::Error),
    #[error("bridge batch is invalid: {0}")]
    BridgeBatch(#[from] BridgeError),
    #[error("host renderer initialization failed: {0}")]
    Render(#[from] RenderError),
}

/// A host-owned runtime handle.
///
/// `Session` remains the sole owner of AppService, View and Renderer state;
/// this wrapper only owns its lifecycle and translates the stable JSON bridge
/// representation used by platform bindings.  It is intentionally not
/// `Send`/`Sync` by adding a marker, because JavaScript engines and renderers
/// are thread-affine unless a host explicitly supplies a proxy.
#[derive(Debug, Default)]
pub struct HostSession {
    session: Option<Session>,
    _thread_affinity: PhantomData<*mut ()>,
}

