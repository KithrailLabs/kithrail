//! Validation for the closed subset of JSON Schema emitted by the runtime.
//! Prompts supply trusted schemas. Model responses are untrusted, including
//! responses produced by a provider with a constrained decoder.
use super::*;

pub(super) fn validate(schema: &Value, data: &Value) -> Result<()> {
    let shape = schema.as_object().context("invalid output schema")?;
    ensure!(
        shape.keys().all(|name| matches!(
            name.as_str(),
            "description"
                | "type"
                | "properties"
                | "required"
                | "additionalProperties"
                | "items"
                | "pattern"
                | "enum"
                | "minLength"
                | "maxLength"
                | "minimum"
                | "maximum"
                | "minItems"
                | "maxItems"
        )),
        "unsupported output constraint"
    );
    if let Some(pattern) = shape.get("pattern") {
        ensure!(schema["type"] == "string", "unsupported output pattern");
        let text = data.as_str().context("expected text")?;
        match pattern.as_str() {
            Some(rule @ (UNNUMBERED_PROSE | UNNUMBERED_SENTENCE)) => ensure!(
                !text.is_empty()
                    && !text.starts_with('}')
                    && (rule != UNNUMBERED_SENTENCE || !text.starts_with('.'))
                    && !text.bytes().any(|c| c.is_ascii_digit()),
                "unexpected number or framing in constrained prose"
            ),
            Some(SINGLE_LINE) => ensure!(
                !text.trim().is_empty() && !text.contains(['\n', '\r', '\0']),
                "expected a single line of text"
            ),
            _ => anyhow::bail!("unsupported output pattern"),
        }
    }
    if let Some(choices) = shape.get("enum") {
        ensure!(
            choices.as_array().is_some_and(|a| a.contains(data)),
            "value outside the authorized choices"
        );
    }
    let bounds = |min: &str, max: &str, n: u64| -> Result<()> {
        if let Some(lo) = shape.get(min) {
            ensure!(
                lo.as_u64().is_some_and(|v| n >= v),
                "structured field below its minimum"
            )
        }
        if let Some(hi) = shape.get(max) {
            ensure!(
                hi.as_u64().is_some_and(|v| n <= v),
                "structured field above its maximum"
            )
        }
        Ok(())
    };
    match schema["type"].as_str() {
        Some("object") => {
            let fields = schema["properties"]
                .as_object()
                .context("missing property definitions")?;
            let object = data.as_object().context("expected a structured object")?;
            ensure!(
                schema["additionalProperties"] == false,
                "open output schemas are not permitted"
            );
            for name in schema["required"]
                .as_array()
                .context("required fields missing from schema")?
            {
                ensure!(
                    object.contains_key(name.as_str().context("invalid required property")?),
                    "required property missing"
                );
            }
            for (name, value) in object {
                validate(
                    fields.get(name).context("unexpected response property")?,
                    value,
                )?;
            }
        }
        Some("array") => {
            let items = data.as_array().context("expected an array")?;
            bounds("minItems", "maxItems", items.len() as u64)?;
            for item in items {
                validate(&schema["items"], item)?;
            }
        }
        Some("string") => bounds(
            "minLength",
            "maxLength",
            data.as_str().context("expected text")?.chars().count() as u64,
        )?,
        Some("integer") => bounds(
            "minimum",
            "maximum",
            data.as_u64().context("expected a nonnegative integer")?,
        )?,
        Some("boolean") => ensure!(data.is_boolean(), "expected a boolean"),
        _ => bail!("unsupported output type"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prose_patterns_are_a_closed_set() {
        let line = json!({"type":"string","pattern":SINGLE_LINE});
        assert!(validate(&line, &json!("Central – platform 6")).is_ok());
        for invalid in ["", " ", "\0", "a\nb", "x\r\n"] {
            assert!(validate(&line, &json!(invalid)).is_err())
        }
        let rule = json!({"type":"string","pattern":UNNUMBERED_PROSE});
        assert!(validate(&rule, &json!("Le train part de Paris.")).is_ok());
        assert!(validate(&rule, &json!("Le train part à 8h.")).is_err());
        assert!(validate(&rule, &json!("}…")).is_err());
        let sentence = json!({"type":"string","pattern":UNNUMBERED_SENTENCE});
        assert!(validate(&sentence, &json!("星が見えます。")).is_ok());
        assert!(validate(&sentence, &json!("Use the .NET runtime.")).is_ok());
        for text in ["", ". . .", "}…", "Leaves at 7", "5 minutes"] {
            assert!(validate(&sentence, &json!(text)).is_err());
        }
        assert!(validate(&json!({"type":"string","pattern":".*"}), &json!("text")).is_err());
    }
    #[test]
    fn outputs_respect_the_original_schema_even_after_transport_adaptation() {
        let schema = json!({"type":"object","required":["evidence"],"additionalProperties":false,"properties":{
            "evidence":{"type":"array","items":{"type":"string","minLength":2,"maxLength":4},"minItems":1},
            "score":{"type":"integer","enum":[1,2,3]}
        }});
        validate(&schema, &json!({"evidence":["東京","line"],"score":1})).unwrap();
        for bad in [
            json!({}),
            json!({"evidence":[]}),
            json!({"evidence":["東"]}),
            json!({"evidence":["ok"],"score":4}),
            json!({"evidence":["ok"],"score":"1"}),
            json!({"evidence":["large"]}),
            json!({"evidence":["ok"],"tool":"shell"}),
        ] {
            assert!(validate(&schema, &bad).is_err());
        }
    }
}
