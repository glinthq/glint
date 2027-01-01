//! # glint-extension-api
//!
//! Write extensions for [Glint](https://tryglint.dev) in Rust. An extension's code is a
//! WebAssembly component built for Glint's extension API 0.1 (`glint:extension@0.1.0`,
//! in `wit/v0.1/extension.wit`), and Glint runs it in a sandbox: on its own thread, with
//! a time limit per call, 256 MB of memory, no network and no files but the project's,
//! when its manifest asks for them.
//!
//! The feature `v0_2` builds it for API 0.2 instead (`wit/v0.2/extension.wit`), for an
//! extension that shows files as pictures (`Extension::draw`). It needs Glint 0.12 or
//! newer, so an extension without a view keeps the default, which every Glint runs.
//!
//! Implement [`Extension`] for a type, register it, and build for `wasm32-wasip2`:
//!
//! ```ignore
//! use glint_extension_api::{Extension, Level, host};
//!
//! struct WordCount;
//!
//! impl Extension for WordCount {
//!     fn run_command(id: String, _args: String) -> Result<(), String> {
//!         let document = host::active_document().ok_or("no document is open")?;
//!         let words = document.text.split_whitespace().count();
//!         host::notify(Level::Info, &format!("{words} words"), &[]);
//!         Ok(())
//!     }
//! }
//!
//! glint_extension_api::register!(WordCount);
//! ```
//!
//! ```text
//! cargo build --release --target wasm32-wasip2
//! ```
//!
//! The crate is a `cdylib`; its `.wasm` in `target/wasm32-wasip2/release/` is the
//! component the manifest's `code.wasm` names. The registry builds it from your source
//! with its own pinned toolchain, so publish the source, never the `.wasm`.
//!
//! What the host does for an extension is in [`host`]: its settings, its downloads,
//! finding a program it declares, reading the project's files, the active document,
//! edits, notifications and pick lists. Printing goes to the extension's log in Glint.

// The generated code and the `register!` macro name this crate by its own name, so the
// paths work both here and in the extension that calls the macro.
extern crate self as glint_extension_api;

#[doc(hidden)]
pub use wit_bindgen as __wit_bindgen;

/// The bindings `wit-bindgen` generates from the version's `extension.wit`. Extensions use
/// the names this crate re-exports instead.
#[doc(hidden)]
#[cfg(not(feature = "v0_2"))]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit/v0.1/extension.wit",
        world: "extension",
        pub_export_macro: true,
        export_macro_name: "__export_extension",
        default_bindings_module: "glint_extension_api::bindings",
        runtime_path: "glint_extension_api::__wit_bindgen::rt",
    });
}

/// The bindings of API 0.2.
#[doc(hidden)]
#[cfg(all(feature = "v0_2", not(feature = "v0_3")))]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit/v0.2/extension.wit",
        world: "extension",
        pub_export_macro: true,
        export_macro_name: "__export_extension",
        default_bindings_module: "glint_extension_api::bindings",
        runtime_path: "glint_extension_api::__wit_bindgen::rt",
    });
}

/// The bindings of API 0.3.
#[doc(hidden)]
#[cfg(feature = "v0_3")]
pub mod bindings {
    wit_bindgen::generate!({
        path: "wit/v0.3/extension.wit",
        world: "extension",
        pub_export_macro: true,
        export_macro_name: "__export_extension",
        default_bindings_module: "glint_extension_api::bindings",
        runtime_path: "glint_extension_api::__wit_bindgen::rt",
    });
}

/// Optional panel bindings. Use [`Extension::update_panel`] to supply a panel.
#[doc(hidden)]
#[cfg(feature = "panels")]
pub mod panel_bindings {
    wit_bindgen::generate!({
        path: "wit/panels/panel.wit",
        world: "panel",
        pub_export_macro: true,
        export_macro_name: "__export_panel",
        default_bindings_module: "glint_extension_api::panel_bindings",
        runtime_path: "glint_extension_api::__wit_bindgen::rt",
    });
}

pub use bindings::glint::extension::host;
pub use bindings::glint::extension::types::{
    Command, Document, Level, PickItem, Platform, TextEdit,
};
#[cfg(feature = "v0_2")]
pub use bindings::glint::extension::views::{Picture, ViewFile};

#[cfg(feature = "v0_3")]
pub use bindings::glint::extension::views::{
    ActionState, Align, Answer, Button, Cursor, Event, Layer, Line, Mark, Paste, Phase, Point,
    Pointer, Rect, TextField,
};

/// What an extension does when Glint asks it. Each method has a default, so an extension
/// implements only what its manifest declares.
///
/// A method that runs too long is stopped: 2 s of its own running for a hook, 10 s for a
/// picture or an edit, 30 s for a command. Waiting for the person (a notification, a pick list) and for a download is
/// not counted.
pub trait Extension {
    /// The program, arguments and environment for the language server `server` in the
    /// folder `project`, when the manifest lists the `command` hook. The program must be
    /// in one of the extension's downloads ([`host::download`]) or be a name in its
    /// `permissions.programs` (as is, or where [`host::which`] found it).
    fn language_server_command(server: String, project: String) -> Result<Command, String> {
        let _ = project;
        Err(format!("this extension has no command hook for {server}"))
    }

    /// The server's initialization options as JSON text, when the manifest lists the
    /// `initializationOptions` hook. The person's own `glint.lsp.servers.<id>` settings
    /// are laid over them.
    fn language_server_initialization_options(
        server: String,
        project: String,
    ) -> Result<Option<String>, String> {
        let _ = (server, project);
        Ok(None)
    }

