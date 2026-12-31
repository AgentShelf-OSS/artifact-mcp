//! `cargo xtask publish-data-artifact --mcp URL --html FILE --bindings FILE --title T
//! [--description D] [--org ORG] [--artifact-id ID] [--expected-revision N]`: publish or update
//! HTML through an MCP endpoint, with the bindings sent in the same call, after checking every
//! binding against `list_data_sources`.
//!
//! `--expected-revision` may only accompany `--artifact-id`. It is validated before any network
//! call and is sent as a JSON number to `update_artifact`; a rejected update changes neither the
//! HTML nor the bindings.
//!
//! Port of the former `scripts/publish-data-artifact.mjs`, which an external homelab wrapper
//! runs as a prebuilt binary with a minimal environment (`PATH`, `LANG`, `LC_ALL`, `TMPDIR` and
//! the token). Flags, the `ARTIFACT_MCP_API_KEY` variable, the JSON-RPC requests (byte for
//! byte), stdout, stderr and exit status match the script. The token is sent only in the
//! `authorization` header and is never formatted into any message.

use std::io::Write;
use std::time::Duration;

use url::Url;

use super::http::{FetchError, Http, REDIRECT_STATUSES, fetch_header_value};
use super::js::{self, Js, Object, object};
use super::node_fs_error;

pub const TOKEN_ENV: &str = "ARTIFACT_MCP_API_KEY";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

const HELP: &str = "Publish or update HTML and attach its live-data bindings.\n\n\
cargo xtask publish-data-artifact --mcp https://your-host/mcp \
--html dashboard.html --bindings bindings.json --title 'PR Watch'\n\n\
Set ARTIFACT_MCP_API_KEY through your secret manager. Optional --org selects an \
organization for an admin key; --artifact-id updates an existing artifact. \
--expected-revision N (with --artifact-id) sends the revision the update is based on; \
a rejected update changes neither the HTML nor the bindings.";

/// Parsed string flags and the boolean `--help` option.
#[derive(Debug, Default)]
struct Values {
    mcp: Option<String>,
    html: Option<String>,
    bindings: Option<String>,
    title: Option<String>,
    description: Option<String>,
    org: Option<String>,
    artifact_id: Option<String>,
    expected_revision: Option<String>,
    help: bool,
}

const STRING_OPTIONS: [&str; 8] = [
    "mcp",
    "html",
    "bindings",
    "title",
    "description",
    "org",
    "artifact-id",
    "expected-revision",
];

enum Token {
    Option {
        name: String,
        raw_name: String,
        value: Option<String>,
        inline: bool,
    },
    Positional(String),
}

fn invalid_value(message: String) -> String {
    format!("TypeError [ERR_PARSE_ARGS_INVALID_OPTION_VALUE]: {message}")
}

/// `parseArgs({ options, strict: true, allowPositionals: false })`, with its error text.
fn parse_args(args: &[String]) -> Result<Values, String> {
    let mut tokens = Vec::new();
    let mut remaining: std::collections::VecDeque<String> = args.iter().cloned().collect();
    while let Some(arg) = remaining.pop_front() {
        if arg == "--" {
            tokens.extend(remaining.drain(..).map(Token::Positional));
            break;
        }
        let bytes = arg.as_bytes();
        let short = bytes.len() >= 2 && bytes[0] == b'-' && bytes[1] != b'-';
        if short {
            // No short options exist, so a lone `-x` or a group `-xyz` stops at its first letter.
            let letter: String = arg.chars().nth(1).map(String::from).unwrap_or_default();
            tokens.push(Token::Option {
                raw_name: format!("-{letter}"),
                name: letter,
                value: None,
                inline: false,
            });
            if arg.chars().count() > 2 {
                for letter in arg.chars().skip(2).collect::<Vec<_>>().into_iter().rev() {
                    remaining.push_front(format!("-{letter}"));
                }
            }
            continue;
        }
        if arg.len() > 2 && arg.starts_with("--") {
            // Search for `=` from index 3, so `--=x` is an option name rather than an assignment.
            if let Some(equals) = arg.match_indices('=').map(|(at, _)| at).find(|at| *at >= 3) {
                let name = &arg[2..equals];
                tokens.push(Token::Option {
                    raw_name: format!("--{name}"),
                    name: name.to_owned(),
                    value: Some(arg[equals + 1..].to_owned()),
                    inline: true,
                });
            } else {
                let name = arg[2..].to_owned();
                let value = if STRING_OPTIONS.contains(&name.as_str()) {
                    remaining.pop_front()
                } else {
                    None
                };
                tokens.push(Token::Option {
                    raw_name: arg.clone(),
                    name,
                    value,
                    inline: false,
                });
            }
            continue;
        }
        tokens.push(Token::Positional(arg));
    }

    let mut values = Values::default();
    for token in tokens {
        match token {
            Token::Positional(value) => {
                return Err(format!(
                    "TypeError [ERR_PARSE_ARGS_UNEXPECTED_POSITIONAL]: Unexpected argument '{value}'. This command does not take positional arguments"
                ));
            }
            Token::Option {
                name,
                raw_name,
                value,
                inline,
            } => {
                let is_string = STRING_OPTIONS.contains(&name.as_str());
                if !is_string && name != "help" {
                    return Err(format!(
                        "TypeError [ERR_PARSE_ARGS_UNKNOWN_OPTION]: Unknown option '{raw_name}'"
                    ));
                }
                if is_string && value.is_none() {
                    return Err(invalid_value(format!(
                        "Option '--{name} <value>' argument missing"
                    )));
                }
                if !is_string && value.is_some() {
                    return Err(invalid_value(format!(
                        "Option '--{name}' does not take an argument"
                    )));
                }
                if let Some(value) = &value
                    && !inline
                    && value.len() > 1
                    && value.starts_with('-')
                {
                    return Err(invalid_value(format!(
                        "Option '{raw_name}' argument is ambiguous.\nDid you forget to specify the option argument for '{raw_name}'?\nTo specify an option argument starting with a dash use '{raw_name}=-XYZ'."
                    )));
                }
                let slot = match name.as_str() {
                    "mcp" => &mut values.mcp,
                    "html" => &mut values.html,
                    "bindings" => &mut values.bindings,
                    "title" => &mut values.title,
                    "description" => &mut values.description,
                    "org" => &mut values.org,
                    "artifact-id" => &mut values.artifact_id,
                    "expected-revision" => &mut values.expected_revision,
                    _ => {
                        values.help = true;
                        continue;
                    }
                };
                *slot = value;
            }
        }
    }
    Ok(values)
}

