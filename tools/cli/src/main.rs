//! `nocturne` agent-first CLI: every command emits one deterministic JSON envelope.

mod envelope;
mod probe;

use std::path::{Path, PathBuf};
use std::process::Command;

use envelope::{Envelope, ErrorInfo};
use nocturne_world::{handle_command_json, parse_json, push_json_string, World};

/// Progressive JSON description of the whole command tree, flags and output schemas.
pub const COMMANDS_JSON: &str = r#"{"version":1,"envelope":{"fields":{"ok":"bool","command":"string","value":"any","files":["string"],"error":"{code,message,expected,hint}|null"}},"commands":[{"name":"commands","summary":"Print this command tree, flags and expected output schemas as JSON.","args":[],"flags":[],"value_schema":{"type":"object","fields":{"version":"u32","envelope":"object","commands":["command"]}}},{"name":"probe-image","summary":"Decode a PNG and report dimensions, linear luminance and sRGB luma stats, mean RGB, dark/bright fractions and exact requested pixel values.","args":[{"name":"path.png","type":"path","required":true,"description":"PNG file to decode"}],"flags":[{"name":"--pixels","type":"x1,y1;x2,y2","required":false,"description":"Semicolon-separated zero-based top-left pixel coordinates to sample exactly"}],"value_schema":{"type":"object","fields":{"width":"u32","height":"u32","pixel_count":"usize","linear_luma":{"mean":"f64","min":"f64","max":"f64","p50":"f64","p95":"f64"},"srgb_luma":{"mean":"f64","min":"f64","max":"f64","p50":"f64","p95":"f64"},"mean_rgb":["f64","sRGB"],"mean_rgb_linear":["f64","linear"],"dark_fraction":"f64","bright_fraction":"f64","dark_threshold":"0.02","bright_threshold":"0.95","requested_pixels":[{"x":"u32","y":"u32","rgb8":["u8;4"],"srgb":["f64;3"],"linear":["f64;3"],"srgb_luma":"f64","linear_luma":"f64"}]}}},{"name":"world-run","summary":"Execute a JSON array of world commands sequentially on a fresh deterministic World and print per-step values/events plus final WorldStats.","args":[{"name":"script.json","type":"path","required":false,"description":"JSON array file of command objects (or use --inline)"}],"flags":[{"name":"--inline","type":"json-array","required":false,"description":"Inline JSON array of command objects instead of a file"},{"name":"--continue-on-error","type":"bool","required":false,"description":"Run all commands instead of stopping at the first error"}],"value_schema":{"type":"object","fields":{"stats":"WorldStats","steps":[{"index":"usize","ok":"bool","value":"any","events":["WorldEvent"],"error":"object|null"}],"step_count":"usize","stopped_at":"usize|null"}}},{"name":"accept","summary":"Run check_docs.py, check_arch.py and the headless acceptance cargo tests; any check that cannot be executed is a hard failure.","args":[],"flags":[{"name":"--skip-gpu","type":"bool","required":false,"description":"Run the headless acceptance suite without GPU work"}],"value_schema":{"type":"object","fields":{"skip_gpu":"bool","checks":[{"name":"string","command":"string","exit_code":"i32|null","ok":"bool","stdout_tail":"string","stderr_tail":"string"}]}}}],"command_rules":{"world_commands":["spawn","despawn","set_transform","set_velocity","step","query_entity","list_entities","world_stats"],"entity_handle":"{\"index\":u32,\"generation\":u32} or [u32,u32]","step_limits":{"ticks":"0..=10000","dt":"0 < dt <= 1.0"},"error_codes":["malformed_json","missing_field","invalid_field","invalid_command","unknown_command","unknown_entity","dead_entity","stale_entity","non_finite","invalid_scale","invalid_rotation","invalid_bounds","invalid_light","invalid_dt","out_of_range"]}}"#;

/// Return the command discovery JSON value.
pub fn commands_json() -> &'static str {
    COMMANDS_JSON
}

fn failure(command: &str, code: &str, message: impl Into<String>, expected: impl Into<String>, hint: impl Into<String>) -> Envelope {
    Envelope::failure(command, ErrorInfo::new(code, message, expected, hint))
}

