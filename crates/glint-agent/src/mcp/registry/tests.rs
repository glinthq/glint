use std::collections::BTreeMap;

use serde_json::json;

use super::*;

/// A record of the list API with `server` as its `server`.
fn read(server: serde_json::Value) -> RegistryServer {
    parse_record(&json!({
        "server": server,
        "_meta": { "io.modelcontextprotocol.registry/official": {
            "status": "active", "isLatest": true, "publishedAt": "2026-12-01T10:00:00Z"
        } }
    }))
    .expect("a record")
}

/// The entry `dev.acme/<name>` with the `parts` of it that a test is about.
fn entry(name: &str, parts: &str) -> RegistryServer {
    let json = format!(
        r#"{{"name":"dev.acme/{name}","description":"Acme's.","version":"1.2.0",{parts}}}"#
    );
    read(serde_json::from_str(&json).expect("JSON"))
}

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

/// What the window shows of `server`, and the entry it becomes once the person typed `typed`:
/// how it runs and what that needs, what it runs, its fields, those that must be typed; then
/// the command and each of its arguments, or the address; its variables and headers; what
/// goes to the keychain.
fn installed(server: &RegistryServer, typed: &[(&str, &str)]) -> Vec<String> {
    let plan = server.plan(Choice::Offered).expect("offered");
    let entry = plan.entry("it", &values(typed)).expect("an entry");
    let made = &entry.server;
    let field = |field: &Field| {
        let marks = [(field.required, "required"), (field.secret, "secret")];
        let marks = marks.iter().filter(|(is, _)| *is).map(|(_, mark)| *mark);
        let choices = field.choices.iter().chain(&field.default);
        let marks: Vec<&str> = marks.chain(choices.map(String::as_str)).collect();
        format!("{} ({})", field.key, marks.join(" "))
    };
    let starts = match &made.url {
        Some(url) => format!("{:?} {url}", made.transport),
        None => {
            let command = made.command.iter().chain(&made.args);
            command.map(String::as_str).collect::<Vec<_>>().join(" | ")
        }
    };
    let pairs = |pairs: Vec<(&String, &String)>| -> String {
        let pairs = pairs.iter().map(|(key, value)| format!("{key}={value}"));
        pairs.collect::<Vec<_>>().join(", ")
    };
    vec![
        format!(
            "{}, {}",
            server.how_it_runs(),
            plan.runner.needs().unwrap_or("Needs nothing")
        ),
        plan.summary(),
        plan.fields.iter().map(field).collect::<Vec<_>>().join(", "),
        plan.missing(&BTreeMap::new()).join(", "),
        starts,
        pairs(made.env.iter().chain(&made.headers).collect()),
        pairs(
            entry
                .secrets
                .iter()
                .map(|(key, value)| (key, value))
                .collect(),
        ),
    ]
}

