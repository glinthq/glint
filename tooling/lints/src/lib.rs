//! Lints that catch GPUI mistakes in Glint.
//!
//! Taken from Zed's `tooling/lints` (Apache-2.0, Copyright Zed Industries, Inc.; see
//! `LICENSE-APACHE` and Glint's `NOTICE`) and trimmed to five lints: `notify_in_render`,
//! `entity_update_in_render`, `blocking_io_on_foreground`, `owned_string_into_shared` and
//! `async_block_without_await`, all at `deny`. Glint's other changes are listed in this folder's
//! README.md: the newer nightly, `async_block_without_await` leaving GPUI's background executor
//! alone, the `gpui-pre` name of GPUI's shared string, and a UI test for `notify_in_render`.

#![feature(rustc_private)]
// rustc's `declare_lint!` fills the remaining `Lint` fields with `..` defaults.
#![feature(default_field_values)]
#![warn(unused_extern_crates)]

extern crate rustc_ast;
extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;

use clippy_utils::diagnostics::span_lint_and_help;
use clippy_utils::is_def_id_trait_method;
use rustc_hir::intravisit::{Visitor, walk_expr};
use rustc_hir::{
    Closure, ClosureKind, CoroutineDesugaring, CoroutineKind, CoroutineSource, Expr, ExprKind,
    YieldSource,
};
use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::hir::nested_filter;

mod blocking_io_on_foreground;
mod entity_update_in_render;
mod notify_in_render;
mod owned_string_into_shared;
mod render_helpers;

use blocking_io_on_foreground::BLOCKING_IO_ON_FOREGROUND;
use entity_update_in_render::ENTITY_UPDATE_IN_RENDER;
use notify_in_render::NOTIFY_IN_RENDER;
use owned_string_into_shared::OWNED_STRING_INTO_SHARED;

// ---------------------------------------------------------------------------
// Boilerplate: export the dylint ABI version symbol.
// ---------------------------------------------------------------------------
dylint_linting::dylint_library!();

// ---------------------------------------------------------------------------
// Registration: a single entry point that hands the lints to the compiler.
// ---------------------------------------------------------------------------
#[allow(clippy::no_mangle_with_rust_abi)]
#[unsafe(no_mangle)]
pub fn register_lints(sess: &rustc_session::Session, lint_store: &mut rustc_lint::LintStore) {
    dylint_linting::init_config(sess);
    lint_store.register_lints(&[
        ASYNC_BLOCK_WITHOUT_AWAIT,
        BLOCKING_IO_ON_FOREGROUND,
        ENTITY_UPDATE_IN_RENDER,
        NOTIFY_IN_RENDER,
        OWNED_STRING_INTO_SHARED,
    ]);
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(AsyncBlockWithoutAwait)));
    lint_store.register_late_lint_pass(Box::new(|_| {
        Box::new(blocking_io_on_foreground::BlockingIoOnForeground)
    }));
    lint_store.register_late_lint_pass(Box::new(|_| {
        Box::new(entity_update_in_render::EntityUpdateInRender)
    }));
    lint_store.register_late_lint_pass(Box::new(|_| Box::new(notify_in_render::NotifyInRender)));
    lint_store.register_late_lint_pass(Box::new(|_| {
        Box::new(owned_string_into_shared::OwnedStringIntoShared)
    }));
}

// ===========================================================================
// ASYNC_BLOCK_WITHOUT_AWAIT
// ===========================================================================

rustc_lint::declare_lint! {
    /// ### What it does
    ///
    /// Flags `async { … }` and `async move { … }` blocks whose body contains
    /// no `.await` expression at their own nesting level.
    ///
    /// ### Why is this bad?
    ///
    /// An async block without an `.await` wraps synchronous code in a `Future`
    /// state machine for no benefit. The state machine adds binary size, and
    /// the indirection may hide the fact that the code never actually yields.
    /// Either the `async` should be removed (the code is synchronous), or a
    /// missing `.await` is a bug.
    ///
    /// ### Example
    ///
    /// ```ignore
    /// let future = async { compute_something() };
    /// ```
    ///
    /// Use instead:
    ///
    /// ```ignore
    /// let value = compute_something();
    /// ```
    pub ASYNC_BLOCK_WITHOUT_AWAIT,
    Deny,
    "`async` block that contains no `.await` expression"
}

