//! A question to Windows, asked once and not kept: which shells wait for a program built without a
//! console, as a released Glint is, and show what it prints.
#![cfg(windows)]

use glint_platform::process::{Spawn as _, command};

#[test]
fn which_shells_wait_for_a_windowless_program() {
    let dir = glint_platform::temp::run_dir("windowless");
    std::fs::create_dir_all(&dir).unwrap();
    let mut said = String::new();
    for (name, attribute) in [
        ("windowless", "#![windows_subsystem = \"windows\"]"),
        ("console", ""),
    ] {
        let source = dir.join(format!("{name}.rs"));
        std::fs::write(
            &source,
            format!(
                "{attribute}\nfn main() {{ std::thread::sleep(std::time::Duration::from_secs(2)); println!(\"printed {{:?}}\", std::env::args().skip(1).collect::<Vec<_>>()); std::process::exit(3) }}"
            ),
        )
        .unwrap();
        let program = dir.join(format!("{name}.exe"));
        let built = command("rustc")
            .args(["-o"])
            .arg(&program)
            .arg(&source)
            .output_alone()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        for (shell, args) in [
            (
                "powershell",
                vec![
                    "-NoProfile",
                    "-Command",
                    "& $env:PROBE a 'b c'; Write-Output \"after $LASTEXITCODE\"",
                ],
            ),
            (
                "powershell",
                vec![
                    "-NoProfile",
                    "-Command",
                    "& $env:PROBE a 'b c' | Out-String; Write-Output \"after $LASTEXITCODE\"",
                ],
            ),
            (
                "pwsh",
                vec![
                    "-NoProfile",
                    "-Command",
                    "& $env:PROBE a 'b c'; Write-Output \"after $LASTEXITCODE\"",
                ],
            ),
            (
                "cmd",
                vec!["/v:on", "/c", "%PROBE% a b & echo after !errorlevel!"],
            ),
            (
                r"C:\Program Files\Git\bin\bash.exe",
                vec!["-c", "\"$PROBE\" a 'b c'; echo after $?"],
            ),
        ] {
            let started = std::time::Instant::now();
            let out = command(shell)
                .args(&args)
                .env("PROBE", &program)
                .output_alone();
            said.push_str(&format!(
                "{name} {shell} {args:?} {:?}: {out:?}\n",
                started.elapsed()
            ));
        }
    }
    panic!("{said}");
}
