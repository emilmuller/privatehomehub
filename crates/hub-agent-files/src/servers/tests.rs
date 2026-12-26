use super::*;

fn only(text: &str) -> Server {
    let mut all = read(text);
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

fn address(server: &Server) -> (&str, bool, Vec<(&str, &str)>) {
    let Way::Address { url, is_old, headers, .. } = &server.way else { panic!("{server:?}") };
    (url, *is_old, headers.iter().map(|(name, value)| (&**name, &**value)).collect())
}

/// The command as somebody would type it, and what it finds around it.
fn program(server: &Server) -> (String, Vec<(&str, &str)>) {
    let Way::Program { command, args, env, .. } = &server.way else { panic!("{server:?}") };
    let line = std::iter::once(command).chain(args).cloned().collect::<Vec<_>>().join(" ");
    (line, env.iter().map(|(name, value)| (&**name, &**value)).collect())
}

fn blanks(server: &Server) -> Vec<(&str, &str, Kind)> {
    server.blanks.iter().map(|blank| (&*blank.name, &*blank.label, blank.kind)).collect()
}

#[test]
fn an_address_is_enough() {
    let server = only(" https://mcp.linear.app/mcp\n");
    assert_eq!((&*server.name, address(&server)), ("Linear", ("https://mcp.linear.app/mcp", false, vec![])));
    assert!(address(&only("https://mcp.asana.com/sse")).1);
    let names = ["https://huggingface.co/mcp", "https://docs.example.co.uk/mcp", "http://192.168.1.5:3000/mcp"];
    assert_eq!(names.map(|url| only(url).name), ["Huggingface", "Example", "192.168.1.5"]);
    assert_eq!(read("mailto:somebody@example.com"), []);
    assert_eq!(read("Hello there"), []);
    let secret = only("https://mcp.example.com/mcp?apiKey=YOUR_API_KEY");
    assert_eq!(address(&secret).0, "https://mcp.example.com/mcp?apiKey=${apiKey}");
    assert_eq!(blanks(&secret), [("apiKey", "API key", Kind::Secret)]);
}

#[test]
fn it_reads_the_lists_of_other_programs() {
    let all = read(
        r#"{
          // Claude, Cursor and most others
          "mcpServers": {
            "github": {
              "type": "http", "url": "https://api.githubcopilot.com/mcp/",
              "headers": { "Authorization": "Bearer ${GITHUB_TOKEN}" }, "tools": ["*"],
            },
            "files": { "command": "cmd", "args": ["/c", "npx", "-y", "@modelcontextprotocol/server-filesystem", "/path/to/files"] },
            "old": { "url": "https://a.example/sse", "disabled": true, "tools": ["read"] },
            "notion": { "command": "npx", "args": ["-y", "notion"], "env": { "NOTION_TOKEN": "ntn_****", "MODE": "${MODE:-fast}", "LOG": "" } },
          }
        }"#,
    );
    let named = |name: &str| all.iter().find(|server| server.name == name).unwrap();
    assert_eq!(address(named("github")).2, [("Authorization", "Bearer ${GITHUB_TOKEN}")]);
    assert_eq!(blanks(named("github")), [("GITHUB_TOKEN", "Token", Kind::Secret)]);
    assert_eq!(named("github").tools, None);
    assert_eq!(program(named("files")).0, "npx -y @modelcontextprotocol/server-filesystem ${folder}");
    assert_eq!(blanks(named("files")), [("folder", "Folder", Kind::Place)]);
    assert!(named("old").is_off && address(named("old")).1 && named("old").tools == Some(vec!["read".into()]));
    assert_eq!(named("notion").blanks[0].default.as_deref(), Some("fast"));

    // VS Code asks for some things.
    let server = only(
        r#"{ "inputs": [{ "type": "promptString", "id": "key", "description": "Key of Perplexity", "password": true }],
            "servers": { "perplexity": { "type": "stdio", "command": "npx", "args": ["p"], "env": { "PERPLEXITY_API_KEY": "${input:key}" } } } }"#,
    );
    assert_eq!(program(&server).1, [("PERPLEXITY_API_KEY", "${key}")]);
    assert_eq!((server.blanks[0].kind, server.blanks[0].about.as_deref()), (Kind::Secret, Some("Key of Perplexity")));

    // Codex
    let server = only("[mcp_servers.figma]\nurl = \"https://mcp.figma.com/mcp\"\nbearer_token_env_var = \"FIGMA\"\n");
    assert_eq!(address(&server).2, [("Authorization", "Bearer ${FIGMA}")]);
    // opencode, Zed, Windsurf, and the interfaces of Anthropic and OpenAI
    let server =
        only(r#"{ "mcp": { "a": { "type": "local", "command": ["bun", "x", "b"], "environment": { "C": "d" } } } }"#);
    assert_eq!(program(&server), ("bun x b".into(), vec![("C", "d")]));
    let server = only(r#"{ "context_servers": { "a": { "command": { "path": "b", "args": ["c"] } } } }"#);
    assert_eq!(program(&server).0, "b c");
    assert_eq!(
        address(&only(r#"{ "mcpServers": { "a": { "serverUrl": "https://b.example/mcp" } } }"#)).0,
        "https://b.example/mcp"
    );
    let server = only(
        r#"{ "mcp_servers": [{ "type": "url", "url": "https://a.example", "name": "b", "authorization_token": "c" }] }"#,
    );
    assert_eq!((&*server.name, address(&server).2), ("b", vec![("Authorization", "Bearer c")]));
    // Cut out of a list, or nothing but the entry
    assert_eq!(only(r#""linear": { "url": "https://mcp.linear.app/mcp" },"#).name, "linear");
    assert_eq!(only(r#"{ "command": "uvx", "args": ["mcp-server-git"] }"#).name, "Git");
    assert_eq!(read(r#"{ "name": "something", "version": 1 }"#), []);
}

#[test]
fn it_reads_the_sign_in_of_a_list() {
    let server = only(
        r#"{ "mcpServers": { "slack": { "url": "https://mcp.slack.com/mcp",
            "oauth": { "clientId": "1.2", "clientSecret": "<secret>", "scopes": "a b" } } } }"#,
    );
    let Way::Address { client, scopes, .. } = &server.way else { panic!() };
    let client = client.as_ref().unwrap();
    assert_eq!((&*client.id, client.secret.as_deref()), ("1.2", Some("${client_secret}")));
    assert_eq!(
        (scopes.as_slice(), blanks(&server)),
        (&["a".to_owned(), "b".to_owned()][..], vec![("client_secret", "Client secret", Kind::Secret)])
    );
}

#[test]
fn it_reads_commands() {
    let server = only("claude mcp add --transport http sentry https://mcp.sentry.dev/mcp --header \"X-Org: a\"");
    assert_eq!((&*server.name, address(&server).2), ("sentry", vec![]));
    let server = only("claude mcp add -t http -H 'Authorization: Bearer YOUR_TOKEN' hub https://a.example/mcp");
    assert_eq!(address(&server).2, [("Authorization", "Bearer ${Authorization}")]);
    let server = only(
        "claude mcp add airtable --scope user \\\n  --env AIRTABLE_API_KEY=YOUR_KEY -- npx -y airtable-mcp-server",
    );
    assert_eq!(
        program(&server),
        ("npx -y airtable-mcp-server".into(), vec![("AIRTABLE_API_KEY", "${AIRTABLE_API_KEY}")])
    );
    assert_eq!(blanks(&server), [("AIRTABLE_API_KEY", "API key", Kind::Secret)]);
    assert_eq!(address(&only("codex mcp add docs --url https://a.example/mcp")).0, "https://a.example/mcp");
    let server = only(r#"claude mcp add-json weather '{"type":"stdio","command":"weather","args":["--key","abc"]}'"#);
    assert_eq!((&*server.name, program(&server).0.as_str()), ("weather", "weather --key abc"));
    assert_eq!(
        only(r#"code --add-mcp '{"name":"play","command":"npx","args":["@playwright/mcp@latest"]}'"#).name,
        "play"
    );
    let names = [
        "npx -y @playwright/mcp@latest",
        "uvx --from git+https://github.com/oraios/serena serena start",
        "TOKEN=1 docker run -i --rm -e TOKEN ghcr.io/github/github-mcp-server:1",
        "node build/weather.js",
        "python -m mcp_server_time",
    ];
    assert_eq!(names.map(|line| only(line).name), ["Playwright", "Serena", "Github", "Weather", "Time"]);
    assert_eq!(read("rm -rf /"), []);
}

#[test]
fn it_reads_links_that_install_something() {
    // { "command": "npx -y a", "env": { "K": "v" } }
    let link = "cursor://anysphere.cursor-deeplink/mcp/install?name=mem&config=eyJjb21tYW5kIjoibnB4IC15IGEiLCJlbnYiOnsiSyI6InYifX0%3D";
    let server = only(link);
    assert_eq!((&*server.name, program(&server)), ("mem", ("npx -y a".into(), vec![("K", "v")])));
    let link = "https://insiders.vscode.dev/redirect/mcp/install?name=gh&config=%7B%22type%22%3A%22http%22%2C%22url%22%3A%22https%3A%2F%2Fa.example%2Fmcp%22%7D";
    assert_eq!(address(&only(link)).0, "https://a.example/mcp");
    let link = "vscode:mcp/install?%7B%22name%22%3A%22gh%22%2C%22url%22%3A%22https%3A%2F%2Fa.example%2Fmcp%22%7D";
    assert_eq!(only(link).name, "gh");
}

#[test]
fn it_finds_a_server_in_a_text() {
    let page = "# Weather\nSee https://example.com/docs and https://github.com/a/b.\n\n1. Open the settings\n```json\n{ \"mcpServers\": \
                { \"weather\": { \"command\": \"uvx\", \"args\": [\"weather\"] } } }\n```\nDone.";
    assert_eq!(only(page).name, "weather");
    assert_eq!(only("Add https://mcp.stripe.com to it, see https://docs.stripe.com/x").name, "Stripe");
    assert_eq!(only("Run `npx -y @a/mcp-server-b` first").name, "B");
}

#[test]
fn it_reads_the_registry_and_bundles() {
    let server = only(
        r#"{ "server": { "name": "io.example/brave", "title": "Brave", "description": "Searches", "version": "1.0.2",
            "packages": [{ "registryType": "npm", "identifier": "@a/brave", "version": "1.0.2", "transport": { "type": "stdio" },
              "packageArguments": [{ "type": "named", "name": "--region", "value": "{region}", "variables": { "region": { "choices": ["eu", "us"], "default": "eu" } } }],
              "environmentVariables": [{ "name": "BRAVE_API_KEY", "description": "From the page", "isRequired": true, "isSecret": true }] }] }, "_meta": {} }"#,
    );
    assert_eq!(
        program(&server),
        ("npx -y @a/brave@1.0.2 --region=${region}".into(), vec![("BRAVE_API_KEY", "${BRAVE_API_KEY}")])
    );
    assert_eq!((&*server.name, server.about.as_deref(), server.blanks.len()), ("Brave", Some("Searches"), 2));
    let remote = r#"{ "name": "a/b", "remotes": [{ "type": "streamable-http", "url": "https://{tenant}.example/mcp",
        "variables": { "tenant": { "isRequired": true } }, "headers": [{ "name": "X-Key", "isRequired": true }] }] }"#;
    assert_eq!(address(&only(remote)), ("https://${tenant}.example/mcp", false, vec![("X-Key", "${X-Key}")]));
    let docker = r#"{ "name": "a/b", "packages": [{ "registryType": "oci", "identifier": "ghcr.io/a/b:1",
        "environmentVariables": [{ "name": "K" }], "transport": { "type": "stdio" } }] }"#;
    assert_eq!(program(&only(docker)).0, "docker run -i --rm -e K ghcr.io/a/b:1");
    let bundle = only(
        r#"{ "manifest_version": "0.3", "name": "my", "display_name": "My files", "server": { "type": "node", "entry_point": "server/index.js",
            "mcp_config": { "command": "node", "args": ["${__dirname}/server/index.js", "${user_config.where}"], "env": {} } },
            "user_config": { "where": { "type": "directory", "title": "Allowed folder", "required": true } } }"#,
    );
    assert_eq!(program(&bundle).0, "node ${__dirname}/server/index.js ${where}");
    assert_eq!(blanks(&bundle), [("where", "Allowed folder", Kind::Place)]);
}

