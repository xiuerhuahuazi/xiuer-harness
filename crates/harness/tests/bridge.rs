use serde_json::Value;
use std::{fs, path::Path};
use xiuer_harness::AccessMode;

#[test]
fn bridge_v1_fixtures_match_schema_and_tool_policy() {
    let contracts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts");
    let schema: Value =
        serde_json::from_str(include_str!("../../../contracts/bridge.v1.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let mut counts = (0, 0);

    for entry in fs::read_dir(contracts.join("examples")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "jsonl") {
            continue;
        }
        let valid = !path.ends_with("invalid-frames.jsonl");
        let mut mode = None;
        let text = fs::read_to_string(&path).unwrap();
        for (i, line) in text.lines().enumerate() {
            let frame: Value = serde_json::from_str(line).unwrap();
            assert_eq!(validator.is_valid(&frame), valid, "{path:?} line {}", i + 1);
            if !valid {
                counts.1 += 1;
                continue;
            }
            counts.0 += 1;
            match frame["kind"].as_str().unwrap() {
                "session.open" => {
                    mode = Some(match frame["body"]["mode"].as_str().unwrap() {
                        "read" => AccessMode::Read,
                        "confirm" => AccessMode::Confirm,
                        _ => panic!("unknown access mode"),
                    });
                }
                "session.ready" => {
                    let tools = mode.expect("missing session.open").tools();
                    let active = frame["body"]["activeTools"].as_array().unwrap();
                    assert_eq!(active.len(), tools.len());
                    assert!(
                        tools
                            .iter()
                            .all(|tool| active.iter().any(|name| name == tool))
                    );
                }
                _ => {}
            }
        }
    }
    assert_eq!(counts, (109, 17));
}
