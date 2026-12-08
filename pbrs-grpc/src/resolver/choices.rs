//! Select the service config carried by an A2 DNS TXT attribute.

use crate::status::Status;
use serde_json::value::RawValue;
use std::cell::OnceCell;
use std::collections::BTreeMap;

/// Each string is one complete TXT record, including all its character-strings.
pub(super) fn select(records: Vec<String>) -> Result<Option<String>, Status> {
    let mut configs = records.iter().filter_map(|record| {
        let (name, value) = record.split_once('=')?;
        name.trim_matches([' ', '\t'])
            .eq_ignore_ascii_case("grpc_config")
            .then_some(value)
    });
    let Some(value) = configs.next() else {
        // Older deployments and injected providers supply a single bare JSON
        // object. Preserve its bytes for public Resolution consumers.
        return Ok(match records.as_slice() {
            [doc] if doc.trim_start().starts_with('{') => records.into_iter().next(),
            _ => None,
        });
    };
    if configs.next().is_some() {
        return Err(Status::invalid_argument("multiple grpc_config TXT records"));
    }
    if !value.is_ascii() {
        return Err(Status::invalid_argument(
            "grpc_config TXT value must be ASCII",
        ));
    }
    let host = OnceCell::new();
    choose(
        value,
        |name| host.get_or_init(system_hostname).as_deref() == Some(name),
        || crate::lb::SplitMix64::seed().next() % 100,
    )
}

#[cfg(any(unix, windows))]
fn system_hostname() -> Option<String> {
    hostname::get().ok()?.into_string().ok()
}

#[cfg(not(any(unix, windows)))]
fn system_hostname() -> Option<String> {
    None
}

fn choose(
    json: &str,
    mut is_local_host: impl FnMut(&str) -> bool,
    mut sample: impl FnMut() -> u64,
) -> Result<Option<String>, Status> {
    let choices: Vec<BTreeMap<String, &RawValue>> = serde_json::from_str(json)
        .map_err(|e| Status::invalid_argument(format!("invalid grpc_config choice list: {e}")))?;
    let mut selected = None;
    for (index, choice) in choices.iter().enumerate() {
        let invalid =
            |detail: &str| Status::invalid_argument(format!("grpc_config[{index}]: {detail}"));
        for key in choice.keys() {
            if !matches!(
                key.as_str(),
                "clientLanguage" | "clientHostname" | "percentage" | "serviceConfig"
            ) {
                return Err(invalid(&format!("unknown choice field {key:?}")));
            }
        }
        let config = choice
            .get("serviceConfig")
            .map(|value| value.get())
            .filter(|value| value.starts_with('{'))
            .ok_or_else(|| invalid("serviceConfig must be an object"))?;
        let language = matches_list(choice, "clientLanguage", |s| s.eq_ignore_ascii_case("rust"))
            .ok_or_else(|| invalid("clientLanguage must be an array of strings"))?;
        let host = matches_list(choice, "clientHostname", &mut is_local_host)
            .ok_or_else(|| invalid("clientHostname must be an array of strings"))?;
        let percentage = match choice.get("percentage") {
            None => 100,
            Some(n) => n
                .get()
                .parse::<u8>()
                .ok()
                .filter(|p| *p <= 100)
                .ok_or_else(|| invalid("percentage must be an integer from 0 to 100"))?,
        };
        // Validate every choice envelope. A21 validates the contents of only
        // the first matching serviceConfig, through the normal channel parser.
        if selected.is_none()
            && language
            && host
            && (percentage == 100 || (percentage > 0 && sample() < u64::from(percentage)))
        {
            selected = Some(config);
        }
    }
    Ok(selected.map(str::to_owned))
}

/// Decode the whole list before matching so malformed entries cannot be skipped.
fn matches_list(
    choice: &BTreeMap<String, &RawValue>,
    key: &str,
    mut accepts: impl FnMut(&str) -> bool,
) -> Option<bool> {
    let Some(value) = choice.get(key) else {
        return Some(true);
    };
    let names: Vec<String> = serde_json::from_str(value.get()).ok()?;
    Some(names.is_empty() || names.iter().any(|name| accepts(name)))
}

#[cfg(test)]
mod tests {
    use super::{choose, select};
    use crate::{Code, ServiceConfig};

