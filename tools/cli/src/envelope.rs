//! Deterministic single-line JSON command envelope shared by every `nocturne` CLI command.
//!
//! Shape: `{ "ok": bool, "command": "...", "value": ..., "files": [...], "error": {...}|null }`.

use nocturne_world::push_json_string;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
    pub expected: String,
    pub hint: String,
}

impl ErrorInfo {
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        expected: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            expected: expected.into(),
            hint: hint.into(),
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"code\":");
        push_json_string(&mut out, &self.code);
        out.push_str(",\"message\":");
        push_json_string(&mut out, &self.message);
        out.push_str(",\"expected\":");
        push_json_string(&mut out, &self.expected);
        out.push_str(",\"hint\":");
        push_json_string(&mut out, &self.hint);
        out.push('}');
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    pub ok: bool,
    pub command: String,
    pub value_json: String,
    pub files: Vec<String>,
    pub error: Option<ErrorInfo>,
}

impl Envelope {
    pub fn success(command: impl Into<String>, value_json: impl Into<String>, files: Vec<String>) -> Self {
        Self {
            ok: true,
            command: command.into(),
            value_json: value_json.into(),
            files,
            error: None,
        }
    }

    pub fn failure(command: impl Into<String>, error: ErrorInfo) -> Self {
        Self {
            ok: false,
            command: command.into(),
            value_json: "null".into(),
            files: Vec::new(),
            error: Some(error),
        }
    }

    pub fn failure_with_value(
        command: impl Into<String>,
        value_json: impl Into<String>,
        error: ErrorInfo,
    ) -> Self {
        Self {
            ok: false,
            command: command.into(),
            value_json: value_json.into(),
            files: Vec::new(),
            error: Some(error),
        }
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"ok\":");
        out.push_str(if self.ok { "true" } else { "false" });
        out.push_str(",\"command\":");
        push_json_string(&mut out, &self.command);
        out.push_str(",\"value\":");
        out.push_str(&self.value_json);
        out.push_str(",\"files\":[");
        for (i, file) in self.files.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            push_json_string(&mut out, file);
        }
        out.push_str("],\"error\":");
        match &self.error {
            Some(error) => out.push_str(&error.to_json()),
            None => out.push_str("null"),
        }
        out.push('}');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nocturne_world::parse_json;

    #[test]
    fn envelope_success_formatting_is_stable_and_valid_json() {
        let env = Envelope::success("commands", "{\"a\":1}", vec!["out/a\"b.txt".into()]);
        let text = env.to_json();
        assert_eq!(
            text,
            "{\"ok\":true,\"command\":\"commands\",\"value\":{\"a\":1},\"files\":[\"out/a\\\"b.txt\"],\"error\":null}"
        );
        let parsed = parse_json(&text).unwrap();
        assert_eq!(parsed.get("ok").unwrap().as_bool(), Some(true));
        assert_eq!(parsed.get("command").unwrap().as_str(), Some("commands"));
        assert!(parsed.get("error").unwrap() == &nocturne_world::JsonValue::Null);
    }

    #[test]
    fn envelope_failure_contains_structured_error_and_escapes_text() {
        let err = ErrorInfo::new(
            "bad",
            "line1\nline2 \"quoted\"",
            "expected value",
            "try again",
        );
        let env = Envelope::failure("probe-image", err);
        let parsed = parse_json(&env.to_json()).unwrap();
        assert_eq!(parsed.get("ok").unwrap().as_bool(), Some(false));
        assert_eq!(parsed.get("value").unwrap(), &nocturne_world::JsonValue::Null);
        let e = parsed.get("error").unwrap();
        assert_eq!(e.get("code").unwrap().as_str(), Some("bad"));
        assert_eq!(e.get("message").unwrap().as_str(), Some("line1\nline2 \"quoted\""));
        assert_eq!(e.get("expected").unwrap().as_str(), Some("expected value"));
        assert_eq!(e.get("hint").unwrap().as_str(), Some("try again"));
        assert_eq!(parsed.get("files").unwrap().as_array().unwrap().len(), 0);
    }
}