/// Dispatch CLI arguments (without argv[0]) into one envelope.
pub fn run_cli(args: &[String]) -> Envelope {
    let Some(command) = args.first() else {
        return failure(
            "nocturne",
            "missing_command",
            "no command was given",
            "one of commands, probe-image, world-run, accept",
            "run `nocturne commands` to inspect the command tree",
        );
    };
    let rest = &args[1..];
    match command.as_str() {
        "commands" => {
            if !rest.is_empty() {
                return failure(
                    "commands",
                    "unexpected_argument",
                    format!("commands takes no arguments, got {:?}", rest[0]),
                    "no extra arguments",
                    "run `nocturne commands` with no flags",
                );
            }
            Envelope::success("commands", commands_json(), Vec::new())
        }
        "probe-image" => run_probe_cli(rest),
        "world-run" => run_world_cli(rest),
        "accept" => run_accept_cli(rest),
        "help" | "--help" => Envelope::success("help", commands_json(), Vec::new()),
        other => failure(
            other,
            "unknown_command",
            format!("unknown CLI command \"{other}\""),
            "one of commands, probe-image, world-run, accept",
            "run `nocturne commands` to list every command and flag",
        ),
    }
}

fn run_probe_cli(args: &[String]) -> Envelope {
    let mut path: Option<String> = None;
    let mut pixels_spec: Option<String> = None;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--pixels" {
            if i + 1 >= args.len() {
                return failure(
                    "probe-image",
                    "missing_argument",
                    "--pixels requires a value",
                    "x1,y1;x2,y2",
                    "pass --pixels 640,400;100,100",
                );
            }
            pixels_spec = Some(args[i + 1].clone());
            i += 2;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--pixels=") {
            pixels_spec = Some(value.to_string());
            i += 1;
            continue;
        }
        if arg.starts_with("--") {
            return failure(
                "probe-image",
                "unexpected_argument",
                format!("unknown flag {arg}"),
                "--pixels x1,y1;x2,y2",
                "run `nocturne commands` for the supported flags",
            );
        }
        if path.is_some() {
            return failure(
                "probe-image",
                "unexpected_argument",
                format!("unexpected extra argument {arg}"),
                "probe-image <path.png> [--pixels x,y;...]",
                "provide exactly one PNG path",
            );
        }
        path = Some(arg.clone());
        i += 1;
    }
    let Some(path) = path else {
        return failure(
            "probe-image",
            "missing_argument",
            "probe-image requires a PNG path",
            "probe-image <path.png> [--pixels x1,y1;x2,y2]",
            "pass the path to an existing PNG file",
        );
    };
    let pixels = match pixels_spec {
        Some(spec) => match probe::parse_pixel_spec(&spec) {
            Ok(list) => list,
            Err(err) => return Envelope::failure("probe-image", err),
        },
        None => Vec::new(),
    };
    match probe::probe_image(Path::new(&path), &pixels) {
        Ok(value) => Envelope::success("probe-image", value, Vec::new()),
        Err(err) => Envelope::failure("probe-image", err),
    }
}

fn run_world_cli(args: &[String]) -> Envelope {
    let mut file: Option<String> = None;
    let mut inline: Option<String> = None;
    let mut continue_on_error = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--continue-on-error" {
            continue_on_error = true;
            i += 1;
            continue;
        }
        if arg == "--inline" {
            if i + 1 >= args.len() {
                return failure(
                    "world-run",
                    "missing_argument",
                    "--inline requires a JSON array value",
                    "[{\"cmd\":\"world_stats\"}]",
                    "pass a JSON array of command objects after --inline",
                );
            }
            inline = Some(args[i + 1].clone());
            i += 2;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--inline=") {
            inline = Some(value.to_string());
            i += 1;
            continue;
        }
        if arg.starts_with("--") {
            return failure(
                "world-run",
                "unexpected_argument",
                format!("unknown flag {arg}"),
                "world-run <script.json> [--continue-on-error] or world-run --inline '<json array>'",
                "run `nocturne commands` for the supported flags",
            );
        }
        if file.is_some() {
            return failure(
                "world-run",
                "unexpected_argument",
                format!("unexpected extra argument {arg}"),
                "world-run <script.json>",
                "provide exactly one script path or --inline",
            );
        }
        file = Some(arg.clone());
        i += 1;
    }
    if file.is_some() && inline.is_some() {
        return failure(
            "world-run",
            "conflicting_arguments",
            "both a script file and --inline were provided",
            "either <script.json> or --inline '<json array>'",
            "choose one command source",
        );
    }
    let source = if let Some(inline) = inline {
        inline
    } else if let Some(path) = file {
        match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                return failure(
                    "world-run",
                    "script_not_found",
                    format!("cannot read script \"{path}\": {e}"),
                    "a readable JSON array file",
                    "check the script path exists and is readable",
                );
            }
        }
    } else {
        return failure(
            "world-run",
            "missing_argument",
            "world-run requires a script path or --inline",
            "world-run <script.json> [--continue-on-error]",
            "pass a JSON array file or --inline '[{\"cmd\":\"world_stats\"}]'",
        );
    };
    let (ok, value, error) = run_script(&source, continue_on_error);
    match (ok, error) {
        (true, None) => Envelope::success("world-run", value, Vec::new()),
        (_, Some(err)) => Envelope::failure_with_value("world-run", value, err),
        (false, None) => failure(
            "world-run",
            "script_failed",
            "script failed without an error detail",
            "successful script execution",
            "inspect the steps array",
        ),
    }
}

