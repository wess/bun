//! Runtime lifecycle, GC-rooted value handles, the API-lock helper, and
//! exception plumbing that the C ABI in `lib.rs` is built on.
//!
//! Identifiers here come from `bun_jsc` / `bun_runtime` as of the Rust rewrite.
//! Lines marked `NOTE:` touch a `bun_jsc` symbol whose exact name or shape may
//! need a small adjustment when building against a specific Bun revision; the
//! surrounding logic is what matters.

use core::cell::RefCell;
use core::ptr;

use bun_jsc::{self as jsc, JSGlobalObject, JSValue, VirtualMachine};

use crate::{LoafBytes, LoafRuntimeOptions, LoafStatus, LoafType, LoafValue};

/// One-time, process-wide initialization (JSC, AST store, allocator, crash
/// handler) — the subset of `bun_bin::main`'s boot that a library needs.
fn ensure_process_init() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        bun_core::init_argv();
        let _ = bun_crash_handler::init();
        bun_runtime::allocators::register_safety_vtables();
        jsc::initialize(/* eval_mode = */ true);
        bun_ast::initialize_store();
    });
}

/// Everything needed to invoke one host callback. Owned by the [`Runtime`] and
/// finalized when the runtime is torn down (so a JS-registered Rust closure
/// lives exactly as long as the runtime).
pub struct HostClosure {
    pub rt: *mut Runtime,
    pub cb: crate::LoafHostFn,
    pub userdata: *mut core::ffi::c_void,
    pub finalizer: Option<crate::LoafFinalizer>,
}

impl Drop for HostClosure {
    fn drop(&mut self) {
        if let Some(fin) = self.finalizer {
            unsafe { fin(self.userdata) };
        }
    }
}

/// The embed-layer runtime: a Bun VM plus a slot for the pending exception and
/// the closures backing host functions.
pub struct Runtime {
    pub vm: *mut VirtualMachine,
    pending: RefCell<Option<jsc::Strong>>,
    closures: RefCell<Vec<Box<HostClosure>>>,
}

impl Runtime {
    /// Create a runtime, or return null on failure.
    pub unsafe fn create(opts: *const LoafRuntimeOptions) -> *mut Runtime {
        let opts = if opts.is_null() {
            LoafRuntimeOptions {
                install_bun_globals: 1,
                install_console: 1,
                heap_size_hint: 0,
            }
        } else {
            *opts
        };

        ensure_process_init();

        // Bun installs all globals (Bun, fetch, console, timers) C++-side during
        // init; `mini_mode` selects the lighter global set.
        let init = jsc::VirtualMachineInitOptions {
            is_main_thread: true,
            eval_mode: true,
            mini_mode: opts.install_bun_globals == 0,
            ..Default::default()
        };

        match jsc::VirtualMachine::init(init) {
            Ok(vm) => Box::into_raw(Box::new(Runtime {
                vm,
                pending: RefCell::new(None),
                closures: RefCell::new(Vec::new()),
            })),
            Err(_) => ptr::null_mut(),
        }
    }

    /// Take ownership of a host closure and return a stable pointer to it to
    /// attach as the JS function's data.
    pub fn register_closure(&self, closure: Box<HostClosure>) -> *mut HostClosure {
        // The Box's heap allocation is stable across the move into the Vec.
        let ptr: *mut HostClosure = &*closure as *const HostClosure as *mut HostClosure;
        self.closures.borrow_mut().push(closure);
        ptr
    }

    #[inline]
    pub fn vmref(&self) -> &'static VirtualMachine {
        unsafe { &*self.vm }
    }

    #[inline]
    pub fn global(&self) -> &'static JSGlobalObject {
        self.vmref().global()
    }

    /// Run `f` while holding the JSC API lock — required for every VM touch.
    pub fn enter<R>(&self, f: impl FnOnce(&JSGlobalObject) -> R) -> R {
        let global = self.global();
        self.vmref().run_with_api_lock(|| f(global))
    }

    /// Record the pending JS exception (if any) and report it.
    pub fn throw_pending(&self, global: &JSGlobalObject) -> LoafStatus {
        if let Some(exc) = global.try_take_exception() {
            *self.pending.borrow_mut() = Some(jsc::Strong::create(global, exc));
        }
        LoafStatus::Exception
    }

    /// Move a value into the pending slot, to be thrown by a subsequent call.
    pub fn set_pending(&self, global: &JSGlobalObject, value: JSValue) {
        *self.pending.borrow_mut() = Some(jsc::Strong::create(global, value));
    }

    /// Take the pending exception as an owned handle (null if none).
    pub fn take_pending(&self, global: &JSGlobalObject) -> *mut LoafValue {
        match self.pending.borrow_mut().take() {
            Some(strong) => wrap(global, strong.get()),
            None => ptr::null_mut(),
        }
    }
}