/// The value of a flag when it is truthy (present and non-empty).
fn given(value: Option<&String>) -> Option<&str> {
    value.map(String::as_str).filter(|value| !value.is_empty())
}

/// The largest integer up to which every integer has an exact `f64` value.
const MAX_EXACT_REVISION: u64 = 9_007_199_254_740_991;

/// A canonical decimal revision: digits only, with no sign, spaces, leading zeros, fraction or
/// exponent, from 1 to 2^53 - 1. Numbers pass through `f64` here and in the server, so a larger
/// value could be rounded and guard a different revision than the one the user gave.
fn parse_expected_revision(raw: &str) -> Option<u64> {
    if raw.is_empty()
        || !raw.bytes().all(|byte| byte.is_ascii_digit())
        || (raw.len() > 1 && raw.starts_with('0'))
    {
        return None;
    }
    let value: u64 = raw.parse().ok()?;
    (1..=MAX_EXACT_REVISION).contains(&value).then_some(value)
}

/// Entry point for `cargo xtask publish-data-artifact`.
pub fn main(args: &[String]) -> bool {
    let token = super::env_var(TOKEN_ENV);
    let stdout = std::io::stdout();
    let stderr = std::io::stderr();
    run(
        args,
        token.as_deref(),
        &mut stdout.lock(),
        &mut stderr.lock(),
    )
}

/// Run the command with an injectable token and output streams.
pub(crate) fn run(
    args: &[String],
    token: Option<&str>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> bool {
    let values = match parse_args(args) {
        Ok(values) => values,
        Err(message) => {
            let _ = writeln!(err, "{message}");
            return false;
        }
    };
    if values.help {
        let _ = writeln!(out, "{HELP}");
        return true;
    }
    match publish(&values, token) {
        Ok(summary) => {
            let _ = writeln!(out, "{summary}");
            true
        }
        Err(message) => {
            let _ = writeln!(err, "{message}");
            false
        }
    }
}

/// `readFile(path, "utf8")`.
fn read_text(path: &str) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| node_fs_error(&error, "open", path))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

struct Client<'a> {
    http: Option<Http>,
    endpoint: &'a str,
    token: &'a str,
    request_id: u64,
}

/// The longest server error message shown on stderr for a guarded update.
const MAX_SERVER_ERROR_CHARS: usize = 200;

/// The server's own error text for a failed response, in either form the server uses: a
/// top-level JSON-RPC `error` object, or a tool `result` with `isError: true` and a text
/// content block. Sanitised so a careless or hostile server cannot leak the token or
/// terminal control characters, and so one message cannot flood stderr.
fn server_error_message(result: &Js, token: &str) -> Option<String> {
    let mut candidate: Option<String> = None;
    if let Some(Js::Object(error)) = result.property("error") {
        candidate = match error.get("message") {
            Some(Js::String(message)) => Some(message.clone()),
            _ => None,
        };
    }
    if candidate.is_none()
        && let Some(result_value) = result.property("result")
        && js::truthy(result_value.property("isError"))
        && let Some(Js::Array(items)) = result_value.property("content")
    {
        for item in items {
            if matches!(item.property("type"), Some(Js::String(kind)) if kind == "text")
                && let Some(Js::String(text)) = item.property("text")
            {
                candidate = Some(text.clone());
                break;
            }
        }
    }
    candidate.and_then(|message| sanitize_server_message(&message, token))
}