rustc_lint::declare_lint_pass!(AsyncBlockWithoutAwait => [ASYNC_BLOCK_WITHOUT_AWAIT]);

impl<'tcx> LateLintPass<'tcx> for AsyncBlockWithoutAwait {
    fn check_expr(&mut self, cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) {
        if expr.span.from_expansion() {
            return;
        }

        // Match only async blocks — not async function bodies or async closures.
        let ExprKind::Closure(Closure {
            kind:
                ClosureKind::Coroutine(CoroutineKind::Desugared(
                    CoroutineDesugaring::Async,
                    CoroutineSource::Block,
                )),
            body,
            ..
        }) = &expr.kind
        else {
            return;
        };

        // Trait impls are constrained by the trait's signature. If the trait
        // requires a method that returns a future, the implementor must produce
        // an async block even when their implementation has nothing to await.
        let enclosing_body_owner = cx.tcx.hir_enclosing_body_owner(expr.hir_id);
        if is_def_id_trait_method(cx, enclosing_body_owner) {
            return;
        }

        // Glint: GPUI's background executor takes a future, so moving blocking work off the main thread
        // reads `cx.background_spawn(async move { read_file() })`. The block exists because
        // the executor asks for it, and there is nothing to await inside.
        if is_argument_of_gpui_call(cx, expr) {
            return;
        }

        let body = cx.tcx.hir_body(*body);
        let mut visitor = AwaitVisitor {
            cx,
            found_await: false,
            async_depth: 0,
        };
        walk_expr(&mut visitor, body.value);

        if !visitor.found_await {
            span_lint_and_help(
                cx,
                ASYNC_BLOCK_WITHOUT_AWAIT,
                expr.span,
                "this `async` block contains no `.await`",
                None,
                "consider removing the `async` block or adding the missing `.await`",
            );
        }
    }
}

/// True when `expr` is passed to GPUI's background executor (`App::background_spawn`,
/// `BackgroundExecutor::spawn`): either directly, or as the value
/// of a block argument that first clones what the future takes (`spawn({ let a = a.clone();
/// async move { .. } })`).
fn is_argument_of_gpui_call<'tcx>(cx: &LateContext<'tcx>, expr: &'tcx Expr<'tcx>) -> bool {
    let mut expr = expr;
    let parent = loop {
        match cx.tcx.parent_hir_node(expr.hir_id) {
            rustc_hir::Node::Block(block)
                if block.expr.is_some_and(|tail| tail.hir_id == expr.hir_id) =>
            {
                let rustc_hir::Node::Expr(outer) = cx.tcx.parent_hir_node(block.hir_id) else {
                    return false;
                };
                if !matches!(outer.kind, ExprKind::Block(..)) {
                    return false;
                }
                expr = outer;
            }
            rustc_hir::Node::Expr(parent) => break parent,
            _ => return false,
        }
    };
    let callee = match parent.kind {
        ExprKind::MethodCall(_, _, args, _) if args.iter().any(|arg| arg.hir_id == expr.hir_id) => {
            cx.typeck_results().type_dependent_def_id(parent.hir_id)
        }
        ExprKind::Call(func, args) if args.iter().any(|arg| arg.hir_id == expr.hir_id) => {
            match func.kind {
                ExprKind::Path(ref qpath) => cx.qpath_res(qpath, func.hir_id).opt_def_id(),
                _ => None,
            }
        }
        _ => None,
    };
    callee.is_some_and(|def_id| is_gpui_background_spawn(cx, def_id))
}

