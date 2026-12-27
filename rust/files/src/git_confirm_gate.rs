//! `git-confirm-gate.ts`: the policy, then the token a `confirm` needs.

use marvin_policy::git_write_confirm_registry::ConfirmRegistry;
use marvin_policy::git_write_policy::{
    GitOp, GitWriteClass, GitWriteDecision, GitWriteSeverity, git_write_policy,
};
use serde_json::json;

use crate::reply::{Reply, Step, stop};

pub fn severity(decision: &GitWriteDecision) -> GitWriteSeverity {
    decision.severity.unwrap_or(GitWriteSeverity::Warn)
}

/// `Ok` to go on; otherwise the deny, needs-confirm or token answer.
pub fn confirm_gate(
    confirms: &ConfirmRegistry,
    token: Option<&str>,
    op: &GitOp,
    cwd: &str,
) -> Step<()> {
    let decision = git_write_policy(op);
    match decision.class {
        GitWriteClass::Deny => stop(Reply::json(
            403,
            &json!({ "error": "policy-deny", "reason": decision.reason, "op": op }),
        )),
        GitWriteClass::Auto => Ok(()),
        GitWriteClass::Confirm => {
            let Some(token) = token.filter(|t| !t.is_empty()) else {
                return stop(Reply::json(
                    409,
                    &json!({
                        "error": "needs-confirm",
                        "severity": severity(&decision),
                        "reason": decision.reason,
                        "op": op,
                    }),
                ));
            };
            match confirms.consume(Some(token), op, cwd) {
                Ok(()) => Ok(()),
                Err(why) => stop(Reply::json(
                    409,
                    &json!({ "error": "token-rejected", "reason": why.0 }),
                )),
            }
        }
    }
}