fn sanitize_server_message(message: &str, token: &str) -> Option<String> {
    let redacted = if token.is_empty() {
        message.to_owned()
    } else {
        message.replace(token, "[REDACTED]")
    };
    let mut out = String::with_capacity(redacted.len());
    for character in redacted.chars() {
        if character.is_control() || matches!(character, '\u{2028}' | '\u{2029}') {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(character);
        }
    }
    let text = out.trim();
    if text.is_empty() {
        return None;
    }
    if text.chars().count() <= MAX_SERVER_ERROR_CHARS {
        return Some(text.to_owned());
    }
    let mut truncated: String = text.chars().take(MAX_SERVER_ERROR_CHARS - 1).collect();
    truncated.truncate(truncated.trim_end().len());
    truncated.push('\u{2026}');
    Some(truncated)
}

impl Client<'_> {
    fn rpc(
        &mut self,
        method: &str,
        params: Js,
        show_server_error: bool,
    ) -> Result<Option<Js>, String> {
        self.request_id += 1;
        let label = if method == "tools/call" {
            js::to_js_string(params.property("name"))
        } else {
            method.to_owned()
        };
        let body = object([
            ("jsonrpc", Js::from("2.0")),
            ("id", Js::from(self.request_id)),
            ("method", Js::from(method)),
            ("params", params),
        ]);
        let authorization = format!("Bearer {}", self.token);
        let Some(authorization) = fetch_header_value(&authorization) else {
            return Err(
                "Headers.append: \"Bearer [REDACTED]\" is an invalid header value.".to_owned(),
            );
        };
        if self.http.is_none() {
            self.http = Some(
                Http::new(Some(REQUEST_TIMEOUT), false).map_err(|_| "fetch failed".to_owned())?,
            );
        }
        let http = self.http.as_ref().expect("initialised above");
        let response = http
            .send(
                "POST",
                self.endpoint,
                &[
                    ("authorization", authorization),
                    ("content-type", "application/json"),
                    ("accept", "application/json, text/event-stream"),
                ],
                Some(js::stringify(&body).into_bytes()),
            )
            .map_err(|error| match error {
                FetchError::Timeout => "The operation was aborted due to timeout".to_owned(),
                FetchError::Network => "fetch failed".to_owned(),
                FetchError::InvalidHeader(_) => {
                    "Headers.append: \"Bearer [REDACTED]\" is an invalid header value.".to_owned()
                }
            })?;
        if REDIRECT_STATUSES.contains(&response.status) {
            return Err("fetch failed".to_owned());
        }
        if !response.ok() {
            return Err(format!("MCP request failed with HTTP {}.", response.status));
        }
        let text = response.text();
        let result = js::parse(&text).map_err(|error| js::parse_error_message(&text, &error))?;
        let failed = js::truthy(js::get(Some(&result), "error")?)
            || js::truthy(js::get_opt(js::get(Some(&result), "result")?, "isError"));
        if failed {
            if show_server_error && let Some(message) = server_error_message(&result, self.token) {
                return Err(message);
            }
            return Err(format!(
                "MCP {label} failed. Check source configuration and publisher permissions."
            ));
        }
        Ok(result.property("result").cloned())
    }

    fn call(&mut self, name: &str, args: Js, show_server_error: bool) -> Result<Js, String> {
        let result = self.rpc(
            "tools/call",
            object([("name", Js::from(name)), ("arguments", args)]),
            show_server_error,
        )?;
        let structured = js::get(result.as_ref(), "structuredContent")?;
        if js::truthy(structured) {
            return Ok(structured.cloned().unwrap_or(Js::Null));
        }
        let text = match js::get(result.as_ref(), "content")? {
            None | Some(Js::Null) => None,
            Some(Js::Array(items)) => {
                let mut found = None;
                for item in items {
                    if js::is_str(js::get(Some(item), "type")?, "text") {
                        found = Some(item);
                        break;
                    }
                }
                js::get_opt(found, "text")
            }
            Some(_) => return Err("result.content?.find is not a function".to_owned()),
        };
        match text {
            Some(Js::String(text)) => {
                js::parse(text).map_err(|error| js::parse_error_message(text, &error))
            }
            _ => Err(format!("MCP {name} returned no structured result.")),
        }
    }
}

/// `for (const item of value ?? [])`.
fn iterate(value: Option<&Js>, label: &str) -> Result<Vec<Js>, String> {
    match value {
        None | Some(Js::Null) => Ok(Vec::new()),
        Some(Js::Array(items)) => Ok(items.clone()),
        Some(Js::String(text)) => Ok(text.chars().map(|c| Js::String(c.to_string())).collect()),
        Some(_) => Err(format!("{label} is not iterable")),
    }
}

