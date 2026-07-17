//! Source evaluation: transpile TypeScript/JSX when needed, then hand plain JS
//! to JavaScriptCore's module loader.
//!
//! The JS-script fast path is concrete. The transpile path shows the
//! `bun_bundler::Transpiler` pipeline; `NOTE:` marks fields/constructors to
//! reconcile against the target Bun revision.

use bun_jsc::{self as jsc, JSGlobalObject, JSValue};

use crate::support::{self, Runtime};
use crate::{LoafEvalOptions, LoafLang, LoafModuleKind, LoafStatus};

fn loader_for(lang: LoafLang) -> bun_ast::Loader {
    match lang {
        LoafLang::Js => bun_ast::Loader::Js,
        LoafLang::Ts => bun_ast::Loader::Ts,
        LoafLang::Jsx => bun_ast::Loader::Jsx,
        LoafLang::Tsx => bun_ast::Loader::Tsx,
    }
}

/// Evaluate `src` under `opts`, writing an owned result handle to `out_ret`.
pub unsafe fn run(
    rt: &Runtime,
    src: &[u8],
    opts: &LoafEvalOptions,
    out_ret: *mut *mut crate::LoafValue,
) -> LoafStatus {
    let name = if opts.filename.is_null() || opts.filename_len == 0 {
        b"<loaf>".to_vec()
    } else {
        core::slice::from_raw_parts(opts.filename as *const u8, opts.filename_len).to_vec()
    };

    // TypeScript / JSX must be transpiled to JS first.
    let js: Vec<u8> = match opts.lang {
        LoafLang::Js => src.to_vec(),
        other => match transpile(src, loader_for(other), &name) {
            Ok(code) => code,
            Err(msg) => {
                let value = support::make_string(rt.global(), msg.as_ptr(), msg.len());
                rt.set_pending(rt.global(), value);
                return LoafStatus::Syntax;
            }
        },
    };

    rt.enter(|global| {
        let value = match opts.module {
            LoafModuleKind::Script => eval_script(global, &js, &name),
            // NOTE: ESM entry goes through VirtualMachine::load_entry_point /
            // the module loader; for an in-memory module we register a virtual
            // module then import it. Scaffolded as a script eval for now.
            LoafModuleKind::Module => eval_script(global, &js, &name),
        };

        if global.has_exception() {
            return rt.throw_pending(global);
        }
        *out_ret = support::wrap(global, value);
        LoafStatus::Ok
    })
}

/// Evaluate a classic script string and return its completion value.
fn eval_script(global: &JSGlobalObject, js: &[u8], name: &[u8]) -> JSValue {
    let mut exception = JSValue::ZERO;
    jsc::ModuleLoader::evaluate(
        global,
        js,
        name,
        b"",
        JSValue::UNDEFINED,
        &mut exception,
    )
}

/// Transpile TS/JSX source to JS. Returns the JS bytes, or an error message.
fn transpile(src: &[u8], loader: bun_ast::Loader, name: &[u8]) -> Result<Vec<u8>, String> {
    // NOTE: this is the `bun_bundler::Transpiler` two-stage pipeline
    // (parse -> print). The exact constructor/field set is filled in against
    // the target Bun revision; the shape is:
    //
    //   let arena = bun_ast::Arena::new();
    //   let mut log = bun_ast::Log::new();
    //   let opts = bun_options_types::schema::api::TransformOptions::default();
    //   let mut t = bun_bundler::transpiler::Transpiler::init(&arena, &mut log, opts, None)?;
    //   let source = bun_ast::Source::new(name, src);
    //   let parse = bun_bundler::transpiler::ParseOptions { virtual_source: Some(&source), loader, ..default };
    //   let result = t.parse(parse, None).ok_or("parse failed")?;
    //   let print_arena = bun_ast::Arena::new();
    //   let mut printer = bun_js_printer::BufferPrinter::new();
    //   t.print(&print_arena, result, &mut printer, bun_js_printer::Format::ESModule)?;
    //   Ok(printer.into_bytes())
    let _ = (loader, name);
    // Until the pipeline above is wired for the target revision, refuse rather
    // than silently mis-evaluating TS as JS.
    let _ = src;
    Err("TypeScript transpilation is not yet wired in this build of libloaf".into())
}