/// Execute a JSON array of command objects on a fresh deterministic [`World`].
/// Returns `(ok, value_json, first_error)`.
pub fn run_script(source: &str, continue_on_error: bool) -> (bool, String, Option<ErrorInfo>) {
    let invalid = |message: String| {
        ErrorInfo::new(
            "invalid_script",
            message,
            "a JSON array of command objects such as [{\"cmd\":\"world_stats\"}]",
            "wrap the command list in square brackets with valid JSON",
        )
    };
    let parsed = match parse_json(source) {
        Ok(v) => v,
        Err(msg) => return (false, "null".into(), Some(invalid(format!("script is not valid JSON: {msg}")))),
    };
    let Some(items) = parsed.as_array() else {
        return (
            false,
            "null".into(),
            Some(invalid("script top level must be a JSON array".into())),
        );
    };
    let mut world = World::new();
    let mut steps_json = String::from("[");
    let mut step_count = 0usize;
    let mut first_error: Option<ErrorInfo> = None;
    let mut stopped_at: Option<usize> = None;
    let mut any_failed = false;

    for (index, item) in items.iter().enumerate() {
        let cmd_json = item.to_json_string();
        let result = handle_command_json(&mut world, &cmd_json);
        if !result.ok {
            any_failed = true;
            if let Some(err) = &result.error {
                if first_error.is_none() {
                    first_error = Some(ErrorInfo::new(
                        err.code.clone(),
                        err.message.clone(),
                        err.expected.clone(),
                        err.hint.clone(),
                    ));
                }
            }
            if !continue_on_error && stopped_at.is_none() {
                stopped_at = Some(index);
            }
        }
        if step_count > 0 {
            steps_json.push(',');
        }
        steps_json.push_str("{\"index\":");
        steps_json.push_str(&index.to_string());
        steps_json.push_str(",\"ok\":");
        steps_json.push_str(if result.ok { "true" } else { "false" });
        steps_json.push_str(",\"value\":");
        steps_json.push_str(&result.value_json);
        steps_json.push_str(",\"events\":[");
        for (ei, event) in result.events.iter().enumerate() {
            if ei > 0 {
                steps_json.push(',');
            }
            steps_json.push_str(&event.to_json());
        }
        steps_json.push(']');
        if let Some(err) = &result.error {
            steps_json.push_str(",\"error\":");
            steps_json.push_str(&err.to_json());
        }
        steps_json.push('}');
        step_count += 1;
        if !result.ok && !continue_on_error {
            break;
        }
    }
    steps_json.push(']');

    let value = format!(
        "{{\"stats\":{},\"steps\":{},\"step_count\":{},\"stopped_at\":{}}}",
        world.stats().to_json(),
        steps_json,
        step_count,
        match stopped_at {
            Some(i) => i.to_string(),
            None => "null".into(),
        }
    );
    (!any_failed, value, first_error)
}

fn run_accept_cli(args: &[String]) -> Envelope {
    let mut skip_gpu = false;
    for arg in args {
        if arg == "--skip-gpu" {
            skip_gpu = true;
        } else {
            return failure(
                "accept",
                "unexpected_argument",
                format!("unknown argument {arg}"),
                "accept [--skip-gpu]",
                "run `nocturne commands` for the supported flags",
            );
        }
    }
    run_accept(skip_gpu)
}

