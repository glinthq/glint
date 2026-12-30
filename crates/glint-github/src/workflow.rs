//! A workflow file's `workflow_dispatch`: whether the workflow can be started by hand, and the
//! inputs the Run workflow form is built from.
//!
//! The file is read as YAML 1.2, so the key `on` is a string. `workflow_dispatch` counts in
//! every form YAML allows: `on: workflow_dispatch`, a list (`on: [push, workflow_dispatch]`)
//! and a mapping, with or without `inputs`. A file without it, or one that does not parse,
//! gives `None`. Inputs keep the file's order.
//!
//! ```
//! use glint_github::{InputKind, dispatch_of};
//! let file = "on:\n  workflow_dispatch:\n    inputs:\n      dry_run:\n        type: boolean\n        default: true\n";
//! let dispatch = dispatch_of(file).expect("workflow_dispatch");
//! assert_eq!(dispatch.inputs[0].id, "dry_run");
//! assert_eq!(dispatch.inputs[0].kind, InputKind::Boolean);
//! assert_eq!(dispatch.inputs[0].default.as_deref(), Some("true"));
//! ```

use std::fmt;

use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// What a workflow file says about being started by hand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dispatch {
    /// The workflow's `name:`, when it has one.
    pub name: Option<String>,
    /// Its inputs, in the file's order.
    pub inputs: Vec<DispatchInput>,
}

/// One input of `on.workflow_dispatch.inputs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchInput {
    /// Its id: the key under `inputs`, which the request names.
    pub id: String,
    /// Its `description`, the label the form shows when there is one.
    pub description: Option<String>,
    /// Whether it must be given.
    pub required: bool,
    /// Its `default`, as text (`true`, `3`).
    pub default: Option<String>,
    /// Its `type`.
    pub kind: InputKind,
    /// A `choice`'s `options`, as text.
    pub options: Vec<String>,
}

impl DispatchInput {
    /// What the form calls it: its description, else its id.
    pub fn label(&self) -> &str {
        self.description
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .unwrap_or(&self.id)
    }
}

/// An input's `type`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputKind {
    /// `string`, or no `type`.
    String,
    /// `number`.
    Number,
    /// `boolean`.
    Boolean,
    /// `choice`, with `options`.
    Choice,
    /// `environment`: one of the repository's environments.
    Environment,
    /// A type GitHub may add later, by its name: the form shows a text field.
    Other(String),
}

impl InputKind {
    fn of(name: Option<&str>) -> Self {
        match name.map(str::trim) {
            None | Some("") | Some("string") => InputKind::String,
            Some("number") => InputKind::Number,
            Some("boolean") => InputKind::Boolean,
            Some("choice") => InputKind::Choice,
            Some("environment") => InputKind::Environment,
            Some(other) => InputKind::Other(other.to_string()),
        }
    }
}

/// The `workflow_dispatch` of a workflow file's text, `None` when the workflow cannot be
/// started by hand or the file does not parse.
pub fn dispatch_of(yaml: &str) -> Option<Dispatch> {
    let file: File = serde_saphyr::from_str(yaml).ok()?;
    let on = file.on?;
    let inputs = match on {
        On::Absent => return None,
        On::Present(inputs) => inputs,
    };
    Some(Dispatch {
        name: file.name.and_then(Scalar::text).filter(|n| !n.is_empty()),
        inputs: inputs
            .into_iter()
            .map(|(id, raw)| DispatchInput {
                id,
                description: raw.description.and_then(Scalar::text),
                required: raw.required.is_some_and(|r| r.truthy()),
                default: raw.default.and_then(Scalar::text),
                kind: InputKind::of(raw.kind.and_then(Scalar::text).as_deref()),
                options: raw
                    .options
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(Scalar::text)
                    .collect(),
            })
            .collect(),
    })
}

/// The parts of a workflow file that are read; the rest (`jobs`, …) is skipped.
#[derive(Deserialize)]
struct File {
    #[serde(default)]
    name: Option<Scalar>,
    #[serde(default)]
    on: Option<On>,
}

/// `on`, as far as `workflow_dispatch` goes: absent, or present with its inputs.
enum On {
    Absent,
    Present(Vec<(String, RawInput)>),
}