    /// The server's workspace configuration as JSON text, when the manifest lists the
    /// `workspaceConfiguration` hook.
    fn language_server_workspace_configuration(
        server: String,
        project: String,
    ) -> Result<Option<String>, String> {
        let _ = (server, project);
        Ok(None)
    }

    /// Runs the command `id`, one of the manifest's `contributes.commands`. `args` is the
    /// JSON text of the key binding's `args`, or `null`. An error is shown to the person.
    fn run_command(id: String, args: String) -> Result<(), String> {
        let _ = args;
        Err(format!("this extension has no command {id}"))
    }

    /// Gives a native panel's view as JSON from a snapshot, its saved state and a
    /// user or timer event. Each call runs in a fresh sandbox.
    #[cfg(feature = "panels")]
    fn update_panel(id: String, _input: String) -> Result<String, String> {
        Err(format!("this extension has no panel {id}"))
    }

    /// Handles an event in a tab. Keep only transient state by session. Glint
    /// applies the returned edits to that tab's document in one undo step.
    #[cfg(feature = "v0_3")]
    fn edit(view: String, session: u64, event: Event) -> Result<Answer, String> {
        let _ = (session, event);
        Err(format!("this extension has no editable view {view}"))
    }

    /// Draws `file` in the view `view`, one of the manifest's `contributes.views`. It runs
    /// again whenever the text changes. An error is a sentence for the person, shown where
    /// the picture would be. Of the host's functions only `platform`, `log` and `setting`
    /// answer here.
    #[cfg(feature = "v0_2")]
    fn draw(view: String, file: ViewFile) -> Result<Picture, String> {
        let _ = file;
        Err(format!("this extension has no view {view}"))
    }
}

/// Registers the edit export for API 0.3.
#[doc(hidden)]
#[macro_export]
#[cfg(feature = "v0_3")]
macro_rules! __edit {
    ($extension:ty) => {
        fn edit(
            view: ::std::string::String,
            session: u64,
            event: $crate::Event,
        ) -> ::std::result::Result<$crate::Answer, ::std::string::String> {
            <$extension as $crate::Extension>::edit(view, session, event)
        }
    };
}

#[doc(hidden)]
#[macro_export]
#[cfg(not(feature = "v0_3"))]
macro_rules! __edit {
    ($extension:ty) => {};
}

/// The part of [`register!`] added in API 0.2. Which one is built is this crate's feature,
/// so it is chosen here and not where the macro is called.
#[doc(hidden)]
#[macro_export]
#[cfg(feature = "v0_2")]
macro_rules! __draw {
    ($extension:ty) => {
        fn draw(
            view: ::std::string::String,
            file: $crate::ViewFile,
        ) -> ::std::result::Result<$crate::Picture, ::std::string::String> {
            <$extension as $crate::Extension>::draw(view, file)
        }
    };
}

/// API 0.1 has no `draw`.
#[doc(hidden)]
#[macro_export]
#[cfg(not(feature = "v0_2"))]
macro_rules! __draw {
    ($extension:ty) => {};
}

/// Registers the extra export only in panel builds.
#[doc(hidden)]
#[macro_export]
#[cfg(feature = "panels")]
macro_rules! __panel {
    ($extension:ty) => {
        impl $crate::panel_bindings::Guest for __GlintExtension {
            fn update_panel(
                id: ::std::string::String,
                input: ::std::string::String,
            ) -> ::std::result::Result<::std::string::String, ::std::string::String> {
                <$extension as $crate::Extension>::update_panel(id, input)
            }
        }
        $crate::panel_bindings::__export_panel!(__GlintExtension with_types_in $crate::panel_bindings);
    };
}

#[doc(hidden)]
#[macro_export]
#[cfg(not(feature = "panels"))]
macro_rules! __panel {
    ($extension:ty) => {};
}

/// Makes the type an [`Extension`] the component exports to Glint. Call it once, in the
/// extension crate's root.
#[macro_export]
macro_rules! register {
    ($extension:ty) => {
        #[doc(hidden)]
        struct __GlintExtension;

        impl $crate::bindings::Guest for __GlintExtension {
            fn language_server_command(
                server: ::std::string::String,
                project: ::std::string::String,
            ) -> ::std::result::Result<$crate::Command, ::std::string::String> {
                <$extension as $crate::Extension>::language_server_command(server, project)
            }

            fn language_server_initialization_options(
                server: ::std::string::String,
                project: ::std::string::String,
            ) -> ::std::result::Result<
                ::std::option::Option<::std::string::String>,
                ::std::string::String,
            > {
                <$extension as $crate::Extension>::language_server_initialization_options(
                    server, project,
                )
            }

            fn language_server_workspace_configuration(
                server: ::std::string::String,
                project: ::std::string::String,
            ) -> ::std::result::Result<
                ::std::option::Option<::std::string::String>,
                ::std::string::String,
            > {
                <$extension as $crate::Extension>::language_server_workspace_configuration(
                    server, project,
                )
            }

            fn run_command(
                id: ::std::string::String,
                args: ::std::string::String,
            ) -> ::std::result::Result<(), ::std::string::String> {
                <$extension as $crate::Extension>::run_command(id, args)
            }

            $crate::__draw!($extension);
            $crate::__edit!($extension);
        }

        $crate::bindings::__export_extension!(__GlintExtension with_types_in $crate::bindings);
        $crate::__panel!($extension);
    };
}
