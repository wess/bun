//! # bun_embed — libloaf
//!
//! The embeddable C ABI over Bun's runtime. This crate compiles to
//! `libloaf.a` / `libloaf.{so,dylib}` and is what the Rust crates `loaf` and
//! `loaf-sys` (github.com/wess/loaf) link against to embed Bun the way mlua
//! embeds Lua.
//!
//! The ABI contract is documented in `include/loaf.h`. Each `loaf_*` function
//! below maps onto `bun_jsc` / `bun_runtime`. Lines tagged `NOTE:` (mostly in
//! `support.rs` / `eval.rs`) touch a Bun symbol whose exact name may need a
//! small adjustment against a given Bun revision.
#![allow(clippy::missing_safety_doc)]

use core::ffi::{c_char, c_void};

mod eval;
mod hostfn;
mod support;

use support::Runtime;

// ---- C ABI types (mirror include/loaf.h and loaf-sys) --------------------

pub const LOAF_ABI_VERSION: u32 = 1;

#[repr(C)]
pub struct LoafRuntime {
    _private: [u8; 0],
}
#[repr(C)]
pub struct LoafValue {
    _private: [u8; 0],
}

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoafStatus {
    Ok = 0,
    Exception = 1,
    Syntax = 2,
    Type = 3,
    Utf8 = 4,
    Internal = 5,
}

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoafType {
    Undefined = 0,
    Null = 1,
    Boolean = 2,
    Number = 3,
    String = 4,
    Symbol = 5,
    Object = 6,
    Array = 7,
    Function = 8,
    Promise = 9,
    BigInt = 10,
    Other = 11,
}

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoafLang {
    Js = 0,
    Ts = 1,
    Jsx = 2,
    Tsx = 3,
}

#[repr(i32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoafModuleKind {
    Script = 0,
    Module = 1,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LoafRuntimeOptions {
    pub install_bun_globals: i32,
    pub install_console: i32,
    pub heap_size_hint: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LoafEvalOptions {
    pub lang: LoafLang,
    pub module: LoafModuleKind,
    pub filename: *const c_char,
    pub filename_len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LoafBytes {
    pub ptr: *const u8,
    pub len: usize,
}

pub type LoafHostFn = unsafe extern "C" fn(
    *mut LoafRuntime,
    *mut c_void,
    *mut LoafValue,
    *const *mut LoafValue,
    usize,
    *mut *mut LoafValue,
) -> LoafStatus;

pub type LoafFinalizer = unsafe extern "C" fn(*mut c_void);

// Internal helpers to move between the opaque C pointer and our Runtime.
#[inline]
unsafe fn rt<'a>(p: *mut LoafRuntime) -> &'a Runtime {
    &*(p as *mut Runtime)
}

// ---- lifecycle -----------------------------------------------------------

#[no_mangle]
pub extern "C" fn loaf_abi_version() -> u32 {
    LOAF_ABI_VERSION
}

#[no_mangle]
pub unsafe extern "C" fn loaf_runtime_new(opts: *const LoafRuntimeOptions) -> *mut LoafRuntime {
    Runtime::create(opts) as *mut LoafRuntime
}

#[no_mangle]
pub unsafe extern "C" fn loaf_runtime_free(p: *mut LoafRuntime) {
    if !p.is_null() {
        drop(Box::from_raw(p as *mut Runtime));
    }
}

#[no_mangle]
pub unsafe extern "C" fn loaf_globals(p: *mut LoafRuntime) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| support::wrap(global, global.to_js_value()))
}

// ---- value lifetime ------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_value_free(v: *mut LoafValue) {
    support::free(v);
}

#[no_mangle]
pub unsafe extern "C" fn loaf_value_dup(p: *mut LoafRuntime, v: *mut LoafValue) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| support::wrap(global, support::unwrap(v)))
}

#[no_mangle]
pub unsafe extern "C" fn loaf_value_type(p: *mut LoafRuntime, v: *mut LoafValue) -> LoafType {
    let r = rt(p);
    r.enter(|global| support::type_of(global, support::unwrap(v)))
}