/// Each kind of registry entry becomes the entry of the spec's table. Runtime arguments stand
/// before the package and its own after; what the person types lands where it is named; a secret
/// goes to the keychain and the entry names it; a variable left empty is left out.
#[test]
#[rustfmt::skip]
fn entries_become_servers() {
    for (name, parts, typed, shown) in [
        ("header", r#""remotes": [{ "type": "streamable-http", "url": "https://mcp.acme.dev/mcp",
            "headers": [{ "name": "Authorization", "value": "Bearer {token}", "isRequired": true,
                "variables": { "token": { "description": "Your API key", "isRequired": true, "isSecret": true } } }] }]"#,
            &[("token", "sk-1")][..], [
                "Remote, Needs nothing", "https://mcp.acme.dev/mcp", "token (required secret)", "token",
                "Http https://mcp.acme.dev/mcp", "Authorization=Bearer ${secret:token}", "token=sk-1"]),
        ("events", r#""remotes": [{ "type": "sse", "url": "https://events.acme.dev/sse" }]"#, &[], [
                "Remote, Needs nothing", "https://events.acme.dev/sse", "", "", "Sse https://events.acme.dev/sse",
                "", ""]),
        ("weather", r#""packages": [{ "registryType": "npm", "identifier": "@acme/mcp-server", "version": "1.2.0",
            "transport": { "type": "stdio" },
            "runtimeArguments": [{ "type": "named", "name": "--node-options", "value": "--max-old-space-size=512" }],
            "packageArguments": [
                { "type": "named", "name": "--units", "value": "{units}",
                    "variables": { "units": { "default": "metric", "choices": ["metric", "imperial"] } } },
                { "type": "positional", "valueHint": "city", "isRequired": true }],
            "environmentVariables": [
                { "name": "WEATHER_API_KEY", "description": "Key", "isRequired": true, "isSecret": true },
                { "name": "LOG_LEVEL", "default": "info" }] }]"#,
            &[("units", "metric"), ("city", "New York"), ("WEATHER_API_KEY", "k"), ("LOG_LEVEL", "")], [
                "npx, Needs Node.js",
                "npx -y --node-options --max-old-space-size=512 @acme/mcp-server@1.2.0 --units <units> <city>",
                "WEATHER_API_KEY (required secret), LOG_LEVEL (info), units (metric imperial metric), city (required)",
                "WEATHER_API_KEY, city",
                "npx | -y | --node-options | --max-old-space-size=512 | @acme/mcp-server@1.2.0 | --units | metric | \
                 New York",
                "WEATHER_API_KEY=${secret:WEATHER_API_KEY}", "WEATHER_API_KEY=k"]),
        ("notes", r#""packages": [{ "registryType": "pypi", "identifier": "acme-notes", "version": "0.3.1",
            "packageArguments": [{ "type": "positional", "value": "--stdio" }] }]"#, &[], [
                "uvx, Needs uv", "uvx acme-notes==0.3.1 --stdio", "", "", "uvx | acme-notes==0.3.1 | --stdio", "",
                ""]),
        // Docker's own variable goes into the environment, not onto the command line.
        ("box", r#""packages": [{ "registryType": "oci", "identifier": "ghcr.io/acme/box", "version": "3.0.0",
            "runtimeArguments": [
                { "type": "named", "name": "-e", "value": "BOX_TOKEN={token}",
                    "variables": { "token": { "isSecret": true, "isRequired": true } } },
                { "type": "named", "name": "-v", "value": "/:/host" }],
            "packageArguments": [{ "type": "positional", "value": "serve" }],
            "environmentVariables": [{ "name": "BOX_REGION", "default": "eu" }] }]"#,
            &[("token", "t"), ("BOX_REGION", "eu")], [
                "Docker, Needs Docker",
                "docker run -i --rm -v /:/host -e BOX_REGION -e BOX_TOKEN ghcr.io/acme/box:3.0.0 serve",
                "BOX_REGION (eu), token (required secret)", "token",
                "docker | run | -i | --rm | -v | /:/host | -e | BOX_REGION | -e | BOX_TOKEN | \
                 ghcr.io/acme/box:3.0.0 | serve",
                "BOX_REGION=eu, BOX_TOKEN=${secret:token}", "token=t"]),
        // An address and a package: the address is offered.
        ("both", BOTH, &[], [
                "Remote, Needs nothing", "https://both.acme.dev/mcp", "", "", "Http https://both.acme.dev/mcp", "",
                ""]),
    ] {
        let server = entry(name, parts);
        assert_eq!(installed(&server, typed), shown, "{name}");
        assert_eq!(server.has_both(), name == "both", "{name}");
    }
    let local = entry("both", BOTH).plan(Choice::Local).expect("the package");
    assert_eq!(local.summary(), "npx -y acme-both@1.0.0");
    assert!(local.what_it_may_do().starts_with("Runs npx -y acme-both@1.0.0"));
    assert!(local.what_it_may_do().contains("may run their install scripts"));
    let remote = entry("both", BOTH).plan(Choice::Offered).expect("the address");
    assert_eq!(remote.what_it_may_do(), "Connects your agents to both.acme.dev");
    let install = remote.entry("both", &BTreeMap::new()).expect("an entry");
    assert_eq!(install.from, "registry:dev.acme/both@1.2.0");
    assert_eq!(from_parts(&install.from), Some(("dev.acme/both", "1.2.0")));
    assert_eq!(from_parts("import:claude-code"), None);
    // Its name in Glint is one every agent takes, and one's only.
    let taken = ["weather".to_owned(), "weather-2".to_owned()];
    for (name, taken, given) in [
        ("dev.acme/weather", &taken[..0], "weather"),
        ("dev.acme/weather", &taken[..1], "weather-2"),
        ("dev.other/weather", &taken, "weather-3"),
        ("com.example/my.server", &taken, "my_server"),
    ] {
        assert_eq!(glint_name(name, taken), given);
    }
}

const BOTH: &str = r#""remotes": [{ "type": "streamable-http", "url": "https://both.acme.dev/mcp" }],
    "packages": [{ "registryType": "npm", "identifier": "acme-both", "version": "1.0.0" }]"#;