/// True for GPUI's ways to run a future on a background thread: `background_spawn` (on `App`,
/// `Context`, `AsyncApp` and the like) and `BackgroundExecutor::spawn*`. The foreground
/// executor's `spawn` is left out on purpose: a future there runs on the main thread.
fn is_gpui_background_spawn(cx: &LateContext<'_>, def_id: rustc_hir::def_id::DefId) -> bool {
    let tcx = cx.tcx;
    if tcx.crate_name(def_id.krate).as_str() != "gpui" {
        return false;
    }
    let name = tcx.item_name(def_id);
    if name.as_str() == "background_spawn" {
        return true;
    }
    name.as_str().starts_with("spawn")
        && tcx.impl_of_assoc(def_id).is_some_and(|impl_id| {
            tcx.type_of(impl_id)
                .skip_binder()
                .ty_adt_def()
                .is_some_and(|adt| tcx.item_name(adt.did()).as_str() == "BackgroundExecutor")
        })
}

/// Walks the body of an async block looking for `.await` expressions. Tracks
/// nesting depth so that an `.await` inside a *nested* async block is not
/// attributed to the *outer* block.
struct AwaitVisitor<'a, 'tcx> {
    cx: &'a LateContext<'tcx>,
    found_await: bool,
    async_depth: usize,
}

impl<'tcx> Visitor<'tcx> for AwaitVisitor<'_, 'tcx> {
    type NestedFilter = nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> Self::MaybeTyCtxt {
        self.cx.tcx
    }

    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let ExprKind::Yield(_, YieldSource::Await { .. }) = expr.kind {
            if self.async_depth == 0 {
                self.found_await = true;
                return;
            }
        }

        let is_nested_async_block = matches!(
            expr.kind,
            ExprKind::Closure(Closure {
                kind: ClosureKind::Coroutine(CoroutineKind::Desugared(
                    CoroutineDesugaring::Async,
                    _
                )),
                ..
            })
        );

        if is_nested_async_block {
            self.async_depth += 1;
        }

        walk_expr(self, expr);

        if is_nested_async_block {
            self.async_depth -= 1;
        }
    }
}

// ===========================================================================
// Tests
// ===========================================================================

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;

    /// Build the test-fixture `gpui` crate and return rustc flags that make
    /// it available to standalone UI test files via `extern crate gpui`.
    ///
    /// Glint: newer Cargo keeps each crate's output in its own folder under
    /// `target/debug/build/` instead of `target/debug/deps/`, so the rlibs are
    /// found from Cargo's JSON messages rather than from fixed paths.
    fn gpui_fixture_rustc_flags() -> Vec<String> {
        let fixture_dir: PathBuf = [env!("CARGO_MANIFEST_DIR"), "test_fixture"]
            .iter()
            .collect();

        let output = Command::new("cargo")
            .args(["build", "--package", "gpui", "--message-format=json"])
            .current_dir(&fixture_dir)
            .output()
            .expect("failed to run cargo build for gpui fixture");
        assert!(output.status.success(), "gpui fixture build failed");

        let messages = String::from_utf8_lossy(&output.stdout);
        let artifacts: Vec<PathBuf> = messages
            .lines()
            .filter(|line| line.contains("\"reason\":\"compiler-artifact\""))
            .flat_map(|line| line.split('"'))
            .filter(|piece| piece.ends_with(".rmeta"))
            .map(PathBuf::from)
            .collect();
        let gpui = artifacts
            .iter()
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("libgpui-") || name == "libgpui.rmeta")
            })
            .expect("the gpui fixture produced no .rmeta");

        let mut flags = vec![
            "--edition=2021".to_string(),
            format!("--extern=gpui={}", gpui.display()),
        ];
        for artifact in &artifacts {
            if let Some(dir) = artifact.parent() {
                flags.push(format!("-Ldependency={}", dir.display()));
            }
        }
        flags
    }

    #[test]
    fn ui() {
        let flags = gpui_fixture_rustc_flags();
        dylint_testing::ui::Test::src_base(env!("CARGO_PKG_NAME"), "ui")
            .rustc_flags(flags)
            .run();
    }
}
