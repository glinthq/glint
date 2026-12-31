//! A test extension built for `glint:extension@0.3.0`, a version of the API this Glint
//! does not give: its component imports `glint:extension/host@0.3.0`.

wit_bindgen::generate!({
    inline: r#"
        package glint:extension@0.3.0;

        interface host {
            log: func(message: string);
        }

        world extension {
            import host;
            export run-command: func(id: string, args: string) -> result<_, string>;
        }
    "#,
});

struct Newer;

impl Guest for Newer {
    fn run_command(id: String, _args: String) -> Result<(), String> {
        glint::extension::host::log(&id);
        Ok(())
    }
}

export!(Newer);