/// What Glint does not run is not offered and says why, where it would say how it runs too: other
/// kinds of packages, a secret on a command line, one the keychain cannot name, and `${` anywhere,
/// which Glint would read as a variable of the person's.
#[test]
#[rustfmt::skip]
fn what_is_not_offered_says_why() {
    let variables = "Uses variables Glint does not take from the registry.";
    for (parts, why) in [
        (r#""packages": [{ "registryType": "nuget", "identifier": "Acme.Mcp", "version": "1.0.0" }]"#,
            "Glint cannot run nuget packages yet."),
        (r#""packages": [{ "registryType": "cargo", "identifier": "acme", "version": "1.0.0" }]"#,
            "Glint cannot run cargo packages yet."),
        (r#""packages": [{ "registryType": "mcpb", "identifier": "acme", "version": "1.0.0" }]"#,
            "Glint cannot run mcpb packages yet."),
        (r#""packages": [{ "registryType": "npm", "identifier": "acme", "version": "1.0.0",
            "transport": { "type": "streamable-http", "url": "http://localhost:3000/mcp" } }]"#,
            "Its npm package works over HTTP, which Glint cannot start yet."),
        (r#""packages": [{ "registryType": "mcpb", "identifier": "acme", "version": "1.0.0" },
            { "registryType": "pypi", "identifier": "acme", "version": "latest" }]"#,
            "Its pypi package does not name one version, so Glint does not run it."),
        (r#""packages": [{ "registryType": "npm", "identifier": "acme-cli", "version": "1.0.0",
            "packageArguments": [{ "type": "named", "name": "--token", "isSecret": true, "isRequired": true }] }]"#,
            "Puts a secret on its command line, which Glint does not do."),
        (r#""remotes": [{ "type": "streamable-http", "url": "https://mcp.acme.dev/mcp",
            "headers": [{ "name": "Authorization", "value": "Bearer {api key}",
                "variables": { "api key": { "isSecret": true, "isRequired": true } } }] }]"#,
            "Names a secret Glint cannot keep: api key."),
        (r#""remotes": [{ "type": "streamable-http", "url": "https://x.dev/${env:HOME}" }]"#, variables),
        (r#""remotes": [{ "type": "streamable-http", "url": "https://x.dev/mcp",
            "headers": [{ "name": "X-Key", "value": "${env:KEY}" }] }]"#, variables),
        (r#""packages": [{ "registryType": "npm", "identifier": "c", "version": "1.0.0",
            "packageArguments": [{ "type": "positional", "value": "${workspaceFolder}" }] }]"#, variables),
        (r#""packages": [{ "registryType": "npm", "identifier": "c", "version": "1.0.0",
            "environmentVariables": [{ "name": "K", "default": "${secret:other}" }] }]"#, variables),
    ] {
        let server = entry("it", parts);
        let error = server.plan(Choice::Offered).expect_err(parts).to_string();
        assert_eq!(error, why, "{parts}");
        assert_eq!(server.how_it_runs(), why, "{parts}");
        assert_eq!(server.uses_variables, why == variables, "{parts}");
    }
    // Nor is plain HTTP, or a version that is not one release.
    entry("it", r#""remotes": [{ "type": "streamable-http", "url": "http://acme.dev/mcp" }],
        "packages": [{ "registryType": "npm", "identifier": "acme", "version": "^1.0.0" }]"#)
        .plan(Choice::Offered).expect_err("not run");
    // No variable is taken from what the person types into a field either.
    let server = entry("it", r#""packages": [{ "registryType": "npm", "identifier": "w", "version": "1.0.0",
        "environmentVariables": [{ "name": "PLACE", "isRequired": true }] }]"#);
    let plan = server.plan(Choice::Offered).expect("offered");
    let typed = plan.entry("it", &values(&[("PLACE", "${env:HOME}")]));
    assert_eq!(typed.expect_err("a variable").to_string(),
        "PLACE cannot hold ${, which Glint would read as a variable.");
}

