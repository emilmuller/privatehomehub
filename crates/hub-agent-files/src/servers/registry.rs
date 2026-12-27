//! Descriptions of one server, made for programs that install it: `server.json` of the registry
//! (<https://github.com/modelcontextprotocol/registry>), and `manifest.json` in a bundle
//! (<https://github.com/modelcontextprotocol/mcpb>).

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{Blank, Kind, Server, Way, is_secret, name_of_package, one};

type Object = Map<String, Value>;

pub fn read(object: &Object) -> Option<Server> {
    if object.contains_key("manifest_version") {
        return of_bundle(object);
    }
    // The registry puts what it knows itself next to it.
    if let Some(inner) = object.get("server").and_then(Value::as_object).filter(|inner| is_entry(inner)) {
        return read(inner);
    }
    if !is_entry(object) {
        return None;
    }
    let remotes = all(object, "remotes").filter_map(remote);
    let mut server = remotes.chain(all(object, "packages").filter_map(package)).next()?;
    let id = text(object, "name").unwrap_or_default();
    server.name = text(object, "title").unwrap_or_else(|| name_of_package(&id));
    server.about = text(object, "description");
    Some(server)
}

fn is_entry(object: &Object) -> bool {
    object.contains_key("name")
        && ["remotes", "packages"].iter().any(|key| object.get(*key).is_some_and(Value::is_array))
}

fn text(object: &Object, key: &str) -> Option<String> {
    object.get(key).and_then(Value::as_str).filter(|text| !text.is_empty()).map(str::to_owned)
}

fn all<'a>(object: &'a Object, key: &str) -> impl Iterator<Item = &'a Object> {
    object.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object)
}

/// Something that the registry calls an input: what is known about it, and what somebody has to say.
fn blank(name: &str, input: &Object) -> Blank {
    let kind = match (input.get("isSecret"), input.get("format").and_then(Value::as_str)) {
        (Some(Value::Bool(true)), _) => Kind::Secret,
        (_, Some("filepath")) => Kind::Place,
        (None, _) if is_secret(name) => Kind::Secret,
        _ => Kind::Text,
    };
    let choices = input.get("choices").and_then(Value::as_array).into_iter().flatten();
    Blank {
        about: text(input, "description"),
        default: text(input, "default"),
        choices: choices.filter_map(Value::as_str).map(str::to_owned).collect(),
        is_needed: input.get("isRequired") == Some(&true.into()),
        ..Blank::new(name, kind)
    }
}

/// The text of an input. Its variables are written as `{name}`, and one without a value is a blank itself.
fn value(name: &str, input: &Object, blanks: &mut Vec<Blank>) -> String {
    let Some(mut value) = text(input, "value") else {
        blanks.push(blank(name, input));
        return format!("${{{name}}}");
    };
    for (variable, about) in input.get("variables").and_then(Value::as_object).into_iter().flatten() {
        let Some(about) = about.as_object() else { continue };
        blanks.push(blank(variable, about));
        value = value.replace(&format!("{{{variable}}}"), &format!("${{{variable}}}"));
    }
    value
}

fn named(object: &Object, key: &str, blanks: &mut Vec<Blank>) -> BTreeMap<String, String> {
    let all = all(object, key).filter_map(|input| {
        let name = text(input, "name")?;
        let value = value(&name, input, blanks);
        Some((name, value))
    });
    all.collect()
}

fn remote(remote: &Object) -> Option<Server> {
    let mut blanks = Vec::new();
    let mut with_url = remote.clone();
    with_url.insert("value".into(), remote.get("url")?.clone());
    let url = value("url", &with_url, &mut blanks);
    let mut server = Server::at("", &url, text(remote, "type").as_deref() == Some("sse"));
    if let Way::Address { headers, .. } = &mut server.way {
        *headers = named(remote, "headers", &mut blanks);
    }
    server.blanks = blanks;
    Some(server)
}

