//! Bridge a C `LoafHostFn` callback to a JavaScriptCore host function.
//!
//! A single macro-generated trampoline reads the per-function data pointer (a
//! boxed [`HostClosure`]), materializes `this` + arguments as handles, invokes
//! the C callback, and converts the result back into a JS value or a throw.

use bun_jsc::{self as jsc, CallFrame, JSGlobalObject, JSValue, JsResult};

use crate::support::{self, HostClosure};
use crate::{LoafStatus, LoafValue};

/// Retrieve the data pointer attached by `new_function_with_data`.
///
/// NOTE: exact accessor depends on how the data is stored on the function
/// object in the target Bun revision (callee internal field / runtime-function
/// data slot).
fn closure_ptr(cf: &CallFrame) -> *mut HostClosure {
    jsc::host_fn::function_data(cf) as *mut HostClosure
}

#[bun_jsc::host_fn]
pub fn loaf_trampoline(global: &JSGlobalObject, cf: &CallFrame) -> JsResult<JSValue> {
    let data = closure_ptr(cf);
    if data.is_null() {
        return Ok(JSValue::UNDEFINED);
    }
    let closure = unsafe { &*data };

    // Borrowed handles for `this` and each argument.
    let this_h = support::wrap(global, cf.this());
    let argv: Vec<*mut LoafValue> = cf
        .arguments()
        .iter()
        .map(|v| support::wrap(global, *v))
        .collect();

    let mut out: *mut LoafValue = core::ptr::null_mut();
    let status = unsafe {
        (closure.cb)(
            closure.rt as *mut crate::LoafRuntime,
            closure.userdata,
            this_h,
            argv.as_ptr(),
            argv.len(),
            &mut out,
        )
    };

    // Release the handles we created for the call.
    unsafe {
        support::free(this_h);
        for h in &argv {
            support::free(*h);
        }
    }

    match status {
        LoafStatus::Ok => {
            let ret = if out.is_null() {
                JSValue::UNDEFINED
            } else {
                let v = unsafe { support::unwrap(out) };
                unsafe { support::free(out) };
                v
            };
            Ok(ret)
        }
        _ => {
            // On non-OK, `out` carries the value to throw (a string or Error).
            let thrown = if out.is_null() {
                JSValue::UNDEFINED
            } else {
                let v = unsafe { support::unwrap(out) };
                unsafe { support::free(out) };
                v
            };
            Err(global.throw_value(thrown))
        }
    }
}

/// The `JsHostFn` pointer the `#[host_fn]` macro generated for the trampoline.
pub fn trampoline_ptr() -> jsc::JsHostFn {
    // NOTE: the macro emits `__jsc_host_<name>` alongside the fn.
    loaf_trampoline::__jsc_host_loaf_trampoline
}