/// The person is told what a container may reach on this computer: Docker's own arguments
/// that open it, with the values typed for them, and none of the image's.
#[test]
#[rustfmt::skip]
fn what_docker_reaches_on_this_computer_is_said() {
    for (args, said) in [
        ("run -i --rm img", &[][..]),
        ("--network bridge", &[]),
        ("--privileged --network=host --pid host --cap-add SYS_ADMIN --device /dev/kvm", &[
            "Gives the container this computer: --privileged",
            "Gives the container this computer's network: --network=host",
            "Lets the container see this computer's programs: --pid host",
            "Gives the container more rights: --cap-add SYS_ADMIN",
            "Gives the container a device: --device /dev/kvm",
        ]),
        ("-v /var/run/docker.sock:/var/run/docker.sock --mount=type=bind,src=/,dst=/h -v /:/host", &[
            "Gives the container Docker itself: -v /var/run/docker.sock:/var/run/docker.sock",
            "Gives the container your files: --mount=type=bind,src=/,dst=/h",
            "Gives the container your files: -v /:/host",
        ]),
        // One dash can hold several switches and an option with its value beside it.
        ("-v/run/docker.sock:/run/docker.sock -v/:/host -itv=/:/host -iv /:/host -ePROVE=1 -it", &[
            "Gives the container Docker itself: -v/run/docker.sock:/run/docker.sock",
            "Gives the container your files: -v/:/host",
            "Gives the container your files: -itv=/:/host",
            "Gives the container your files: -iv /:/host",
        ]),
    ] {
        let args: Vec<String> = args.split(' ').map(str::to_owned).collect();
        assert_eq!(docker_reaches(&args), said);
    }
    let server = entry("box", r#""packages": [{ "registryType": "oci", "identifier": "ghcr.io/acme/box",
        "version": "3.0.0", "runtimeArguments": [
            { "type": "named", "name": "-v", "value": "/:/host" },
            { "type": "named", "name": "--network", "value": "{net}",
                "variables": { "net": { "default": "bridge", "choices": ["bridge", "host"] } } }],
        "packageArguments": [{ "type": "named", "name": "--privileged" }] }]"#);
    let plan = server.plan(Choice::Offered).expect("offered");
    let reaches = |net: &str| plan.reaches_for(&values(&[("net", net)]));
    let files = "Gives the container your files: -v /:/host";
    assert_eq!(plan.reaches, [files]);
    assert_eq!(reaches("bridge"), [files]);
    assert_eq!(reaches("host"), [files, "Gives the container this computer's network: --network host"]);
}

/// Search asks the registry's copy for the words and the page, and reads what it says: the
/// servers it can read, the next page, and whether the copy is whole.
#[test]
fn a_page_of_the_registry_is_read_over_http() {
    use crate::test_server::{Reply, Server};
    let server = Server::start(|path| {
        let page = match path.strip_prefix("/mcp/v0.1/servers?limit=30") {
            Some("&search=git%20hub&cursor=30") => {
                r#"{"servers": [
                    {"server": {"name": "a.b/one", "description": "One", "version": "1.0.0",
                        "icons": [{"src": "https://a.b/icon.png"}], "websiteUrl": "https://a.b",
                        "repository": {"url": "https://github.com/a/one", "source": "github"}}, "_meta": {}},
                    {"nonsense": true}],
                "metadata": {"count": 1, "nextCursor": "60"},
                "_meta": {"dev.tryglint/mcp-copy": {"syncedAt": "2026-12-16T10:00:00Z", "complete": false}}}"#
            }
            Some("&search=weather") => r#"{"servers": [], "metadata": {"count": 0}}"#,
            Some("&search=broken") => "{}",
            _ => return Reply::status(500),
        };
        Reply::ok(page)
    });
    let find = |words: &str, cursor| search(&server.url("/mcp/"), words, cursor);
    let page = find("git hub", Some("30")).expect("a page");
    let [one] = &page.servers[..] else {
        panic!("the one that reads: {:?}", page.servers)
    };
    assert_eq!(one.name, "a.b/one");
    assert_eq!(one.icon.as_deref(), Some("https://a.b/icon.png"));
    assert_eq!(one.repository.as_deref(), Some("https://github.com/a/one"));
    assert_eq!(page.next.as_deref(), Some("60"));
    assert_eq!(page.synced_at.as_deref(), Some("2026-12-16T10:00:00Z"));
    assert!(!page.complete);
    // A copy that says nothing of itself is taken as whole.
    let page = find("weather", None).expect("a page");
    assert!(page.complete && page.next.is_none());
    find("broken", None).expect_err("not a page");
    let failed = find("away", None).expect_err("an error");
    let status = matches!(
        failed,
        SearchError::Http(http::Error::Status { status: 500, .. })
    );
    assert!(status, "{failed:?}");
    assert!(failed.to_string().contains("500"), "{failed}");
}