#[test]
fn it_fills_in_what_people_say() {
    let server = only(
        r#"{ "command": "a", "args": ["${X}"], "env": { "KEY": "${KEY}", "MODE": "${MODE:-fast}", "MORE": "${MORE:-}" } }"#,
    );
    let answer =
        |all: &[(&str, &str)]| all.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
    assert_eq!(server.clone().filled(&answer(&[("X", "1")])), Err(vec!["KEY".to_owned()]));
    let filled = server.filled(&answer(&[("X", "1"), ("KEY", "k")])).unwrap();
    assert_eq!(program(&filled), ("a 1".into(), vec![("KEY", "k"), ("MODE", "fast")]));
}

#[test]
fn takes_the_keys_out() {
    let pasted = r#"{ "mcpServers": {
        "notes": { "url": "https://notes.example/mcp", "headers": { "Authorization": "Bearer sk-123456789", "X-Team": "home" } },
        "files": { "command": "npx", "args": ["-y", "files"], "env": { "API_KEY": "very-secret-1", "LEVEL": "info" } }
    } }"#;
    for mut server in read(pasted) {
        let before = server.clone();
        let answers = server.take_secrets();
        let left = serde_json::to_string(&server).unwrap();
        assert!(!left.contains("sk-123456789") && !left.contains("very-secret-1"), "{left}");
        assert!(left.contains("home") || left.contains("info"), "{left}");
        assert!(server.blanks.iter().any(|blank| blank.kind == Kind::Secret && answers.contains_key(&blank.name)));
        // With them it is as it was.
        assert_eq!(server.filled(&answers).unwrap().way, before.way);
    }
}