/// A GC-rooted value handle handed across the C ABI as `*mut LoafValue`.
pub struct Handle(pub jsc::Strong);

/// Root `v` and box it into an opaque handle the caller owns.
pub fn wrap(global: &JSGlobalObject, v: JSValue) -> *mut LoafValue {
    // NOTE: `Strong::create(global, value)` roots `v` against the moving GC.
    let strong = jsc::Strong::create(global, v);
    Box::into_raw(Box::new(Handle(strong))) as *mut LoafValue
}

/// Read the JSValue behind a borrowed handle.
pub unsafe fn unwrap(h: *mut LoafValue) -> JSValue {
    if h.is_null() {
        return JSValue::UNDEFINED;
    }
    (*(h as *mut Handle)).0.get()
}

/// Release a handle's GC root.
pub unsafe fn free(h: *mut LoafValue) {
    if !h.is_null() {
        drop(Box::from_raw(h as *mut Handle));
    }
}

/// Map a JSValue to loaf's coarse type tag.
pub fn type_of(global: &JSGlobalObject, v: JSValue) -> LoafType {
    if v.is_undefined() {
        LoafType::Undefined
    } else if v.is_null() {
        LoafType::Null
    } else if v.is_boolean() {
        LoafType::Boolean
    } else if v.is_number() {
        LoafType::Number
    } else if v.is_string() {
        LoafType::String
    } else if v.is_callable(global) {
        LoafType::Function
    } else if v.is_array(global) {
        LoafType::Array
    } else if is_promise(global, v) {
        LoafType::Promise
    } else if v.is_object() {
        LoafType::Object
    } else {
        LoafType::Other
    }
}

/// Whether `v` is a native `Promise`.
pub fn is_promise(_global: &JSGlobalObject, v: JSValue) -> bool {
    // NOTE: `JSPromise::from_value`/`is_promise` — cast succeeds only for a
    // genuine promise object.
    jsc::JSPromise::from_value(v).is_some()
}

/// Copy a JS string into a heap buffer owned by libloaf (freed by
/// `loaf_bytes_free`).
pub unsafe fn read_string(
    global: &JSGlobalObject,
    v: JSValue,
    out: *mut LoafBytes,
) -> LoafStatus {
    match v.to_bun_string(global) {
        Ok(s) => {
            // NOTE: bun_core::String -> owned UTF-8 bytes.
            let bytes: Vec<u8> = s.to_utf8().into_owned();
            let boxed = bytes.into_boxed_slice();
            let len = boxed.len();
            let ptr = Box::into_raw(boxed) as *const u8;
            *out = LoafBytes { ptr, len };
            LoafStatus::Ok
        }
        Err(_) => LoafStatus::Exception,
    }
}

/// Free a buffer previously produced by [`read_string`].
pub unsafe fn free_bytes(bytes: LoafBytes) {
    if !bytes.ptr.is_null() && bytes.len != 0 {
        let slice = ptr::slice_from_raw_parts_mut(bytes.ptr as *mut u8, bytes.len);
        drop(Box::from_raw(slice));
    }
}

/// Build a JS string value from UTF-8 bytes.
pub unsafe fn make_string(global: &JSGlobalObject, utf8: *const u8, len: usize) -> JSValue {
    let bytes = if utf8.is_null() || len == 0 {
        &[][..]
    } else {
        core::slice::from_raw_parts(utf8, len)
    };
    // NOTE: creates a JS string, copying the bytes.
    jsc::bun_string_jsc::create_utf8_for_js(global, bytes).unwrap_or(JSValue::UNDEFINED)
}
