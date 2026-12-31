use std::fs;
use std::path::Path;

use regex::Regex;

use crate::error::CliError;

#[derive(Debug, Clone)]
pub(crate) struct Redactor {
    rules: Vec<Regex>,
}

impl Redactor {
    pub(crate) fn from_path(path: &Path) -> Result<Self, CliError> {
        let text = fs::read_to_string(path).map_err(|e| CliError::InputUnreadable {
            path: path.to_path_buf(),
            reason: e.to_string(),
        })?;
        Self::from_str(&text, path)
    }

    fn from_str(text: &str, path: &Path) -> Result<Self, CliError> {
        // Accept TOML: patterns = ["re1", "re2"] or rules = ["re1"] or [[rule]] pattern="..."
        // Accept JSON: ["re1"] or {"patterns":["re1"]}
        let mut patterns: Vec<String> = Vec::new();
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
            collect_patterns_json(&v, &mut patterns);
        }
        if patterns.is_empty()
            && let Ok(v) = toml::from_str::<toml::Value>(text)
        {
            collect_patterns_toml(&v, &mut patterns);
        }
        if patterns.is_empty() {
            // line-based fallback: non-empty non-comment lines
            for line in text.lines() {
                let l = line.trim();
                if l.is_empty() || l.starts_with('#') {
                    continue;
                }
                patterns.push(l.to_owned());
            }
        }
        if patterns.is_empty() {
            return Err(CliError::InvalidArgs(format!(
                "redact config {} contained no patterns",
                path.display()
            )));
        }
        let mut rules = Vec::new();
        for p in patterns {
            let re = Regex::new(&p)
                .map_err(|e| CliError::InvalidArgs(format!("invalid redact regex {p:?}: {e}")))?;
            rules.push(re);
        }
        Ok(Self { rules })
    }

    pub(crate) fn redact(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for re in &self.rules {
            out = re.replace_all(&out, "<<REDACTED>>").into_owned();
        }
        out
    }

    pub(crate) fn redact_json_value(&self, value: &mut serde_json::Value) {
        match value {
            serde_json::Value::String(s) => {
                let r = self.redact(s);
                if r != *s {
                    *s = r;
                }
            }
            serde_json::Value::Array(arr) => {
                for v in arr {
                    self.redact_json_value(v);
                }
            }
            serde_json::Value::Object(map) => {
                for (_, v) in map {
                    self.redact_json_value(v);
                }
            }
            _ => {}
        }
    }
}

fn collect_patterns_json(v: &serde_json::Value, out: &mut Vec<String>) {
    match v {
        serde_json::Value::Array(arr) => {
            for x in arr {
                if let Some(s) = x.as_str() {
                    out.push(s.to_owned());
                } else if let Some(p) = x.get("pattern").and_then(|p| p.as_str()) {
                    out.push(p.to_owned());
                }
            }
        }
        serde_json::Value::Object(map) => {
            for key in ["patterns", "rules", "regexes"] {
                if let Some(v) = map.get(key) {
                    collect_patterns_json(v, out);
                }
            }
        }
        _ => {}
    }
}

fn collect_patterns_toml(v: &toml::Value, out: &mut Vec<String>) {
    match v {
        toml::Value::Array(arr) => {
            for x in arr {
                if let Some(s) = x.as_str() {
                    out.push(s.to_owned());
                } else if let Some(t) = x.as_table()
                    && let Some(p) = t.get("pattern").and_then(|p| p.as_str())
                {
                    out.push(p.to_owned());
                }
            }
        }
        toml::Value::Table(map) => {
            for key in ["patterns", "rules", "regexes"] {
                if let Some(v) = map.get(key) {
                    collect_patterns_toml(v, out);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redaction_replaces_matches() {
        let r =
            Redactor::from_str("patterns = [\"SECRET_[A-Z0-9]+\"]\n", Path::new("t.toml")).unwrap();
        assert_eq!(
            r.redact("hello SECRET_ABC123 bye"),
            "hello <<REDACTED>> bye"
        );
    }
}
