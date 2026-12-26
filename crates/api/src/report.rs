//! Reports of a run.
use portopus_core::Result;
use portopus_core::api::*;
use serde_json::{Value, json};

pub struct Report {
    pub name: String,
    pub environment: String,
    /// Milliseconds since 1970.
    pub started: u64,
    pub summary: ApiRunSummary,
    /// Without the bodies.
    pub steps: Vec<ApiRunStep>,
}

fn error(step: &ApiRunStep) -> Option<&str> {
    let failure = step.result.failure.as_ref()?;
    Some(
        failure
            .error
            .as_ref()
            .map_or("the request failed", |e| e.message.as_str()),
    )
}

fn elapsed(step: &ApiRunStep) -> f64 {
    step.result
        .response
        .as_ref()
        .map_or(0.0, |r| r.timings.total)
}

pub fn json(report: &Report) -> Result<Vec<u8>> {
    let steps: Vec<Value> = report
        .steps
        .iter()
        .map(|step| {
            let response = step.result.response.as_ref();
            json!({
                "iteration": step.iteration + 1,
                "requestId": step.request_id,
                "name": step.name,
                "folder": step.folder,
                "method": step.method,
                "url": step.result.sent.url,
                "status": response.map(|r| r.status),
                "elapsedMs": response.map(|r| r.timings.total),
                "size": response.map(|r| r.size),
                "error": error(step),
                "skipped": step.result.skipped,
                "tests": step.result.tests,
                "scriptErrors": step.result.script_errors,
            })
        })
        .collect();
    Ok(serde_json::to_vec_pretty(&json!({
        "collection": report.name,
        "environment": report.environment,
        "startedAt": report.started,
        "summary": report.summary,
        "requests": steps,
    }))?)
}

/// Characters that XML 1.0 does not have are left out.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            '\u{fffe}' | '\u{ffff}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// A suite per request and iteration; a case per test. A request without tests is a case itself, so
/// that its failure is seen.
pub fn junit(report: &Report) -> Vec<u8> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let mut body = String::new();
    let (mut tests, mut failures, mut errors, mut skips) = (0, 0, 0, 0);
    for step in &report.steps {
        let mut cases = String::new();
        let (mut n, mut failed, mut broken, mut skipped) = (0, 0, 0, 0);
        let class = match step.folder.as_str() {
            "" => step.name.clone(),
            folder => format!("{folder} / {}", step.name),
        };
        let mut case = |name: &str, inner: &str| {
            cases.push_str(&format!(
                "    <testcase name=\"{}\" classname=\"{}\"",
                escape(name),
                escape(&class)
            ));
            if inner.is_empty() {
                cases.push_str("/>\n");
            } else {
                cases.push_str(&format!(">{inner}</testcase>\n"));
            }
        };
        for test in &step.result.tests {
            n += 1;
            let message = escape(test.message.as_deref().unwrap_or_default());
            let inner = match test.status {
                ApiTestStatus::Passed => String::new(),
                ApiTestStatus::Failed => {
                    failed += 1;
                    format!("<failure message=\"{message}\"/>")
                }
                ApiTestStatus::Skipped => {
                    skipped += 1;
                    "<skipped/>".into()
                }
            };
            case(&test.name, &inner);
        }
        let mut problems: Vec<String> = error(step).map(str::to_owned).into_iter().collect();
        problems.extend(step.result.script_errors.iter().map(|e| {
            let line = e.line.map(|l| format!(", line {l}")).unwrap_or_default();
            format!("{}{line}: {}", e.origin, e.message)
        }));
        if !problems.is_empty() {
            n += 1;
            broken += 1;
            let message = escape(&problems.join("\n"));
            case(&step.name, &format!("<error message=\"{message}\"/>"));
        } else if step.result.skipped {
            n += 1;
            skipped += 1;
            case(&step.name, "<skipped/>");
        } else if step.result.tests.is_empty() {
            n += 1;
            case(&step.name, "");
        }
        body.push_str(&format!(
            "  <testsuite name=\"{}\" tests=\"{n}\" failures=\"{failed}\" errors=\"{broken}\" skipped=\"{skipped}\" time=\"{:.3}\">\n{cases}  </testsuite>\n",
            escape(&format!("{class} [{}]", step.iteration + 1)),
            elapsed(step) / 1000.0
        ));
        tests += n;
        failures += failed;
        errors += broken;
        skips += skipped;
    }
    out.push_str(&format!(
        "<testsuites name=\"{}\" tests=\"{tests}\" failures=\"{failures}\" errors=\"{errors}\" skipped=\"{skips}\" time=\"{:.3}\">\n{body}</testsuites>\n",
        escape(&report.name),
        report.summary.elapsed_ms as f64 / 1000.0
    ));
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junit_counts_and_escapes() {
        let test = |name: &str, status, message: Option<&str>| ApiTest {
            name: name.into(),
            status,
            message: message.map(str::to_owned),
        };
        let step = |tests, failure: Option<&str>| ApiRunStep {
            name: "A & B".into(),
            folder: "Orders".into(),
            result: ApiResult {
                tests,
                failure: failure.map(|m| ApiFailure {
                    error: Some(portopus_core::Error::invalid(m)),
                    ..ApiFailure::default()
                }),
                ..ApiResult::default()
            },
            ..ApiRunStep::default()
        };
        let report = Report {
            name: "Shop <1>".into(),
            environment: String::new(),
            started: 1,
            summary: ApiRunSummary::default(),
            steps: vec![
                step(
                    vec![
                        test("ok", ApiTestStatus::Passed, None),
                        test(
                            "bad",
                            ApiTestStatus::Failed,
                            Some("expected \"1\"\u{1}\nto be 2"),
                        ),
                    ],
                    None,
                ),
                step(vec![], Some("refused")),
                step(vec![], None),
            ],
        };
        let text = String::from_utf8(junit(&report)).unwrap();
        assert!(text.contains(
            r#"<testsuites name="Shop &lt;1&gt;" tests="4" failures="1" errors="1" skipped="0""#
        ));
        assert!(text.contains(r#"<failure message="expected &quot;1&quot;&#10;to be 2"/>"#));
        assert!(text.contains(r#"<testsuite name="Orders / A &amp; B [1]" tests="2""#));
        assert!(text.contains(r#"<error message="refused"/>"#));
        let value: Value = serde_json::from_slice(&json(&report).unwrap()).unwrap();
        assert_eq!(value["requests"].as_array().unwrap().len(), 3);
        assert_eq!(value["requests"][1]["error"], "refused");
    }
}