    #[test]
    fn combines_language_hostname_and_percentage_before_taking_the_first_match() {
        let choices = r#"[
            {"clientHostname":["node-a"],"serviceConfig":{"wrongHost":true}},
            {"clientLanguage":["java"],"serviceConfig":{"wrongLang":true}},
            {"percentage":0,"serviceConfig":{"zero":true}},
            {"clientLanguage":["RuSt"],"clientHostname":["other","Node-A"],"percentage":37,"serviceConfig":{"canary":true}},
            {"clientLanguage":[],"clientHostname":[],"percentage":100,"serviceConfig":{"fallback":true}}
        ]"#;
        for (sample, expected) in [(36, r#"{"canary":true}"#), (37, r#"{"fallback":true}"#)] {
            let mut samples = 0;
            let chosen = choose(
                choices,
                |h| h == "Node-A",
                || {
                    samples += 1;
                    sample
                },
            )
            .expect("valid choices");
            assert_eq!(chosen.as_deref(), Some(expected));
            assert_eq!(samples, 1);
        }
    }

    #[test]
    fn rejects_invalid_choice_envelopes_and_percentage_spellings() {
        for input in [
            r#"{}"#,
            r#"["bad"]"#,
            r#"[{}]"#,
            r#"[{"serviceConfig":null}]"#,
            r#"[{"serviceConfig":{}},{"extra":true,"serviceConfig":{}}]"#,
            r#"[{"clientLanguage":"rust","serviceConfig":{}}]"#,
            r#"[{"clientHostname":["Node-A",5],"serviceConfig":{}}]"#,
            r#"[{"clientLanguage":null,"serviceConfig":{}}]"#,
        ] {
            assert_eq!(
                choose(input, |_| true, || 0).expect_err(input).code(),
                Code::InvalidArgument
            );
        }
        for percentage in ["-0", "-1", "101", "1.0", "1e2", "\"100\"", "null", "false"] {
            let input = format!(r#"[{{"percentage":{percentage},"serviceConfig":{{}}}}]"#);
            assert_eq!(
                choose(&input, |_| true, || 0).expect_err(percentage).code(),
                Code::InvalidArgument
            );
        }
    }

    #[test]
    fn validates_only_the_selected_documents_contents() {
        let choices = r#"[
            {"clientLanguage":["go"],"serviceConfig":{"methodConfig":false}},
            {"serviceConfig": { "future": true }}
        ]"#;
        let selected = choose(choices, |_| false, || 0)
            .expect("valid")
            .expect("selected");
        ServiceConfig::parse(&selected).expect("unselected invalid policy has no effect");
        assert_eq!(selected, r#"{ "future": true }"#);
        let unconditional = choices.replace(r#"["go"]"#, r#"["rust"]"#);
        let selected = choose(&unconditional, |_| false, || 0)
            .expect("valid envelope")
            .expect("selected");
        assert_eq!(
            ServiceConfig::parse(&selected)
                .expect_err("selected invalid policy")
                .code(),
            Code::InvalidArgument
        );
    }

    #[test]
    fn honors_attribute_boundaries_and_keeps_single_bare_records_compatible() {
        let config = r#"gRpC_cOnFiG  = [{"serviceConfig": {"methodConfig":[]}}]"#;
        let other = r#"note=grpc_config=[{"serviceConfig":{}}]"#;
        let bare = r#" { "methodConfig": [] } "#;
        let records = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(
            select(records(&[other, config, "ignored"]))
                .expect("selected")
                .as_deref(),
            Some(r#"{"methodConfig":[]}"#)
        );
        assert_eq!(
            select(records(&[bare])).expect("legacy").as_deref(),
            Some(bare)
        );
        for absent in [&[][..], &[other], &[bare, other], &["grpc_config=[]"]] {
            assert_eq!(select(records(absent)).expect("no choice"), None);
        }
        for invalid in [
            &["grpc_config=[", r#"{"serviceConfig":{}}]"#][..],
            &[config, config],
            &[r#"grpc_config=[{"serviceConfig":{"key":"é"}}]"#],
        ] {
            assert_eq!(
                select(records(invalid))
                    .expect_err("invalid DNS config")
                    .code(),
                Code::InvalidArgument
            );
        }
    }
}