fn package(package: &Object) -> Option<Server> {
    let kind = package.get("transport").and_then(|transport| transport.get("type")).and_then(Value::as_str);
    if kind.is_some_and(|kind| kind != "stdio") {
        return None;
    }
    let identifier = text(package, "identifier")?;
    let version = text(package, "version").filter(|version| version != "latest");
    let mut blanks = Vec::new();
    let env = named(package, "environmentVariables", &mut blanks);
    let mut args = arguments(package, "runtimeArguments", &mut blanks);
    let exactly =
        |sign: &str| version.as_ref().map_or(identifier.clone(), |version| format!("{identifier}{sign}{version}"));
    let command = match text(package, "registryType")?.as_str() {
        "npm" => {
            if !args.iter().any(|arg| arg == "-y" || arg == "--yes") {
                args.insert(0, "-y".into());
            }
            args.push(exactly("@"));
            "npx"
        }
        "pypi" => {
            args.push(exactly("@"));
            "uvx"
        }
        "nuget" => {
            args.push(exactly("@"));
            args.push("--yes".into());
            args.push("--".into());
            "dnx"
        }
        "oci" => {
            let begin = ["run", "-i", "--rm"].map(str::to_owned).into_iter();
            // Docker only passes on what it is told to.
            let passed = env.keys().flat_map(|name| ["-e".to_owned(), name.clone()]);
            args = begin.chain(passed).chain(args).collect();
            args.push(identifier);
            "docker"
        }
        _ => return None,
    };
    args.extend(arguments(package, "packageArguments", &mut blanks));
    let mut server = Server::program("", command, args);
    if let Way::Program { env: all, .. } = &mut server.way {
        *all = env;
    }
    server.blanks = blanks;
    Some(server)
}

fn arguments(package: &Object, key: &str, blanks: &mut Vec<Blank>) -> Vec<String> {
    let mut args = Vec::new();
    for input in all(package, key) {
        // What nobody has to say and has no value is left out, because an empty argument means something.
        let has_value = ["value", "default"].iter().any(|key| input.contains_key(*key));
        let is_named = text(input, "type").as_deref() == Some("named");
        let is_needed = input.get("isRequired") == Some(&true.into());
        let Some(name) = text(input, "name").filter(|_| is_named) else {
            if has_value || is_needed {
                let hint = text(input, "valueHint").unwrap_or_else(|| "argument".into());
                args.push(value(&hint, input, blanks));
            }
            continue;
        };
        if has_value || is_needed && input.contains_key("description") {
            let value = value(name.trim_start_matches('-'), input, blanks);
            args.push(format!("{name}={value}"));
        } else if is_needed || !input.contains_key("isRequired") {
            args.push(name);
        }
    }
    args
}

/// What a bundle says about itself. The program is in the bundle, which is `${__dirname}`.
fn of_bundle(object: &Object) -> Option<Server> {
    let program = object.get("server")?.as_object()?;
    let name = text(object, "display_name").or_else(|| text(object, "name"))?;
    let entry = text(program, "entry_point").unwrap_or_default();
    let mut server = match program.get("mcp_config").and_then(Value::as_object) {
        Some(config) => one(&name, &on_this_system(config), &Value::Null)?,
        // Whoever installs it runs it with uv, which gets what it needs.
        None if text(program, "type").as_deref() == Some("uv") => {
            let args = ["run", "--directory", "${__dirname}", &entry].map(str::to_owned).to_vec();
            Server::program(&name, "uv", args)
        }
        None => return None,
    };
    if let Way::Program { command, .. } = &mut server.way
        && !command.starts_with("${")
        && command.contains('/')
    {
        *command = format!("${{__dirname}}/{}", command.trim_start_matches("./"));
    }
    server.about = text(object, "description");
    let asked = object.get("user_config").and_then(Value::as_object).into_iter().flatten();
    let asked = asked.filter_map(|(name, input)| {
        let input = input.as_object()?;
        let kind = match text(input, "type").as_deref() {
            Some("directory" | "file") => Kind::Place,
            _ if input.get("sensitive") == Some(&true.into()) => Kind::Secret,
            _ => Kind::Text,
        };
        let known = Blank::new(name, kind);
        let default = input.get("default").and_then(|default| super::words(Some(default)).into_iter().next());
        Some(Blank {
            label: text(input, "title").unwrap_or_else(|| known.label.clone()),
            about: text(input, "description"),
            default,
            is_needed: input.get("required") == Some(&true.into()),
            ..known
        })
    });
    server.blanks = asked.collect();
    Some(server)
}

fn on_this_system(config: &Object) -> Object {
    let system = match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        system => system,
    };
    let mut all = config.clone();
    let here = config.get("platform_overrides").and_then(|all| all.get(system)).and_then(Value::as_object);
    for (key, value) in here.into_iter().flatten() {
        match (all.get_mut(key), value) {
            (Some(Value::Object(known)), Value::Object(more)) => known.extend(more.clone()),
            _ => drop(all.insert(key.clone(), value.clone())),
        }
    }
    all
}