#[no_mangle]
pub unsafe extern "C" fn loaf_value_strict_equals(
    p: *mut LoafRuntime,
    a: *mut LoafValue,
    b: *mut LoafValue,
) -> i32 {
    let r = rt(p);
    r.enter(|global| {
        // NOTE: strict (===) comparison.
        support::unwrap(a).strict_equals(global, support::unwrap(b)) as i32
    })
}

// ---- primitive constructors ---------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_undefined(p: *mut LoafRuntime) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| support::wrap(global, bun_jsc::JSValue::UNDEFINED))
}

#[no_mangle]
pub unsafe extern "C" fn loaf_null(p: *mut LoafRuntime) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| support::wrap(global, bun_jsc::JSValue::NULL))
}

#[no_mangle]
pub unsafe extern "C" fn loaf_boolean(p: *mut LoafRuntime, b: i32) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| support::wrap(global, bun_jsc::JSValue::js_boolean(b != 0)))
}

#[no_mangle]
pub unsafe extern "C" fn loaf_number(p: *mut LoafRuntime, n: f64) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| support::wrap(global, bun_jsc::JSValue::js_number(n)))
}

#[no_mangle]
pub unsafe extern "C" fn loaf_string(
    p: *mut LoafRuntime,
    utf8: *const c_char,
    len: usize,
) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| {
        let v = support::make_string(global, utf8 as *const u8, len);
        support::wrap(global, v)
    })
}

// ---- primitive accessors -------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_truthy(p: *mut LoafRuntime, v: *mut LoafValue) -> i32 {
    let r = rt(p);
    r.enter(|_| support::unwrap(v).to_boolean() as i32)
}

#[no_mangle]
pub unsafe extern "C" fn loaf_get_number(
    p: *mut LoafRuntime,
    v: *mut LoafValue,
    out: *mut f64,
) -> i32 {
    let r = rt(p);
    r.enter(|_| {
        let val = support::unwrap(v);
        if val.is_number() {
            *out = val.as_number();
            1
        } else {
            0
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_get_string(
    p: *mut LoafRuntime,
    v: *mut LoafValue,
    out: *mut LoafBytes,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| support::read_string(global, support::unwrap(v), out))
}

#[no_mangle]
pub unsafe extern "C" fn loaf_bytes_free(bytes: LoafBytes) {
    support::free_bytes(bytes);
}

// ---- objects -------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_object_new(p: *mut LoafRuntime) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| {
        // NOTE: create an empty plain object.
        support::wrap(global, bun_jsc::JSValue::create_empty_object(global, 0))
    })
}

unsafe fn key_slice<'a>(key: *const c_char, klen: usize) -> &'a [u8] {
    if key.is_null() || klen == 0 {
        &[]
    } else {
        core::slice::from_raw_parts(key as *const u8, klen)
    }
}