struct CheckRun {
    name: &'static str,
    command: String,
    exit_code: Option<i32>,
    ok: bool,
    stdout_tail: String,
    stderr_tail: String,
}

impl CheckRun {
    fn to_json(&self) -> String {
        let mut out = String::from("{\"name\":");
        push_json_string(&mut out, self.name);
        out.push_str(",\"command\":");
        push_json_string(&mut out, &self.command);
        out.push_str(",\"exit_code\":");
        match self.exit_code {
            Some(code) => out.push_str(&code.to_string()),
            None => out.push_str("null"),
        }
        out.push_str(",\"ok\":");
        out.push_str(if self.ok { "true" } else { "false" });
        out.push_str(",\"stdout_tail\":");
        push_json_string(&mut out, &self.stdout_tail);
        out.push_str(",\"stderr_tail\":");
        push_json_string(&mut out, &self.stderr_tail);
        out.push('}');
        out
    }
}

fn find_workspace_root() -> PathBuf {
    let mut dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    loop {
        let manifest = dir.join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&manifest) {
            if text.contains("[workspace]") {
                return dir;
            }
        }
        match dir.parent() {
            Some(parent) if parent != dir => dir = parent.to_path_buf(),
            _ => break,
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn tail_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        s.chars().skip(count - max_chars).collect()
    }
}