#[derive(Deserialize, Default)]
struct RawInput {
    #[serde(default)]
    description: Option<Scalar>,
    #[serde(default)]
    required: Option<Scalar>,
    #[serde(default)]
    default: Option<Scalar>,
    #[serde(default, rename = "type")]
    kind: Option<Scalar>,
    #[serde(default)]
    options: Option<Vec<Scalar>>,
}

/// A YAML scalar of any type, kept as text (`true`, `3`, `stable`); null is nothing.
#[derive(Clone, Debug, PartialEq)]
enum Scalar {
    Text(String),
    Bool(bool),
    Nothing,
}

impl Scalar {
    fn text(self) -> Option<String> {
        match self {
            Scalar::Text(text) => Some(text),
            Scalar::Bool(b) => Some(b.to_string()),
            Scalar::Nothing => None,
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Scalar::Bool(b) => *b,
            Scalar::Text(text) => text.trim() == "true",
            Scalar::Nothing => false,
        }
    }
}

impl<'de> Deserialize<'de> for Scalar {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ScalarVisitor;
        impl<'de> Visitor<'de> for ScalarVisitor {
            type Value = Scalar;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a scalar")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Scalar, E> {
                Ok(Scalar::Bool(v))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Scalar, E> {
                Ok(Scalar::Text(v.to_string()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Scalar, E> {
                Ok(Scalar::Text(v.to_string()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Scalar, E> {
                Ok(Scalar::Text(v.to_string()))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Scalar, E> {
                Ok(Scalar::Text(v.to_string()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Scalar, E> {
                Ok(Scalar::Text(v))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Scalar, E> {
                Ok(Scalar::Nothing)
            }
            fn visit_none<E: de::Error>(self) -> Result<Scalar, E> {
                Ok(Scalar::Nothing)
            }
            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Scalar, D::Error> {
                Scalar::deserialize(d)
            }
            // A list or a mapping where a scalar belongs is not one: skipped as nothing.
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Scalar, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Scalar::Nothing)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Scalar, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Scalar::Nothing)
            }
        }
        deserializer.deserialize_any(ScalarVisitor)
    }
}

impl<'de> Deserialize<'de> for On {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OnVisitor;
        impl<'de> Visitor<'de> for OnVisitor {
            type Value = On;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the events of a workflow")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<On, E> {
                Ok(if v.trim() == "workflow_dispatch" {
                    On::Present(Vec::new())
                } else {
                    On::Absent
                })
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<On, E> {
                self.visit_str(&v)
            }
            fn visit_unit<E: de::Error>(self) -> Result<On, E> {
                Ok(On::Absent)
            }
            fn visit_none<E: de::Error>(self) -> Result<On, E> {
                Ok(On::Absent)
            }
            fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<On, D::Error> {
                On::deserialize(d)
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<On, E> {
                Ok(On::Absent)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<On, A::Error> {
                let mut found = false;
                while let Some(event) = seq.next_element::<Scalar>()? {
                    found |= event == Scalar::Text("workflow_dispatch".into());
                }
                Ok(if found {
                    On::Present(Vec::new())
                } else {
                    On::Absent
                })
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<On, A::Error> {
                let mut on = On::Absent;
                while let Some(event) = map.next_key::<String>()? {
                    if event == "workflow_dispatch" {
                        let body = map.next_value::<Option<Body>>()?;
                        on = On::Present(body.and_then(|b| b.inputs).map_or(Vec::new(), |i| i.0));
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(on)
            }
        }
        deserializer.deserialize_any(OnVisitor)
    }
}

/// `on.workflow_dispatch`'s mapping.
#[derive(Deserialize, Default)]
struct Body {
    #[serde(default)]
    inputs: Option<Inputs>,
}

/// `inputs`, in the file's order.
struct Inputs(Vec<(String, RawInput)>);

impl<'de> Deserialize<'de> for Inputs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InputsVisitor;
        impl<'de> Visitor<'de> for InputsVisitor {
            type Value = Inputs;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a mapping of inputs")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Inputs, E> {
                Ok(Inputs(Vec::new()))
            }
            fn visit_none<E: de::Error>(self) -> Result<Inputs, E> {
                Ok(Inputs(Vec::new()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Inputs, A::Error> {
                let mut inputs = Vec::new();
                while let Some(id) = map.next_key::<String>()? {
                    let raw = map.next_value::<Option<RawInput>>()?.unwrap_or_default();
                    inputs.push((id, raw));
                }
                Ok(Inputs(inputs))
            }
        }
        deserializer.deserialize_map(InputsVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_dispatch_inputs() {
        let file = r#"
name: Release
on:
  push:
    tags: [ "v*" ]
  workflow_dispatch:
    inputs:
      version:
        description: Version to publish
        required: true
      channel:
        type: choice
        options: [ stable, preview ]
        default: stable
      dry_run:
        description: "Build without publishing"
        type: boolean
        default: true
      retries:
        type: number
        default: 3
      target:
        description: Environment
        type: environment
        required: false
      note:
        type: string
        default: ''
      later:
        type: secret-text
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: echo "${{ inputs.version }}"
"#;
        let dispatch = dispatch_of(file).expect("workflow_dispatch");
        assert_eq!(dispatch.name.as_deref(), Some("Release"));
        let ids: Vec<&str> = dispatch.inputs.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "version", "channel", "dry_run", "retries", "target", "note", "later"
            ]
        );
        let input = |id: &str| {
            dispatch
                .inputs
                .iter()
                .find(|i| i.id == id)
                .expect("an input")
        };
        let version = input("version");
        assert_eq!(version.description.as_deref(), Some("Version to publish"));
        assert_eq!(version.label(), "Version to publish");
        assert!(version.required);
        assert_eq!(version.default, None);
        assert_eq!(version.kind, InputKind::String, "no type is a string");

        let channel = input("channel");
        assert_eq!(channel.label(), "channel", "no description: its id");
        assert_eq!(channel.kind, InputKind::Choice);
        assert_eq!(channel.options, ["stable", "preview"]);
        assert_eq!(channel.default.as_deref(), Some("stable"));
        assert!(!channel.required);

        let dry_run = input("dry_run");
        assert_eq!(dry_run.kind, InputKind::Boolean);
        assert_eq!(dry_run.default.as_deref(), Some("true"));

        let retries = input("retries");
        assert_eq!(retries.kind, InputKind::Number);
        assert_eq!(retries.default.as_deref(), Some("3"));

        let target = input("target");
        assert_eq!(target.kind, InputKind::Environment);
        assert!(!target.required);

        assert_eq!(input("note").default.as_deref(), Some(""));
        assert_eq!(input("later").kind, InputKind::Other("secret-text".into()));
    }

    #[test]
    fn finds_workflow_dispatch_in_every_form() {
        let found = |yaml: &str| dispatch_of(yaml).map(|d| d.inputs.len());
        // A scalar, a list, a mapping with nothing, with an empty mapping, with inputs.
        assert_eq!(found("on: workflow_dispatch\n"), Some(0));
        assert_eq!(found("on: [push, workflow_dispatch]\n"), Some(0));
        assert_eq!(found("on:\n  - push\n  - workflow_dispatch\n"), Some(0));
        assert_eq!(found("on:\n  push:\n  workflow_dispatch:\n"), Some(0));
        assert_eq!(found("on:\n  workflow_dispatch: {}\n"), Some(0));
        assert_eq!(
            found("on:\n  workflow_dispatch:\n    inputs:\n"),
            Some(0),
            "inputs with nothing under it"
        );
        assert_eq!(
            found("'on':\n  workflow_dispatch:\n    inputs:\n      a: {}\n      b:\n"),
            Some(2)
        );
        // Without it.
        assert_eq!(found("on: push\n"), None);
        assert_eq!(found("on: [push, pull_request]\n"), None);
        assert_eq!(found("on:\n  push:\n    branches: [main]\n"), None);
        assert_eq!(found("name: No events\njobs: {}\n"), None);
        assert_eq!(found(""), None);
        // A file that does not parse gives none, and does not panic.
        assert_eq!(found("on: [workflow_dispatch\n"), None);
        assert_eq!(found("on:\n  workflow_dispatch:\n inputs: : :\n"), None);
        assert_eq!(found("\u{0}\u{1}"), None);
        assert_eq!(found("- just\n- a list\n"), None);
    }
}
