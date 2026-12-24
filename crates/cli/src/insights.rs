//! `terramantle exposure` and `terramantle state slow-applies`: the org-wide
//! answers an agent gets, for a person. The rendering is pure, so it is tested
//! without a network.

use tm_api::generated::models::{OrgApplyPerformance, OrgExposure};

use crate::cli::{Cli, ExposureArgs};
use crate::commands::CmdResult;
use crate::discovery::{api_fail, client_and_org};
use crate::output::{self, TableView, DASH};

pub fn exposure(cli: &Cli, args: &ExposureArgs) -> CmdResult {
    let (client, org) = match client_and_org(cli) {
        Ok(v) => v,
        Err(code) => return Ok(code),
    };
    let severity = args.critical.then_some("critical");
    let found = match client.exposure(&org, args.cve.as_deref(), severity, args.within.as_deref()) {
        Ok(v) => v,
        Err(e) => return Ok(api_fail(&e)),
    };
    if !output::print_structured(&found, cli.global.output.unwrap_or_default())? {
        print!("{}", render_exposure(&found));
    }
    Ok(0)
}

pub fn slow_applies(cli: &Cli, days: u64, limit: u64) -> CmdResult {
    let (client, org) = match client_and_org(cli) {
        Ok(v) => v,
        Err(code) => return Ok(code),
    };
    let found = match client.apply_performance(&org, days, limit) {
        Ok(v) => v,
        Err(e) => return Ok(api_fail(&e)),
    };
    if !output::print_structured(&found, cli.global.output.unwrap_or_default())? {
        print!("{}", render_slow(&found));
    }
    Ok(0)
}

/// The first few names, and how many more there are. The full list is in `-o json`.
fn names(all: &[String]) -> String {
    const SHOWN: usize = 4;
    match all.len() {
        0 => DASH.to_string(),
        n if n <= SHOWN => all.join(", "),
        n => format!("{} +{}", all[..SHOWN].join(", "), n - SHOWN),
    }
}

/// The models are generated with every field optional, so that an older CLI still
/// reads a newer answer. A missing text is a dash and a missing count is a dash:
/// neither is ever shown as nothing, or as zero.
fn word(v: &Option<String>) -> String {
    v.clone().unwrap_or_else(|| DASH.to_string())
}
fn count(v: Option<i64>) -> String {
    v.map_or_else(|| DASH.to_string(), |n| n.to_string())
}

pub fn render_exposure(e: &OrgExposure) -> String {
    let mut out = String::new();
    if e.providers.is_empty() && e.modules.is_empty() && e.states.is_empty() {
        // An org with no workspaces has not been found clean.
        let none = e.coverage.as_ref().and_then(|c| c.workspaces) == Some(0);
        out.push_str(if none {
            "Nothing found, but this org has no workspaces, so none were checked.\n"
        } else {
            "Nothing found.\n"
        });
    } else {
        let mut t = TableView::new([
            "kind",
            "what",
            "critical",
            "high",
            "exploited",
            "fix",
            "workspaces",
        ]);
        let dash = || DASH.to_string();
        for p in &e.providers {
            let fix = p.fix.as_ref().and_then(|f| {
                f.patched_version
                    .clone()
                    .or_else(|| f.allowed_by_constraint.clone())
                    .or_else(|| f.newest_upstream.clone())
            });
            let used: Vec<String> = p.workspaces.iter().map(|w| word(&w.workspace)).collect();
            let kind = if p.malware == Some(true) {
                "MALWARE"
            } else {
                "provider"
            };
            // The same name and version from another registry is another build,
            // with its own findings and its own fix.
            let from = match p.upstream.as_deref() {
                None | Some("terraform.io") => String::new(),
                Some(other) => format!(" ({other})"),
            };
            t.row([
                kind.to_string(),
                format!("{}@{}{from}", word(&p.provider), word(&p.version)),
                count(p.critical),
                count(p.high),
                count(p.known_exploited),
                word(&fix),
                names(&used),
            ]);
        }
        for m in &e.modules {
            let used: Vec<String> = m.workspaces.iter().map(|w| word(&w.workspace)).collect();
            t.row([
                "module".to_string(),
                format!("{}@{}", word(&m.module), word(&m.version)),
                count(m.critical),
                count(m.high),
                dash(),
                dash(),
                names(&used),
            ]);
        }
        for s in &e.states {
            t.row([
                "state".to_string(),
                format!("serial {}", count(s.serial)),
                count(s.critical),
                count(s.high),
                dash(),
                dash(),
                word(&s.workspace),
            ]);
        }
        out.push_str(&t.render());
        out.push('\n');
    }

    // Always said, above all when nothing was found: an empty list is only as
    // good as what was looked at.
    let Some(c) = &e.coverage else {
        out.push_str("\nWhat was not checked is unknown. Update the CLI.\n");
        return out;
    };
    let external: Vec<String> = c.external_modules.iter().map(|m| word(&m.source)).collect();
    let gaps = [
        (
            "workspaces with no plan or lock file",
            &c.workspaces_without_evidence,
        ),
        (
            "provider versions unknown or never scanned",
            &c.unscanned_providers,
        ),
        ("modules from outside this registry", &external),
        ("states not scanned", &c.unscanned_states),
    ];
    if gaps.iter().any(|(_, v)| !v.is_empty()) {
        out.push_str("\nNot checked:\n");
        for (what, v) in gaps.iter().filter(|(_, v)| !v.is_empty()) {
            out.push_str(&format!("  {} {what}: {}\n", v.len(), names(v)));
        }
    }
    out
}

