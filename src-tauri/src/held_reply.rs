//! What Bram's answers add when a Codex or Antigravity assignment still holds
//! an item (held-item-reply-names-the-assignment). Those agents report a
//! finished subagent themselves, and a plain "ok" let one tell the user to
//! click Commit while the item was held (2027-01-01). Claude's and OpenCode's
//! subagents are seen to finish, so their holds add nothing here.
use crate::guard_policy::{AssignmentIntent, AssignmentOp};
use crate::DelegatedBindings;
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeldReply {
    still_held: Vec<HeldAssignment>,
    next: &'static str,
}

#[derive(Debug, PartialEq, Serialize)]
struct HeldAssignment {
    id: String,
    items: Vec<String>,
    label: String,
    command: String,
}

const NEXT: &str = "The user can't commit these items yet. For each entry in stillHeld: check that the subagent and every command it started have finished, then run its command from the project root, exactly as given, in the parent session. Read .bram/.worklist-result.json and look for released: true. To run one again, change the nonce.";

/// The assignments that hold any of `requested`; None when there are none.
pub(crate) fn held_reply(bindings: &DelegatedBindings, requested: &[String]) -> Option<HeldReply> {
    let still_held: Vec<_> = bindings
        .bindings
        .iter()
        .filter(|(_, b)| b.dispatch.is_some() && b.ids.iter().any(|id| requested.contains(id)))
        .map(|(id, b)| HeldAssignment {
            id: id.clone(),
            items: b.ids.clone(),
            label: b.agent_type.clone(),
            command: complete_command(id),
        })
        .collect();
    (!still_held.is_empty()).then_some(HeldReply {
        still_held,
        next: NEXT,
    })
}

/// The one shape the guard accepts (`guard_policy::assignment_intent`).
fn complete_command(id: &str) -> String {
    let intent = AssignmentIntent {
        nonce: format!("complete-{id}"),
        route: "worklist-assignments".into(),
        body: AssignmentOp::Complete { id: id.into() },
    };
    format!(
        "echo '{}' > .bram/.worklist-intent.json",
        serde_json::to_string(&intent).unwrap_or_default()
    )
}

/// `body`, a JSON object, with the reply's fields added; unchanged without one.
pub(crate) fn with_held(body: String, held: Option<HeldReply>) -> String {
    let Some(held) = held else {
        return body;
    };
    let (Ok(mut value), Ok(extra)) = (
        serde_json::from_str::<serde_json::Value>(&body),
        serde_json::to_value(held),
    ) else {
        return body;
    };
    crate::merge_json_object_fields(&mut value, &extra);
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{guard_policy::assignment_intent, DelegatedBinding, DispatchKey};

    fn bindings(rows: &[(&str, &str, Option<&str>)]) -> DelegatedBindings {
        let mut out = DelegatedBindings::default();
        for (id, item, provider) in rows {
            out.bindings.insert(
                id.to_string(),
                DelegatedBinding {
                    ids: vec![item.to_string()],
                    agent_type: "spawn_agent clock".into(),
                    dispatch: provider.map(|p| DispatchKey {
                        provider: p.into(),
                        call: "call_1".into(),
                    }),
                    ..DelegatedBinding::default()
                },
            );
        }
        out
    }

    const OK: &str = r#"{"ok":true,"advanced":["clock"]}"#;

    #[test]
    fn a_codex_or_antigravity_hold_names_a_command_the_guard_accepts() {
        for provider in ["codex", "antigravity"] {
            let b = bindings(&[
                ("dispatch-1", "clock", Some(provider)),
                ("dispatch-2", "other", Some(provider)),
            ]);
            let body = with_held(OK.into(), held_reply(&b, &["clock".into()]));
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["ok"], true);
            assert_eq!(v["advanced"][0], "clock");
            let held = v["stillHeld"].as_array().unwrap();
            assert_eq!(held.len(), 1, "only the requested item's assignment");
            assert_eq!(held[0]["id"], "dispatch-1");
            assert_eq!(held[0]["items"][0], "clock");
            let intent = assignment_intent(held[0]["command"].as_str().unwrap()).unwrap();
            assert_eq!(
                intent.body,
                AssignmentOp::Complete {
                    id: "dispatch-1".into()
                }
            );
            assert!(v["next"].as_str().unwrap().contains("can't commit"));
        }
    }

    #[test]
    fn other_holds_and_no_hold_leave_the_answer_as_it_was() {
        for b in [
            bindings(&[]),
            // A Claude or OpenCode subagent: no dispatch key.
            bindings(&[("a4bee0543ad8b7e76", "clock", None)]),
            bindings(&[("dispatch-2", "other", Some("codex"))]),
        ] {
            assert_eq!(with_held(OK.into(), held_reply(&b, &["clock".into()])), OK);
        }
    }
}
