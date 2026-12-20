//! A crates.io graph: serde's derive macros over syn, quote and proc-macro2,
//! and serde_json, with the build scripts of five of its crates.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
enum Kind {
    Library,
    ProcMacro { hosts: u8 },
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Package {
    name: String,
    version: (u32, u32, u32),
    #[serde(rename = "build-script")]
    build_script: bool,
    features: Vec<String>,
    kind: Kind,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Deserialize, Debug, PartialEq)]
#[serde(untagged)]
enum Revision {
    Number(u32),
    Label(String),
}

fn main() {
    let revisions: Vec<Revision> = serde_json::from_str(r#"[7,"stable"]"#).unwrap();
    assert_eq!(
        revisions,
        [Revision::Number(7), Revision::Label("stable".into())]
    );
    assert!(serde_json::from_str::<Revision>("false").is_err());

    let packages = vec![
        Package {
            name: "serde_derive".into(),
            version: (1, 0, 229),
            build_script: false,
            features: vec![],
            kind: Kind::ProcMacro { hosts: 1 },
            notes: Some("derives \"Serialize\"".into()),
        },
        Package {
            name: "serde_json".into(),
            version: (1, 0, 151),
            build_script: true,
            features: vec!["std".into()],
            kind: Kind::Library,
            notes: None,
        },
    ];
    let text = serde_json::to_string(&packages).unwrap();
    println!("{text}");
    let back: Vec<Package> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, packages);
    let value: serde_json::Value =
        serde_json::from_str(r#"{"numbers": [1, 2.5, -3, null], "nested": {"ok": true}}"#).unwrap();
    println!("{} {}", value["numbers"][1], value["nested"]["ok"]);
    println!("{}", serde_json::to_string_pretty(&value["numbers"]).unwrap());
    let missing: Result<Package, _> = serde_json::from_str(r#"{"name": "x"}"#);
    println!("{}", missing.unwrap_err());
}