/// `1h 02m`, `3m 05s`, `42s`.
fn duration(ms: i64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m {:02}s", s / 60, s % 60),
        _ => format!("{}h {:02}m", s / 3600, s % 3600 / 60),
    }
}

pub fn render_slow(p: &OrgApplyPerformance) -> String {
    if p.workspaces.is_empty() {
        return format!(
            "No measured applies in the last {} days.\n",
            count(p.window_days)
        );
    }
    let time = |v: Option<i64>| v.map_or_else(|| DASH.to_string(), duration);
    let mut t = TableView::new([
        "workspace",
        "applies",
        "median",
        "p90",
        "slowest",
        "total",
        "resources",
        "no plan",
        "empty",
        "replaced",
    ]);
    for w in &p.workspaces {
        t.row([
            word(&w.workspace),
            count(w.applies),
            time(w.median_ms),
            time(w.p90_ms),
            time(w.slowest_ms),
            time(w.total_ms),
            count(w.resource_count),
            count(w.without_recorded_plan),
            count(w.empty_applies.as_ref().and_then(|e| e.count)),
            count(w.replacements),
        ]);
    }
    format!("{}\n", t.render())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_empty_answer_still_says_what_was_not_checked() {
        let e: OrgExposure = serde_json::from_value(json!({
            "generated_at": 1, "filters": { "cve": "CVE-1", "min_severity": "high", "workspace": null },
            "workspaces": [], "providers": [], "modules": [], "states": [],
            "coverage": {
                "workspaces": 6, "workspaces_without_evidence": ["a", "b", "c", "d", "e"], "unscanned_providers": [],
                "external_modules": [], "unscanned_states": [], "truncated": false
            }
        }))
        .unwrap();
        let text = render_exposure(&e);
        assert!(text.starts_with("Nothing found."));
        assert!(
            text.contains("5 workspaces with no plan or lock file: a, b, c, d +1"),
            "{text}"
        );
    }

    #[test]
    fn no_workspaces_is_not_clean() {
        let e: OrgExposure = serde_json::from_value(json!({
            "workspaces": [], "providers": [], "modules": [], "states": [],
            "coverage": { "workspaces": 0 }
        }))
        .unwrap();
        assert!(render_exposure(&e).contains("no workspaces, so none were checked"));
    }

    #[test]
    fn the_same_provider_from_two_registries_can_be_told_apart() {
        let one = |upstream: &str| json!({ "provider": "hashicorp/random", "upstream": upstream, "version": "3.9.1" });
        let e: OrgExposure = serde_json::from_value(json!({
            "workspaces": [], "modules": [], "states": [],
            "providers": [one("terraform.io"), one("opentofu.org")]
        }))
        .unwrap();
        let text = render_exposure(&e);
        assert!(text.contains("random@3.9.1 (opentofu.org)"), "{text}");
        assert!(!text.contains("(terraform.io)"), "{text}");
    }

    #[test]
    fn durations_read_like_durations() {
        assert_eq!(duration(42_900), "42s");
        assert_eq!(duration(185_000), "3m 05s");
        assert_eq!(duration(3_720_000), "1h 02m");
    }
}