/// `Object.hasOwn(target, key)`.
fn has_own(target: Option<&Js>, key: &Js) -> Result<bool, String> {
    let key = js::to_js_string(Some(key));
    match target {
        None | Some(Js::Null) => Err("Cannot convert undefined or null to object".to_owned()),
        Some(Js::Object(object)) => Ok(object.get(&key).is_some()),
        Some(Js::Array(items)) => Ok(key == "length"
            || key
                .parse::<usize>()
                .is_ok_and(|index| index < items.len() && index.to_string() == key)),
        Some(Js::String(text)) => Ok(key == "length"
            || key.parse::<usize>().is_ok_and(|index| {
                index < text.encode_utf16().count() && index.to_string() == key
            })),
        Some(_) => Ok(false),
    }
}

fn publish(values: &Values, token: Option<&str>) -> Result<String, String> {
    let token = token
        .filter(|token| !token.is_empty())
        .ok_or_else(|| format!("Set {TOKEN_ENV} through your secret manager."))?;
    let (Some(mcp), Some(html_path), Some(bindings_path), Some(title)) = (
        given(values.mcp.as_ref()),
        given(values.html.as_ref()),
        given(values.bindings.as_ref()),
        given(values.title.as_ref()),
    ) else {
        return Err(
            "Required arguments: --mcp, --html, --bindings, --title. Use --help for an example."
                .to_owned(),
        );
    };
    let endpoint = Url::parse(mcp).map_err(|_| "Invalid URL".to_owned())?;
    if !["http", "https"].contains(&endpoint.scheme())
        || !endpoint.username().is_empty()
        || endpoint
            .password()
            .is_some_and(|password| !password.is_empty())
        || endpoint
            .fragment()
            .is_some_and(|fragment| !fragment.is_empty())
        || endpoint.query().is_some_and(|query| !query.is_empty())
    {
        return Err(
            "--mcp must be an HTTP(S) endpoint without credentials, query or fragment.".to_owned(),
        );
    }
    // Validated before any file or network work, so a bad guard never reaches `initialize`.
    let expected_revision = match &values.expected_revision {
        Some(raw) => {
            if given(values.artifact_id.as_ref()).is_none() {
                return Err("--expected-revision requires --artifact-id.".to_owned());
            }
            Some(
                parse_expected_revision(raw)
                    .ok_or_else(|| "--expected-revision must be a positive integer.".to_owned())?,
            )
        }
        None => None,
    };
    let html = read_text(html_path)?;
    let manifest_text = read_text(bindings_path)?;
    let manifest = js::parse(&manifest_text)
        .map_err(|error| js::parse_error_message(&manifest_text, &error))?;
    let bindings = match js::get(Some(&manifest), "bindings")? {
        Some(Js::Object(bindings)) => bindings.clone(),
        _ => return Err("The bindings file must contain a bindings object.".to_owned()),
    };

    let mut client = Client {
        http: None,
        endpoint: endpoint.as_str(),
        token,
        request_id: 0,
    };
    client.rpc(
        "initialize",
        object([
            ("protocolVersion", Js::from("2025-06-18")),
            ("capabilities", Js::Object(Object::new())),
            (
                "clientInfo",
                object([
                    ("name", Js::from("artifact-data-publisher")),
                    ("version", Js::from("1.0.0")),
                ]),
            ),
        ]),
        false,
    )?;
    let org = given(values.org.as_ref());
    let discovery = client.call(
        "list_data_sources",
        match org {
            Some(org) => object([("org", Js::from(org))]),
            None => Js::Object(Object::new()),
        },
        false,
    )?;
    let sources = match js::get(Some(&discovery), "sources")? {
        Some(Js::Array(sources)) => sources.clone(),
        None => return Err("Cannot read properties of undefined (reading 'map')".to_owned()),
        Some(Js::Null) => return Err("Cannot read properties of null (reading 'map')".to_owned()),
        Some(_) => return Err("discovery.sources.map is not a function".to_owned()),
    };
    let mut by_id: Vec<(Option<&Js>, &Js)> = Vec::new();
    for source in &sources {
        by_id.push((js::get(Some(source), "id")?, source));
    }
    for binding in bindings.values() {
        let wanted = js::get(Some(binding), "source")?;
        let Some((_, source)) = by_id
            .iter()
            .rev()
            .find(|(id, _)| js::same_value_zero(*id, wanted))
        else {
            return Err("A bound source is unavailable to this publisher. Check the source organization before publishing.".to_owned());
        };
        for operation in iterate(binding.property("operations"), "binding.operations")? {
            if !has_own(source.property("operations"), &operation)? {
                return Err("A binding requests an unavailable operation.".to_owned());
            }
        }
        for subscription in iterate(binding.property("subscriptions"), "binding.subscriptions")? {
            if !has_own(source.property("subscriptions"), &subscription)? {
                return Err("A binding requests an unavailable subscription.".to_owned());
            }
        }
    }

    let description = given(values.description.as_ref());
    let publication = if let Some(artifact_id) = given(values.artifact_id.as_ref()) {
        let mut args = Object::new();
        args.insert("id", Js::from(artifact_id));
        args.insert("html", Js::from(html.as_str()));
        args.insert("title", Js::from(title));
        if let Some(description) = description {
            args.insert("description", Js::from(description));
        }
        if let Some(expected_revision) = expected_revision {
            args.insert("expected_revision", Js::from(expected_revision));
        }
        args.insert("bindings", Js::Object(bindings.clone()));
        client.call(
            "update_artifact",
            Js::Object(args),
            expected_revision.is_some(),
        )?
    } else {
        let mut args = Object::new();
        args.insert("html", Js::from(html.as_str()));
        args.insert("title", Js::from(title));
        if let Some(description) = description {
            args.insert("description", Js::from(description));
        }
        if let Some(org) = org {
            args.insert("org", Js::from(org));
        }
        args.insert("bindings", Js::Object(bindings.clone()));
        client.call("publish_artifact", Js::Object(args), false)?
    };
    if publication.property("bindings").is_none() {
        return Err("The server did not confirm the bindings.".to_owned());
    }
    // `publication.id ?? values["artifact-id"]`
    let artifact_id = match js::get(Some(&publication), "id")? {
        Some(id) if *id != Js::Null => Some(id.clone()),
        _ => values.artifact_id.clone().map(Js::String),
    };
    let mut summary = Object::new();
    if let Some(id) = artifact_id {
        summary.insert("id", id);
    }
    if let Some(url) = publication.property("url") {
        summary.insert("url", url.clone());
    }
    summary.insert(
        "bindings",
        Js::Array(bindings.keys().map(Js::from).collect()),
    );
    Ok(js::stringify_pretty(&Js::Object(summary)))
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::{Value, json};

    use crate::ops::mock_http::{MockServer, Recorded, Reply};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn parse_error(list: &[&str]) -> String {
        parse_args(&args(list)).expect_err("parseArgs rejects these arguments")
    }

    #[test]
    fn flags_parse_like_node_parse_args() {
        let values = parse_args(&args(&[
            "--mcp=http://a/mcp",
            "--html",
            "-",
            "--title=-x",
            "--title",
            "T",
            "--description=",
            "--help",
        ]))
        .unwrap();
        assert_eq!(values.mcp.as_deref(), Some("http://a/mcp"));
        assert_eq!(values.html.as_deref(), Some("-"));
        assert_eq!(values.title.as_deref(), Some("T"));
        assert_eq!(values.description.as_deref(), Some(""));
        assert!(values.help);
    }

    #[test]
    fn flag_errors_match_node_parse_args() {
        assert_eq!(
            parse_error(&["--foo"]),
            "TypeError [ERR_PARSE_ARGS_UNKNOWN_OPTION]: Unknown option '--foo'"
        );
        assert_eq!(
            parse_error(&["--=x"]),
            "TypeError [ERR_PARSE_ARGS_UNKNOWN_OPTION]: Unknown option '--=x'"
        );
        assert_eq!(
            parse_error(&["-abc"]),
            "TypeError [ERR_PARSE_ARGS_UNKNOWN_OPTION]: Unknown option '-a'"
        );
        assert_eq!(
            parse_error(&["-h"]),
            "TypeError [ERR_PARSE_ARGS_UNKNOWN_OPTION]: Unknown option '-h'"
        );
        assert_eq!(
            parse_error(&["--help", "--foo=1"]),
            "TypeError [ERR_PARSE_ARGS_UNKNOWN_OPTION]: Unknown option '--foo'"
        );
        assert_eq!(
            parse_error(&["x"]),
            "TypeError [ERR_PARSE_ARGS_UNEXPECTED_POSITIONAL]: Unexpected argument 'x'. This command does not take positional arguments"
        );
        assert_eq!(
            parse_error(&["--", "x"]),
            "TypeError [ERR_PARSE_ARGS_UNEXPECTED_POSITIONAL]: Unexpected argument 'x'. This command does not take positional arguments"
        );
        assert_eq!(
            parse_error(&["--mcp"]),
            "TypeError [ERR_PARSE_ARGS_INVALID_OPTION_VALUE]: Option '--mcp <value>' argument missing"
        );
        assert_eq!(
            parse_error(&["--help=1"]),
            "TypeError [ERR_PARSE_ARGS_INVALID_OPTION_VALUE]: Option '--help' does not take an argument"
        );
        assert_eq!(
            parse_error(&["--title", "-x"]),
            "TypeError [ERR_PARSE_ARGS_INVALID_OPTION_VALUE]: Option '--title' argument is ambiguous.\nDid you forget to specify the option argument for '--title'?\nTo specify an option argument starting with a dash use '--title=-XYZ'."
        );
    }

    #[test]
    fn expected_revision_flag_parses_like_other_string_flags() {
        let values =
            parse_args(&args(&["--expected-revision=7", "--expected-revision", ""])).unwrap();
        assert_eq!(values.expected_revision.as_deref(), Some(""));
        assert_eq!(
            parse_error(&["--expected-revision"]),
            "TypeError [ERR_PARSE_ARGS_INVALID_OPTION_VALUE]: Option '--expected-revision <value>' argument missing"
        );
    }

    #[test]
    fn parse_expected_revision_accepts_only_canonical_positive_integers() {
        assert_eq!(parse_expected_revision("1"), Some(1));
        assert_eq!(
            parse_expected_revision("9007199254740991"),
            Some(MAX_EXACT_REVISION)
        );
        for invalid in [
            "",
            "0",
            "-1",
            "+1",
            "01",
            "00",
            "1.0",
            "1e2",
            " 1",
            "1 ",
            "1_0",
            "0x10",
            "abc",
            "9007199254740992",
            "18446744073709551616",
            "99999999999999999999999999999999",
        ] {
            assert_eq!(parse_expected_revision(invalid), None, "{invalid:?}");
        }
    }

    #[test]
    fn sanitize_server_message_redacts_controls_and_truncates() {
        assert_eq!(
            sanitize_server_message("bad Bearer tok-123\u{1b}[31m\nnext", "tok-123"),
            Some("bad Bearer [REDACTED] [31m next".to_owned())
        );
        assert_eq!(
            sanitize_server_message("tok-123", "tok-123"),
            Some("[REDACTED]".to_owned())
        );
        assert_eq!(sanitize_server_message(" \u{1} ", "tok"), None);
        let long = "x".repeat(MAX_SERVER_ERROR_CHARS + 50);
        let truncated = sanitize_server_message(&long, "tok").unwrap();
        assert_eq!(truncated.chars().count(), MAX_SERVER_ERROR_CHARS);
        assert!(truncated.ends_with('\u{2026}'));
        assert_eq!(
            sanitize_server_message("short", "tok"),
            Some("short".to_owned())
        );
    }

    const TEST_TOKEN: &str = "artifact_tok_testSECRET";
    const CONFLICT_MESSAGE: &str =
        "Artifact changed during update; fetch its current revision and retry";

    /// How the mock answers `update_artifact`. `Conflict` uses the server's real
    /// form: a `result` with `isError: true` and a text content block (see
    /// `src/mcp/protocol.rs::tool_error`), not a top-level JSON-RPC `error`.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum UpdateReply {
        Success,
        SuccessWithoutBindings,
        Conflict,
        RpcError,
        Hostile,
    }

    fn rpc_result(id: Value, result: Value) -> Reply {
        Reply::json(200, &json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    fn tool_ok(structured: Value) -> Value {
        json!({
            "structuredContent": structured,
            "content": [{"type": "text", "text": "ok"}],
        })
    }

    fn serve(request: &Recorded, update: UpdateReply) -> Reply {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let id = body["id"].clone();
        let name = if body["method"] == "tools/call" {
            body["params"]["name"].as_str().unwrap_or_default()
        } else {
            body["method"].as_str().unwrap_or_default()
        };
        match name {
            "initialize" => rpc_result(
                id,
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "mock", "version": "0.0.0"}
                }),
            ),
            "list_data_sources" => rpc_result(
                id,
                tool_ok(json!({"sources": [{
                    "id": "ci", "operations": {"status": {}}, "subscriptions": {}
                }]})),
            ),
            "update_artifact" => match update {
                UpdateReply::Success => rpc_result(
                    id,
                    tool_ok(json!({
                        "id": body["params"]["arguments"]["id"],
                        "url": "https://artifacts.example.com/a/abc123def",
                        "revision": 7,
                        "bindings": {}
                    })),
                ),
                UpdateReply::SuccessWithoutBindings => rpc_result(
                    id,
                    tool_ok(json!({
                        "id": body["params"]["arguments"]["id"],
                        "url": "https://artifacts.example.com/a/abc123def",
                        "revision": 7
                    })),
                ),
                UpdateReply::Conflict => rpc_result(
                    id,
                    json!({
                        "isError": true,
                        "content": [{"type": "text", "text": CONFLICT_MESSAGE}]
                    }),
                ),
                UpdateReply::RpcError => Reply::json(
                    200,
                    &json!({"jsonrpc": "2.0", "id": id, "error": {
                        "code": -32602, "message": "server says the revision is stale"
                    }}),
                ),
                UpdateReply::Hostile => rpc_result(
                    id,
                    json!({
                        "isError": true,
                        "content": [{"type": "text", "text": format!(
                            "bad\u{1b}[31m Bearer {TEST_TOKEN} {}",
                            "x".repeat(300)
                        )}]
                    }),
                ),
            },
            "publish_artifact" => rpc_result(
                id,
                tool_ok(json!({
                    "id": "a1b2c3d4e5",
                    "url": "https://artifacts.example.com/a/a1b2c3d4e5",
                    "revision": 1,
                    "bindings": {}
                })),
            ),
            _ => Reply::json(
                200,
                &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "unknown"}}),
            ),
        }
    }

    /// A scratch directory removed on drop.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            use std::hash::{BuildHasher, RandomState};
            let suffix = RandomState::new().hash_one((label, std::process::id()));
            let path = std::env::temp_dir().join(format!("xtask-publish-unit-{label}-{suffix:x}"));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Outcome {
        ok: bool,
        stdout: String,
        stderr: String,
        requests: Vec<Recorded>,
    }

    fn invoke(extra: &[&str], update: UpdateReply) -> Outcome {
        let dir = Scratch::new("run");
        std::fs::write(dir.0.join("page.html"), "<p>hi</p>").unwrap();
        std::fs::write(dir.0.join("bindings.json"), r#"{"bindings": {}}"#).unwrap();
        let server = MockServer::start(move |request| serve(request, update));
        let mut argv: Vec<String> = vec![
            "--mcp".to_owned(),
            format!("{}/mcp", server.base()),
            "--html".to_owned(),
            dir.0.join("page.html").to_string_lossy().into_owned(),
            "--bindings".to_owned(),
            dir.0.join("bindings.json").to_string_lossy().into_owned(),
            "--title".to_owned(),
            "T".to_owned(),
        ];
        argv.extend(extra.iter().map(|arg| (*arg).to_owned()));
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let ok = run(&argv, Some(TEST_TOKEN), &mut out, &mut err);
        Outcome {
            ok,
            stdout: String::from_utf8(out).unwrap(),
            stderr: String::from_utf8(err).unwrap(),
            requests: server.requests(),
        }
    }

    fn tool_calls(requests: &[Recorded]) -> Vec<String> {
        requests
            .iter()
            .map(|request| {
                let body: Value = serde_json::from_str(&request.body_text()).unwrap();
                format!(
                    "{} {}",
                    body["method"].as_str().unwrap_or_default(),
                    body["params"]["name"].as_str().unwrap_or_default()
                )
            })
            .collect()
    }

    fn update_arguments(requests: &[Recorded]) -> Value {
        requests
            .iter()
            .find_map(|request| {
                let body: Value = serde_json::from_str(&request.body_text()).ok()?;
                (body["params"]["name"].as_str() == Some("update_artifact"))
                    .then(|| body["params"]["arguments"].clone())
            })
            .expect("an update_artifact request")
    }

    #[test]
    fn expected_revision_is_sent_as_a_number_on_update() {
        let outcome = invoke(
            &["--artifact-id", "abc123def", "--expected-revision", "7"],
            UpdateReply::Success,
        );
        assert!(outcome.ok, "{}", outcome.stderr);
        assert_eq!(
            tool_calls(&outcome.requests),
            [
                "initialize ",
                "tools/call list_data_sources",
                "tools/call update_artifact"
            ]
        );
        let arguments = update_arguments(&outcome.requests);
        assert!(arguments.get("bindings").is_some_and(Value::is_object));
        assert_eq!(arguments["expected_revision"].as_u64(), Some(7));
        assert!(arguments["expected_revision"].is_number());
        let raw = outcome
            .requests
            .iter()
            .find(|request| {
                serde_json::from_str::<Value>(&request.body_text())
                    .is_ok_and(|body| body["params"]["name"] == "update_artifact")
            })
            .unwrap();
        assert!(
            raw.body_text().contains("\"expected_revision\":7"),
            "{}",
            raw.body_text()
        );
    }

    #[test]
    fn expected_revision_absent_by_default_on_update() {
        let outcome = invoke(&["--artifact-id", "abc123def"], UpdateReply::Success);
        assert!(outcome.ok, "{}", outcome.stderr);
        assert!(
            update_arguments(&outcome.requests)
                .get("expected_revision")
                .is_none()
        );
    }

    #[test]
    fn invalid_expected_revision_values_are_rejected_before_any_network_call() {
        let invalid: &[&[&str]] = &[
            &["--artifact-id", "abc", "--expected-revision", ""],
            &["--artifact-id", "abc", "--expected-revision="],
            &["--artifact-id", "abc", "--expected-revision", "0"],
            &["--artifact-id", "abc", "--expected-revision=-1"],
            &["--artifact-id", "abc", "--expected-revision", "+1"],
            &["--artifact-id", "abc", "--expected-revision", "01"],
            &["--artifact-id", "abc", "--expected-revision", "1.0"],
            &["--artifact-id", "abc", "--expected-revision", "1e2"],
            &["--artifact-id", "abc", "--expected-revision", " 1"],
            &["--artifact-id", "abc", "--expected-revision", "1 "],
            &["--artifact-id", "abc", "--expected-revision", "abc"],
            &["--artifact-id", "abc", "--expected-revision", "1_0"],
            &["--artifact-id", "abc", "--expected-revision", "0x10"],
            &[
                "--artifact-id",
                "abc",
                "--expected-revision",
                "18446744073709551616",
            ],
            &[
                "--artifact-id",
                "abc",
                "--expected-revision",
                "99999999999999999999999999999999",
            ],
        ];
        for extra in invalid {
            let outcome = invoke(extra, UpdateReply::Success);
            assert!(!outcome.ok, "{extra:?} should be rejected");
            assert_eq!(outcome.stdout, "", "{extra:?}");
            assert_eq!(
                outcome.stderr, "--expected-revision must be a positive integer.\n",
                "{extra:?}"
            );
            assert!(outcome.requests.is_empty(), "{extra:?} made a network call");
        }
    }

    #[test]
    fn expected_revision_without_artifact_id_is_rejected_before_any_network_call() {
        for extra in [
            &["--expected-revision", "2"][..],
            &["--expected-revision=2"][..],
            &["--artifact-id=", "--expected-revision", "2"][..],
        ] {
            let outcome = invoke(extra, UpdateReply::Success);
            assert!(!outcome.ok, "{extra:?} should be rejected");
            assert_eq!(outcome.stdout, "", "{extra:?}");
            assert_eq!(
                outcome.stderr, "--expected-revision requires --artifact-id.\n",
                "{extra:?}"
            );
            assert!(outcome.requests.is_empty(), "{extra:?} made a network call");
        }
    }

    #[test]
    fn duplicate_expected_revision_uses_the_last_value() {
        let outcome = invoke(
            &[
                "--artifact-id",
                "abc",
                "--expected-revision",
                "2",
                "--expected-revision",
                "3",
            ],
            UpdateReply::Success,
        );
        assert!(outcome.ok, "{}", outcome.stderr);
        assert_eq!(
            update_arguments(&outcome.requests)["expected_revision"].as_u64(),
            Some(3)
        );
    }

    #[test]
    fn expected_revision_accepts_the_inline_equals_form() {
        let outcome = invoke(
            &["--artifact-id=abc", "--expected-revision=4"],
            UpdateReply::Success,
        );
        assert!(outcome.ok, "{}", outcome.stderr);
        assert_eq!(
            update_arguments(&outcome.requests)["expected_revision"].as_u64(),
            Some(4)
        );
    }

    #[test]
    fn conflict_on_guarded_update_shows_server_message_and_skips_bindings() {
        let outcome = invoke(
            &["--artifact-id", "abc", "--expected-revision", "2"],
            UpdateReply::Conflict,
        );
        assert!(!outcome.ok);
        assert_eq!(outcome.stdout, "");
        assert_eq!(outcome.stderr, format!("{CONFLICT_MESSAGE}\n"));
        assert_eq!(
            tool_calls(&outcome.requests),
            [
                "initialize ",
                "tools/call list_data_sources",
                "tools/call update_artifact"
            ]
        );
        assert_eq!(
            update_arguments(&outcome.requests)["expected_revision"].as_u64(),
            Some(2)
        );
    }

    #[test]
    fn conflict_without_expected_revision_keeps_the_generic_message() {
        let outcome = invoke(&["--artifact-id", "abc"], UpdateReply::Conflict);
        assert!(!outcome.ok);
        assert_eq!(
            outcome.stderr,
            "MCP update_artifact failed. Check source configuration and publisher permissions.\n"
        );
        assert_eq!(
            tool_calls(&outcome.requests),
            [
                "initialize ",
                "tools/call list_data_sources",
                "tools/call update_artifact"
            ]
        );
    }

    #[test]
    fn rpc_error_on_guarded_update_shows_server_message_and_skips_bindings() {
        let outcome = invoke(
            &["--artifact-id", "abc", "--expected-revision", "2"],
            UpdateReply::RpcError,
        );
        assert!(!outcome.ok);
        assert_eq!(outcome.stderr, "server says the revision is stale\n");
        assert_eq!(
            tool_calls(&outcome.requests),
            [
                "initialize ",
                "tools/call list_data_sources",
                "tools/call update_artifact"
            ]
        );
    }

    #[test]
    fn an_update_reply_without_bindings_fails() {
        let outcome = invoke(
            &["--artifact-id", "abc"],
            UpdateReply::SuccessWithoutBindings,
        );
        assert!(!outcome.ok);
        assert_eq!(outcome.stdout, "");
        assert_eq!(outcome.stderr, "The server did not confirm the bindings.\n");
    }

    #[test]
    fn hostile_server_error_on_guarded_update_is_sanitised() {
        let outcome = invoke(
            &["--artifact-id", "abc", "--expected-revision", "2"],
            UpdateReply::Hostile,
        );
        assert!(!outcome.ok);
        assert!(!outcome.stdout.contains(TEST_TOKEN));
        assert!(!outcome.stderr.contains(TEST_TOKEN));
        assert!(outcome.stderr.starts_with("bad"), "{}", outcome.stderr);
        assert!(outcome.stderr.contains("[REDACTED]"), "{}", outcome.stderr);
        assert!(
            !outcome.stderr.chars().any(|c| c.is_control() && c != '\n'),
            "{}",
            outcome.stderr
        );
        assert!(outcome.stderr.lines().count() <= 1, "{}", outcome.stderr);
        assert!(outcome.stderr.chars().count() <= 201, "{}", outcome.stderr);
        assert_eq!(
            tool_calls(&outcome.requests),
            [
                "initialize ",
                "tools/call list_data_sources",
                "tools/call update_artifact"
            ]
        );
    }
}
