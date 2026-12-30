//! Lua Server Hook: starts `lua-language-server` with the project's `.luarc.json` when the project
//! has one, and gives the server the extension's own setting. An example of an extension with code.

use glint_extension_api::{Command, Extension, host};

struct ServerHook;

impl Extension for ServerHook {
    fn language_server_command(server: String, project: String) -> Result<Command, String> {
        if server != "lua" {
            return Err(format!("Lua Server Hook has no server {server}"));
        }
        // Say what is missing and what to do about it.
        let program = host::which(&project, "lua-language-server").ok_or(
            "No Lua language server was found. Install one \
             (https://luals.github.io/#install), or put lua-language-server on PATH.",
        )?;
        // The project's own configuration, when it has one.
        let mut args = Vec::new();
        if host::read_file(&project, ".luarc.json").is_ok() {
            args.push(format!("--configpath={project}/.luarc.json"));
        }
        Ok(Command {
            program,
            args,
            env: Vec::new(),
        })
    }

    fn language_server_workspace_configuration(
        server: String,
        _project: String,
    ) -> Result<Option<String>, String> {
        if server != "lua" {
            return Ok(None);
        }
        // JSON text: `true` or `false`, the person's or the default.
        let diagnostics = host::setting("server-hook.diagnostics").unwrap_or_else(|| "true".into());
        Ok(Some(format!(
            r#"{{"Lua":{{"diagnostics":{{"enable":{diagnostics}}}}}}}"#
        )))
    }
}

glint_extension_api::register!(ServerHook);