fn execute_check(root: &Path, name: &'static str, program: &str, args: &[&str]) -> Result<CheckRun, ErrorInfo> {
    let command_display = format!("nice -n 10 {program} {}", args.join(" "));
    let output = Command::new("nice")
        .arg("-n")
        .arg("10")
        .arg(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| {
            ErrorInfo::new(
                "check_could_not_run",
                format!("could not execute `{command_display}` in {}: {e}", root.display()),
                "every acceptance check must be executable from the workspace root",
                "verify nice, python3 and cargo are installed and the workspace root contains tools/check_docs.py and tools/check_arch.py",
            )
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Ok(CheckRun {
        name,
        command: command_display,
        exit_code: output.status.code(),
        ok: output.status.success(),
        stdout_tail: tail_chars(&stdout, 1600),
        stderr_tail: tail_chars(&stderr, 1600),
    })
}

/// Run the full headless acceptance gate (docs, architecture, acceptance tests).
fn run_accept(skip_gpu: bool) -> Envelope {
    let root = find_workspace_root();
    let specs: [(&'static str, &str, &[&str]); 3] = [
        ("check_docs", "python3", &["tools/check_docs.py"]),
        ("check_arch", "python3", &["tools/check_arch.py"]),
        (
            "tests",
            "cargo",
            &[
                "test",
                "--release",
                "-p",
                "nocturne_world",
                "-p",
                "nocturne",
                "-p",
                "nocturne_cli",
            ],
        ),
    ];
    let mut runs: Vec<CheckRun> = Vec::new();
    for (name, program, args) in specs {
        match execute_check(&root, name, program, args) {
            Ok(run) => runs.push(run),
            Err(err) => {
                let mut value = String::from("{\"skip_gpu\":");
                value.push_str(if skip_gpu { "true" } else { "false" });
                value.push_str(",\"checks\":[");
                for (i, run) in runs.iter().enumerate() {
                    if i > 0 {
                        value.push(',');
                    }
                    value.push_str(&run.to_json());
                }
                value.push_str("]}");
                return Envelope::failure_with_value("accept", value, err);
            }
        }
    }
    let mut value = String::from("{\"skip_gpu\":");
    value.push_str(if skip_gpu { "true" } else { "false" });
    value.push_str(",\"checks\":[");
    for (i, run) in runs.iter().enumerate() {
        if i > 0 {
            value.push(',');
        }
        value.push_str(&run.to_json());
    }
    value.push_str("]}");

    if let Some(failed) = runs.iter().find(|r| !r.ok) {
        let code_text = failed
            .exit_code
            .map(|c| c.to_string())
            .unwrap_or_else(|| "signal/unknown".into());
        let err = ErrorInfo::new(
            "check_failed",
            format!("acceptance check `{}` failed (exit {code_text})", failed.name),
            "all acceptance checks exit 0",
            "inspect stdout_tail/stderr_tail or run the reported command manually",
        );
        Envelope::failure_with_value("accept", value, err)
    } else {
        Envelope::success("accept", value, Vec::new())
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let envelope = run_cli(&args);
    println!("{}", envelope.to_json());
    if !envelope.ok {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nocturne_world::parse_json;

    fn arg_list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn commands_discovery_json_is_valid_and_complete() {
        let value = parse_json(commands_json()).unwrap();
        assert_eq!(value.get("version").unwrap().as_f64(), Some(1.0));
        let commands = value.get("commands").unwrap().as_array().unwrap();
        let names: Vec<&str> = commands
            .iter()
            .map(|c| c.get("name").unwrap().as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["commands", "probe-image", "world-run", "accept"]);
        let rules = value.get("command_rules").unwrap();
        let world_cmds = rules.get("world_commands").unwrap().as_array().unwrap();
        assert_eq!(world_cmds.len(), 8);
        assert!(rules.get("error_codes").unwrap().as_array().unwrap().len() >= 10);
        assert!(rules.get("step_limits").is_some());
    }

    #[test]
    fn cli_commands_emits_valid_envelope() {
        let env = run_cli(&arg_list(&["commands"]));
        assert!(env.ok);
        assert_eq!(env.command, "commands");
        let parsed = parse_json(&env.to_json()).unwrap();
        assert_eq!(parsed.get("ok").unwrap().as_bool(), Some(true));
        assert!(parsed.get("value").unwrap().get("commands").is_some());
        assert!(parsed.get("error").unwrap() == &nocturne_world::JsonValue::Null);
    }

    #[test]
    fn cli_error_envelopes_for_unknown_and_bad_arguments() {
        let env = run_cli(&arg_list(&["frobnicate"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "unknown_command");
        assert!(env.to_json().contains("\"ok\":false"));

        let env = run_cli(&arg_list(&["commands", "--verbose"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "unexpected_argument");

        let env = run_cli(&arg_list(&["probe-image"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "missing_argument");

        let env = run_cli(&arg_list(&["world-run"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "missing_argument");

        let env = run_cli(&arg_list(&[]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "missing_command");
    }

    #[test]
    fn streamed_script_execution_is_deterministic_across_runs() {
        let script = r#"[
            {"cmd":"spawn","name":"mover","pos":[0,0,0],"velocity":[1,0,0]},
            {"cmd":"spawn","name":"light","pos":[2,3,4],"light":{"intensity":2,"radius":5}},
            {"cmd":"set_transform","entity":[0,1],"pos":[5,0,0]},
            {"cmd":"step","ticks":60,"dt":0.016666668},
            {"cmd":"query_entity","entity":[0,1]},
            {"cmd":"list_entities"},
            {"cmd":"world_stats"}
        ]"#;
        let (ok_a, value_a, err_a) = run_script(script, false);
        let (ok_b, value_b, err_b) = run_script(script, false);
        assert!(ok_a, "{err_a:?}");
        assert!(ok_b);
        assert!(err_a.is_none() && err_b.is_none());
        assert_eq!(value_a, value_b);
        let v = parse_json(&value_a).unwrap();
        assert_eq!(v.get("step_count").unwrap().as_f64(), Some(7.0));
        assert!(v.get("stopped_at").unwrap() == &nocturne_world::JsonValue::Null);
        let steps = v.get("steps").unwrap().as_array().unwrap();
        assert_eq!(steps[3].get("ok").unwrap().as_bool(), Some(true));
        let events = steps[3].get("events").unwrap().as_array().unwrap();
        assert_eq!(events[0].get("event").unwrap().as_str(), Some("stepped"));
        let stats = v.get("stats").unwrap();
        assert_eq!(stats.get("entities").unwrap().as_f64(), Some(2.0));
        assert_eq!(stats.get("transforms").unwrap().as_f64(), Some(2.0));
    }

    #[test]
    fn invalid_command_rejection_stops_and_reports_error() {
        let script = r#"[
            {"cmd":"spawn","name":"ok"},
            {"cmd":"teleport","entity":[0,1]},
            {"cmd":"spawn","name":"never"}
        ]"#;
        let (ok, value, error) = run_script(script, false);
        assert!(!ok);
        let err = error.unwrap();
        assert_eq!(err.code, "unknown_command");
        let v = parse_json(&value).unwrap();
        assert_eq!(v.get("step_count").unwrap().as_f64(), Some(2.0));
        assert_eq!(v.get("stopped_at").unwrap().as_f64(), Some(1.0));
        assert_eq!(v.get("stats").unwrap().get("entities").unwrap().as_f64(), Some(1.0));
        let steps = v.get("steps").unwrap().as_array().unwrap();
        assert_eq!(steps[1].get("ok").unwrap().as_bool(), Some(false));
        assert_eq!(
            steps[1].get("error").unwrap().get("code").unwrap().as_str(),
            Some("unknown_command")
        );
    }

    #[test]
    fn continue_on_error_runs_all_steps() {
        let script = r#"[
            {"cmd":"step","ticks":1,"dt":0},
            {"cmd":"spawn","name":"ok"},
            {"cmd":"world_stats"}
        ]"#;
        let (ok, value, error) = run_script(script, true);
        assert!(!ok);
        assert_eq!(error.unwrap().code, "invalid_dt");
        let v = parse_json(&value).unwrap();
        assert_eq!(v.get("step_count").unwrap().as_f64(), Some(3.0));
        assert!(v.get("stopped_at").unwrap() == &nocturne_world::JsonValue::Null);
        assert_eq!(v.get("stats").unwrap().get("entities").unwrap().as_f64(), Some(1.0));
    }

    #[test]
    fn world_run_invalid_script_and_missing_file_errors() {
        let (ok, _, err) = run_script("{\"cmd\":\"world_stats\"}", false);
        assert!(!ok);
        assert_eq!(err.unwrap().code, "invalid_script");
        let (ok, _, err) = run_script("[not json", false);
        assert!(!ok);
        assert_eq!(err.unwrap().code, "invalid_script");

        let env = run_cli(&arg_list(&["world-run", "/no/such/script_nocturne.json"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "script_not_found");
    }

    #[test]
    fn world_run_inline_cli_outputs_envelope() {
        let inline = r#"[{"cmd":"spawn","name":"a"},{"cmd":"world_stats"}]"#;
        let env = run_cli(&arg_list(&["world-run", "--inline", inline]));
        assert!(env.ok, "{:?}", env.error);
        let v = parse_json(&env.to_json()).unwrap();
        assert_eq!(v.get("ok").unwrap().as_bool(), Some(true));
        let value = v.get("value").unwrap();
        assert_eq!(value.get("stats").unwrap().get("entities").unwrap().as_f64(), Some(1.0));

        let file_env = run_cli(&arg_list(&["world-run", "--inline", inline, "--continue-on-error"]));
        assert!(file_env.ok);
    }

    #[test]
    fn probe_cli_rejects_bad_pixels_and_missing_path() {
        let env = run_cli(&arg_list(&["probe-image", "/no/such/file.png"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "file_not_found");

        let env = run_cli(&arg_list(&["probe-image", "/no/such/file.png", "--pixels", "abc"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "invalid_pixels");

        let env = run_cli(&arg_list(&["probe-image", "/no/such/file.png", "--pixels"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "missing_argument");
    }

    #[test]
    fn probe_cli_on_synthetic_png_returns_values() {
        let dir = std::env::temp_dir().join(format!("nocturne_cli_main_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("cli_probe.png");
        let file = std::fs::File::create(&path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 2, 1);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[0, 0, 0, 255, 255, 255, 255, 255])
            .unwrap();
        let env = run_cli(&arg_list(&[
            "probe-image",
            path.to_str().unwrap(),
            "--pixels",
            "1,0",
        ]));
        assert!(env.ok, "{:?}", env.error);
        let v = parse_json(&env.to_json()).unwrap();
        let value = v.get("value").unwrap();
        assert_eq!(value.get("width").unwrap().as_f64(), Some(2.0));
        let px = &value.get("requested_pixels").unwrap().as_array().unwrap()[0];
        assert_eq!(px.get("x").unwrap().as_f64(), Some(1.0));
        assert_eq!(px.get("rgb8").unwrap().as_array().unwrap()[0].as_f64(), Some(255.0));
        assert_eq!(px.get("linear_luma").unwrap().as_f64(), Some(1.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn accept_rejects_unknown_flags_without_running_checks() {
        let env = run_cli(&arg_list(&["accept", "--bogus"]));
        assert!(!env.ok);
        assert_eq!(env.error.as_ref().unwrap().code, "unexpected_argument");
    }

    #[test]
    fn json_f32_helper_used_in_outputs_is_finite_safe() {
        let _ = nocturne_world::json_f32(1.0);
        assert_eq!(nocturne_world::json_f32(f32::NAN), "null");
    }
}