#[no_mangle]
pub unsafe extern "C" fn loaf_object_get(
    p: *mut LoafRuntime,
    obj: *mut LoafValue,
    key: *const c_char,
    klen: usize,
    out: *mut *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        let value = support::unwrap(obj).get(global, key_slice(key, klen));
        // NOTE: `get` returns JsResult<JSValue>.
        match value {
            Ok(v) => {
                *out = support::wrap(global, v);
                LoafStatus::Ok
            }
            Err(_) => r.throw_pending(global),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_object_set(
    p: *mut LoafRuntime,
    obj: *mut LoafValue,
    key: *const c_char,
    klen: usize,
    val: *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        match support::unwrap(obj).put(global, key_slice(key, klen), support::unwrap(val)) {
            Ok(()) => LoafStatus::Ok,
            Err(_) => r.throw_pending(global),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_object_delete(
    p: *mut LoafRuntime,
    obj: *mut LoafValue,
    key: *const c_char,
    klen: usize,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        // NOTE: delete own property.
        match support::unwrap(obj).delete_property(global, key_slice(key, klen)) {
            Ok(_) => LoafStatus::Ok,
            Err(_) => r.throw_pending(global),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_object_has(
    p: *mut LoafRuntime,
    obj: *mut LoafValue,
    key: *const c_char,
    klen: usize,
    out: *mut i32,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        match support::unwrap(obj).has_property(global, key_slice(key, klen)) {
            Ok(has) => {
                *out = has as i32;
                LoafStatus::Ok
            }
            Err(_) => r.throw_pending(global),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_object_keys(
    p: *mut LoafRuntime,
    obj: *mut LoafValue,
    out_array: *mut *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        // NOTE: Object.keys(obj) as a JS array of own enumerable string keys.
        match support::unwrap(obj).own_property_keys(global) {
            Ok(arr) => {
                *out_array = support::wrap(global, arr);
                LoafStatus::Ok
            }
            Err(_) => r.throw_pending(global),
        }
    })
}

// ---- arrays --------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_array_new(p: *mut LoafRuntime) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| {
        let arr = bun_jsc::JSValue::create_empty_array(global, 0).unwrap_or(bun_jsc::JSValue::UNDEFINED);
        support::wrap(global, arr)
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_array_length(
    p: *mut LoafRuntime,
    arr: *mut LoafValue,
    out: *mut u32,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| match support::unwrap(arr).get_length(global) {
        Ok(len) => {
            *out = len as u32;
            LoafStatus::Ok
        }
        Err(_) => r.throw_pending(global),
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_array_get(
    p: *mut LoafRuntime,
    arr: *mut LoafValue,
    i: u32,
    out: *mut *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| match support::unwrap(arr).get_index(global, i) {
        Ok(v) => {
            *out = support::wrap(global, v);
            LoafStatus::Ok
        }
        Err(_) => r.throw_pending(global),
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_array_set(
    p: *mut LoafRuntime,
    arr: *mut LoafValue,
    i: u32,
    val: *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| match support::unwrap(arr).put_index(global, i, support::unwrap(val)) {
        Ok(_) => LoafStatus::Ok,
        Err(_) => r.throw_pending(global),
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_array_push(
    p: *mut LoafRuntime,
    arr: *mut LoafValue,
    val: *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        let a = support::unwrap(arr);
        let len = a.get_length(global).unwrap_or(0);
        match a.put_index(global, len as u32, support::unwrap(val)) {
            Ok(_) => LoafStatus::Ok,
            Err(_) => r.throw_pending(global),
        }
    })
}

// ---- functions -----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_function_new(
    p: *mut LoafRuntime,
    cb: LoafHostFn,
    userdata: *mut c_void,
    fin: Option<LoafFinalizer>,
) -> *mut LoafValue {
    let r = rt(p);
    let closure = Box::new(support::HostClosure {
        rt: p as *mut Runtime,
        cb,
        userdata,
        finalizer: fin,
    });
    let data = r.register_closure(closure);
    r.enter(|global| {
        // NOTE: bind the trampoline JsHostFn with our data pointer.
        let f = bun_jsc::host_fn::new_function_with_data(
            global,
            None,
            0,
            hostfn::trampoline_ptr(),
            data as *mut c_void,
        );
        support::wrap(global, f)
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_call(
    p: *mut LoafRuntime,
    f: *mut LoafValue,
    this_val: *mut LoafValue,
    argv: *const *mut LoafValue,
    argc: usize,
    out_ret: *mut *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        let args: Vec<bun_jsc::JSValue> = (0..argc)
            .map(|i| support::unwrap(*argv.add(i)))
            .collect();
        match support::unwrap(f).call(global, support::unwrap(this_val), &args) {
            Ok(v) => {
                *out_ret = support::wrap(global, v);
                LoafStatus::Ok
            }
            Err(_) => r.throw_pending(global),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn loaf_construct(
    p: *mut LoafRuntime,
    f: *mut LoafValue,
    argv: *const *mut LoafValue,
    argc: usize,
    out_ret: *mut *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        let args: Vec<bun_jsc::JSValue> = (0..argc)
            .map(|i| support::unwrap(*argv.add(i)))
            .collect();
        // NOTE: `new f(...args)`.
        match support::unwrap(f).construct(global, &args) {
            Ok(v) => {
                *out_ret = support::wrap(global, v);
                LoafStatus::Ok
            }
            Err(_) => r.throw_pending(global),
        }
    })
}

// ---- eval ----------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_eval(
    p: *mut LoafRuntime,
    src: *const c_char,
    srclen: usize,
    opts: *const LoafEvalOptions,
    out_ret: *mut *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    let bytes = if src.is_null() || srclen == 0 {
        &[][..]
    } else {
        core::slice::from_raw_parts(src as *const u8, srclen)
    };
    let default = LoafEvalOptions {
        lang: LoafLang::Js,
        module: LoafModuleKind::Script,
        filename: core::ptr::null(),
        filename_len: 0,
    };
    let opts = if opts.is_null() { &default } else { &*opts };
    eval::run(r, bytes, opts, out_ret)
}

// ---- promises / event loop ----------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_run_event_loop(p: *mut LoafRuntime) {
    let r = rt(p);
    let vm = &mut *r.vm;
    // NOTE: mirrors bun's Run::start drain loop.
    while vm.is_event_loop_alive() {
        vm.tick();
        vm.auto_tick_active();
    }
}

#[no_mangle]
pub unsafe extern "C" fn loaf_tick(p: *mut LoafRuntime) -> i32 {
    let r = rt(p);
    let vm = &mut *r.vm;
    vm.tick();
    vm.auto_tick_active();
    vm.is_event_loop_alive() as i32
}

#[no_mangle]
pub unsafe extern "C" fn loaf_is_promise(p: *mut LoafRuntime, v: *mut LoafValue) -> i32 {
    let r = rt(p);
    r.enter(|global| support::is_promise(global, support::unwrap(v)) as i32)
}

#[no_mangle]
pub unsafe extern "C" fn loaf_await(
    p: *mut LoafRuntime,
    promise: *mut LoafValue,
    out_ret: *mut *mut LoafValue,
) -> LoafStatus {
    let r = rt(p);
    let value = support::unwrap(promise);
    let jsp = match bun_jsc::JSPromise::from_value(value) {
        Some(pr) => pr,
        None => {
            // Not a promise: return it unchanged.
            return r.enter(|global| {
                *out_ret = support::wrap(global, value);
                LoafStatus::Ok
            });
        }
    };
    // Drive the loop until settled, then read the result.
    let vm = &mut *r.vm;
    // NOTE: AnyPromise wrapper + wait_for_promise + unwrap mode.
    vm.event_loop_mut().wait_for_promise(bun_jsc::AnyPromise::Normal(jsp));
    r.enter(|global| {
        match jsp.unwrap(vm.jsc_vm(), bun_jsc::UnwrapMode::MarkHandled) {
            bun_jsc::Unwrapped::Fulfilled(val) => {
                *out_ret = support::wrap(global, val);
                LoafStatus::Ok
            }
            bun_jsc::Unwrapped::Rejected(err) => {
                r.set_pending(global, err);
                LoafStatus::Exception
            }
            bun_jsc::Unwrapped::Pending => LoafStatus::Internal,
        }
    })
}

// ---- exceptions ----------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn loaf_take_pending_exception(p: *mut LoafRuntime) -> *mut LoafValue {
    let r = rt(p);
    r.enter(|global| r.take_pending(global))
}

#[no_mangle]
pub unsafe extern "C" fn loaf_exception_message(
    p: *mut LoafRuntime,
    err: *mut LoafValue,
    out: *mut LoafBytes,
) -> LoafStatus {
    let r = rt(p);
    r.enter(|global| {
        // Format the error as "message\n stack" when available, else String(err).
        let value = support::unwrap(err);
        // NOTE: reuse read_string on the coerced string form.
        let text = value.to_bun_string(global);
        match text {
            Ok(s) => {
                let bytes: Vec<u8> = s.to_utf8().into_owned();
                let boxed = bytes.into_boxed_slice();
                let len = boxed.len();
                *out = LoafBytes {
                    ptr: Box::into_raw(boxed) as *const u8,
                    len,
                };
                LoafStatus::Ok
            }
            Err(_) => LoafStatus::Internal,
        }
    })
}
