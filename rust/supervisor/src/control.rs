//! The user's actions on the supervisor, the daily budget and the pauses
//! (`applySupervisorAction` and its neighbours in `supervisor-state.ts`).

use marvin_base::{js, json};
use marvin_followups::supervisor::state::{
    ACT_LIMITS, AUTONOMY_CATEGORIES, DELEGATION_LEVELS, MAX_CHARTER_CHARS, MAX_DAILY_BUDGET_USD,
};
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::inbox::Draft;
use crate::policy::rank;
use crate::rights;
use crate::util::{lock, number, show, since_today, str_of, too_long, warn};

const PERSONALITIES: [&str; 3] = ["marvin", "neutral", "ultron"];
const MAX_START_DELEGATIONS: usize = 50;
pub const TOKEN_REFUSAL: &str =
    "supervisor routes need the per-boot capability token (ADR-0127 §5)";

/// An HTTP status and what it says.
pub type Refusal = (u16, String);

fn refuse<T>(status: u16, error: impl Into<String>) -> Result<T, Refusal> {
    Err((status, error.into()))
}

fn shadow_all() -> Value {
    json!({"questions": "shadow", "nudges": "shadow", "posture": "shadow", "confirms": "shadow"})
}

/// `shadow` or `autonomous` for a category, `off` when the supervisor is.
pub fn category_mode(state: &Value, category: &str) -> &'static str {
    if state["mode"] == "off" {
        "off"
    } else if state["autonomy"][category] == "autonomous" {
        "autonomous"
    } else {
        "shadow"
    }
}

/// The limits as `/status` names them, and as the state does.
const LIMIT_NAMES: [(&str, &str); 3] = [
    ("maxActionsPerWake", "maxActionsPerWake"),
    ("perTabRate", "perTabActsPer10Min"),
    ("globalRate", "globalActsPer10Min"),
];

/// The second state lets the supervisor do something the first did not.
fn allows_more(before: &Value, after: &Value) -> bool {
    let cap = |s: &Value| s["caps"]["dailyBudgetUsd"].as_f64().unwrap_or(0.0);
    let on = |s: &Value| s["mode"] != "off";
    let level = |s: &Value, tab: &str| rank(s["delegation"][tab].as_str());
    let limit = |s: &Value, name: &str| s["caps"][name].as_u64().unwrap_or(0);
    cap(after) > cap(before)
        || ACT_LIMITS
            .iter()
            .any(|(name, _)| limit(after, name) > limit(before, name))
        || on(after) && !on(before)
        || AUTONOMY_CATEGORIES
            .iter()
            .any(|c| after["autonomy"][c] == "autonomous" && before["autonomy"][c] != "autonomous")
        || after["delegation"]
            .as_object()
            .is_some_and(|map| map.keys().any(|tab| level(after, tab) > level(before, tab)))
}

fn valid_cap(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0 && *v <= MAX_DAILY_BUDGET_USD)
}

fn cap_refusal() -> String {
    format!(
        "capUsd must be a number above 0 and at most {}",
        js::number_to_string(MAX_DAILY_BUDGET_USD)
    )
}

impl Supervisor {
    /// The daily cap is reached.
    pub fn over_budget(&self, state: &Value) -> bool {
        since_today(str_of(&state["spend"], "day"), &self.now_iso())
            && state["spend"]["usd"].as_f64().unwrap_or(0.0)
                >= state["caps"]["dailyBudgetUsd"].as_f64().unwrap_or(0.0)
    }

    pub(crate) fn commit(&self, project: &str, state: Value) -> Result<Value, String> {
        let state = self.followups.supervisor.commit(project, state)?;
        self.announce(
            "supervisor.state",
            json!({
                "projectId": project,
                "revision": state["revision"],
                "mode": state["mode"],
                "paused": state["paused"],
            }),
        );
        Ok(state)
    }

    fn delegation_error(&self, state: &Value, id: &str, level: Option<&Value>) -> Option<String> {
        if id.is_empty() || js::len(id) > 200 {
            return Some("marvinSessionId required".into());
        }
        if state["supervisorSessionId"].as_str() == Some(id) || self.is_supervisor_session(id) {
            return Some("a supervisor session cannot be delegated or targeted".into());
        }
        if !level
            .and_then(Value::as_str)
            .is_some_and(|l| DELEGATION_LEVELS.contains(&l))
        {
            return Some(format!(
                "level must be one of {}",
                DELEGATION_LEVELS.join(", ")
            ));
        }
        None
    }

    pub(crate) fn set_delegation(state: &mut Value, id: &str, level: &str) {
        let Some(map) = state["delegation"].as_object_mut() else {
            return;
        };
        if level == "off" {
            map.shift_remove(id);
        } else {
            map.insert(id.into(), level.into());
        }
    }

    /// A tab that is gone has no delegation.
    pub(crate) fn undelegate(&self, project: &str, session: &str) -> Result<(), String> {
        let _held = lock(&self.states);
        let mut s = self.state(project);
        if s["delegation"].get(session).is_none() {
            return Ok(());
        }
        Self::set_delegation(&mut s, session, "off");
        self.commit(project, s).map(|_| ())
    }

    /// For the engine's own calls, which carry out what the user allowed
    /// before. The answer is the new state.
    pub fn apply_action(&self, input: &Value, token: Option<&str>) -> Result<Value, Refusal> {
        self.apply_action_by(input, token, Hand::User)
    }

    /// The same for a request, which only the user may make when it widens what
    /// the supervisor may do ([`rights`]).
    pub fn apply_action_by(
        &self,
        input: &Value,
        token: Option<&str>,
        hand: Hand,
    ) -> Result<Value, Refusal> {
        if !self.followups.supervisor.verify_token(token) {
            return refuse(403, TOKEN_REFUSAL);
        }
        if !input.is_object() && !input.is_array() {
            return refuse(400, "body must be an object");
        }
        let project = input["projectId"].as_str().map_or("", js::trim).to_string();
        if !marvin_base::paths::is_safe_project_dir(&project) {
            return refuse(400, "invalid projectId");
        }
        let action = input.get("action");
        let name = action.and_then(Value::as_str).unwrap_or_default();
        let Some(right) = rights::of("", name) else {
            return refuse(400, "unknown action");
        };
        // The emergency stop is not a mode: it changes nothing the user set.
        if ["stop-all", "release"].contains(&right.action) {
            right.check(hand, false).or_else(|why| refuse(403, why))?;
            if right.action == "release" {
                self.release_stop(&project, hand)?;
            } else {
                self.stop_all(&project, input, hand)?;
            }
            return Ok(self.state(&project));
        }
        if right.action == "new-tabs" {
            self.set_new_tabs(&project, input, hand, right)?;
            return Ok(self.state(&project));
        }
        let held = lock(&self.states);
        let mut s = self.state(&project);
        let before = s.clone();
        let mut detail = String::new();
        match right.action {
            "start" => self.start(&mut s, input)?,
            "stop" | "disable" => {
                s["mode"] = "off".into();
                s["autonomy"] = shadow_all();
            }
            "pause" | "kill" => {
                s["paused"] = true.into();
                let reason = if name == "kill" { "kill" } else { "user" };
                s["pause"] = json!({"reason": reason, "at": self.now_iso()});
            }
            "resume" | "wakeNow" => {
                if s["mode"] == "off" {
                    return refuse(409, "the supervisor is off — start it first");
                }
                if self.over_budget(&s) {
                    return refuse(
                        409,
                        format!(
                            "over the daily cap (${:.2} of ${}) — raise the cap first",
                            s["spend"]["usd"].as_f64().unwrap_or(0.0),
                            show(&s["caps"]["dailyBudgetUsd"])
                        ),
                    );
                }
                s["paused"] = false.into();
                s["pause"] = Value::Null;
            }
            "cap" => {
                let Some(cap) = valid_cap(input.get("capUsd")) else {
                    return refuse(400, cap_refusal());
                };
                s["caps"]["dailyBudgetUsd"] = number(cap);
                detail = format!("${}", js::number_to_string(cap));
            }
            "limits" => {
                let mut said = Vec::new();
                for (name, cap) in LIMIT_NAMES {
                    let Some(wanted) = input.get(name) else {
                        continue;
                    };
                    let most = ACT_LIMITS.iter().find(|(c, _)| *c == cap);
                    let most = most.map_or(0, |(_, most)| *most);
                    let Some(n) = wanted.as_u64().filter(|n| (1..=most).contains(n)) else {
                        return refuse(
                            400,
                            format!("{name} must be a whole number from 1 to {most}"),
                        );
                    };
                    s["caps"][cap] = n.into();
                    said.push(format!("{name}={n}"));
                }
                if said.is_empty() {
                    let names = LIMIT_NAMES.map(|(name, _)| name);
                    return refuse(400, format!("give one of {}", names.join(", ")));
                }
                detail = said.join(" ");
            }
            "autonomy" => {
                let category = str_of(input, "category");
                if !AUTONOMY_CATEGORIES.contains(&category) {
                    return refuse(
                        400,
                        format!("category must be one of {}", AUTONOMY_CATEGORIES.join(", ")),
                    );
                }
                let value = str_of(input, "value");
                if value != "shadow" && value != "autonomous" {
                    return refuse(400, "value must be shadow or autonomous");
                }
                if s["mode"] == "off" {
                    return refuse(409, "the supervisor is off — start it first");
                }
                s["autonomy"][category] = value.into();
                detail = format!("{category}={value}");
            }
            "mode" => {
                let mode = str_of(input, "mode");
                if mode != "shadow" && mode != "off" {
                    return refuse(
                        400,
                        "mode takes off or shadow; autonomy is switched per category (`autonomy {category, value}`)",
                    );
                }
                s["mode"] = mode.into();
                s["autonomy"] = shadow_all();
                if mode == "shadow" && s["supervisorSessionId"].is_null() {
                    s["supervisorSessionId"] = uuid::Uuid::new_v4().to_string().into();
                }
                detail = mode.into();
            }
            "delegate" => {
                let id = input["marvinSessionId"]
                    .as_str()
                    .map_or("", js::trim)
                    .to_string();
                if let Some(why) = self.delegation_error(&s, &id, input.get("level")) {
                    return refuse(400, why);
                }
                let level = str_of(input, "level");
                if level == "off" {
                    self.note_left_out(&project, &id)
                        .or_else(|why| refuse(500, why))?;
                }
                Self::set_delegation(&mut s, &id, level);
                detail = format!("{id}={level}");
            }
            "charter" => {
                let Some(text) = input["text"].as_str() else {
                    return refuse(400, "text required");
                };
                if let Some(why) = too_long("the charter", text, MAX_CHARTER_CHARS) {
                    return refuse(400, why);
                }
                s["charter"] = text.into();
                s["charterUpdatedAt"] = self.now_iso().into();
            }
            "personality" => {
                let wanted = str_of(input, "personality");
                if !PERSONALITIES.contains(&wanted) {
                    return refuse(
                        400,
                        format!("personality must be one of {}", PERSONALITIES.join(", ")),
                    );
                }
                if s["personality"].as_str() != Some(wanted) {
                    s["sdkSessionId"] = Value::Null;
                    s["sdkSessionStartedAt"] = Value::Null;
                    s["sdkSessionCostUsd"] = 0.into();
                    s["lastInputTokens"] = 0.into();
                }
                s["personality"] = wanted.into();
                detail = wanted.into();
            }
            _ => return refuse(400, "unknown action"),
        }
        right
            .check(hand, allows_more(&before, &s))
            .or_else(|why| refuse(403, why))?;
        let state = self.commit(&project, s).or_else(|why| refuse(500, why))?;
        drop(held);
        if state["paused"] != true || state["mode"] == "off" {
            self.supersede_inbox(&project, |i| i["kind"] == "guardrail", hand.name());
        }
        let tab = (name == "delegate").then(|| {
            input
                .get("marvinSessionId")
                .map_or_else(|| "undefined".into(), show)
        });
        let by = hand.name();
        let reason = if detail.is_empty() {
            format!("{by}: {name}")
        } else {
            format!("{by}: {name} {detail}")
        };
        self.followups.ledger.append(
            &project,
            &json!({
                "kind": "control",
                "verb": name,
                "by": by,
                "tab": tab,
                "wakeId": null,
                "mode": state["mode"],
                "reason": reason,
            }),
        );
        self.loops.control(&project, name);
        Ok(state)
    }

    fn start(&self, s: &mut Value, input: &Value) -> Result<(), Refusal> {
        if s["supervisorSessionId"].is_null() {
            s["supervisorSessionId"] = uuid::Uuid::new_v4().to_string().into();
        }
        let none = Vec::new();
        let delegations = match input.get("delegations") {
            None => &none,
            Some(v) => match v.as_array() {
                Some(all) if all.len() <= MAX_START_DELEGATIONS => all,
                _ => {
                    return refuse(
                        400,
                        format!("delegations must be an array of at most {MAX_START_DELEGATIONS}"),
                    );
                }
            },
        };
        let id_of = |d: &Value| d["sessionId"].as_str().map_or("", js::trim).to_string();
        for d in delegations {
            if let Some(why) = self.delegation_error(s, &id_of(d), d.get("level")) {
                return refuse(400, format!("delegations: {why}"));
            }
        }
        let cap = input.get("capUsd");
        if cap.is_some() && valid_cap(cap).is_none() {
            return refuse(400, cap_refusal());
        }
        let charter = input.get("charter");
        if charter.is_some_and(|c| !c.is_string()) {
            return refuse(400, "charter must be a string");
        }
        if let Some(why) = charter
            .and_then(Value::as_str)
            .and_then(|c| too_long("the charter", c, MAX_CHARTER_CHARS))
        {
            return refuse(400, why);
        }
        // "Start in shadow", always.
        s["mode"] = "shadow".into();
        s["autonomy"] = shadow_all();
        s["paused"] = false.into();
        s["pause"] = Value::Null;
        for d in delegations {
            Self::set_delegation(s, &id_of(d), str_of(d, "level"));
        }
        if let Some(cap) = valid_cap(cap) {
            s["caps"]["dailyBudgetUsd"] = number(cap);
        }
        if let Some(text) = charter.and_then(Value::as_str) {
            s["charter"] = text.into();
            s["charterUpdatedAt"] = self.now_iso().into();
        }
        Ok(())
    }

    /// Somebody changed the supervisor's model or effort: said in the ledger of
    /// every project whose supervisor is on.
    pub fn note_role_change(&self, what: &str, value: Option<&str>, hand: Hand) {
        for project in self.enabled_projects() {
            let held = lock(&self.states);
            let state = self.commit(&project, self.state(&project));
            drop(held);
            let Ok(state) = state else { continue };
            let mut line = json!({
                "kind": "control",
                "verb": what,
                "by": hand.name(),
                "tab": null,
                "wakeId": null,
                "mode": state["mode"],
                "reason": format!("{}: {what} {}, from the next wake", hand.name(), value.unwrap_or("default")),
            });
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                line[what] = value.into();
            }
            self.followups.ledger.append(&project, &line);
        }
    }

    /// The projects whose supervisor is on.
    pub fn enabled_projects(&self) -> Vec<String> {
        marvin_base::fsx::read_dir_names(&self.data.0.join("supervisor"))
            .unwrap_or_default()
            .into_iter()
            .filter(|p| marvin_base::paths::is_safe_project_dir(p))
            .filter(|p| self.state(p)["mode"] != "off")
            .collect()
    }

    /// The runtime stops the supervisor and says why, with a card.
    pub fn pause_for_fault(&self, project: &str, reason: &str, code: &str) -> Value {
        let held = lock(&self.states);
        let mut s = self.state(project);
        s["paused"] = true.into();
        s["pause"] =
            json!({"reason": code, "at": self.now_iso(), "detail": js::slice_to(reason, 500)});
        let state = self.commit(project, s).unwrap_or_else(|why| {
            warn(&format!("[supervisor] pause not saved: {why}"));
            self.state(project)
        });
        drop(held);
        let ledger_id = uuid::Uuid::new_v4().to_string();
        let label = match code {
            "budget" => "Daily cap reached",
            "breaker" => "Too many acts in one wake",
            "refusals" => "Paused after refused calls",
            _ => "Paused after repeated failures",
        };
        let at = state["pause"]["at"].as_str().unwrap_or(&ledger_id);
        let mut draft = Draft::new(
            None,
            "guardrail",
            json!({"code": code, "label": label}),
            if state["mode"] == "autonomous" {
                "autonomous"
            } else {
                "shadow"
            },
        );
        draft.guardrail = json!({"kind": code, "detail": js::slice_to(reason, 500),
            "verb": if code == "budget" { "raise-cap" } else { "resume" }});
        draft.act = json!({"type": "guardrail", "pause": code});
        draft.ledger_id = Some(ledger_id.clone());
        draft.dedupe_key = Some(format!("guardrail:{code}:{at}"));
        let item = self.add_inbox_item(project, draft).ok();
        let mut line = json!({
            "id": ledger_id,
            "kind": "control",
            "verb": "auto-pause",
            "by": "marvin",
            "tab": null,
            "wakeId": null,
            "mode": state["mode"],
            "decision": "escalate",
            "reason": reason,
            "reasonCode": code,
        });
        if let Some(item) = item {
            line["inboxItemId"] = item["id"].clone();
        }
        self.followups.ledger.append(project, &line);
        self.loops.control(project, "pause");
        state
    }

    /// What a wake leaves behind: `updateSupervisorRuntime`.
    pub fn update_runtime(&self, project: &str, patch: &Value) -> Result<Value, String> {
        let _held = lock(&self.states);
        let mut s = self.state(project);
        for key in [
            "lastWake",
            "sdkSessionId",
            "sdkSessionStartedAt",
            "sdkSessionCostUsd",
            "lastInputTokens",
        ] {
            if let Some(value) = patch.get(key) {
                s[key] = value.clone();
            }
        }
        if let Some(add) = patch["addSpendUsd"].as_f64().filter(|v| v.is_finite()) {
            let conversation = patch["spendKind"] == "conversation";
            self.add_spend(&mut s, add.max(0.0), "ownUsd", conversation);
        }
        self.commit(project, s)
    }

    fn add_spend(&self, s: &mut Value, add: f64, bucket: &str, conversation: bool) {
        let today = self.now_iso()[..10].to_string();
        if !since_today(str_of(&s["spend"], "day"), &today) {
            s["spend"] =
                json!({"day": today, "usd": 0, "ownUsd": 0, "tabsUsd": 0, "conversationUsd": 0});
        }
        let mut grow = |key: &str| {
            let now = s["spend"][key].as_f64().unwrap_or(0.0);
            s["spend"][key] = number(now + add);
        };
        grow("usd");
        grow(bucket);
        if conversation {
            grow("conversationUsd");
        }
    }

    /// A turn the supervisor started or answered into costs its budget.
    pub fn note_tab_spend(&self, project: &str, cost_usd: Option<f64>) {
        let held = lock(&self.states);
        let mut s = self.state(project);
        let add = cost_usd
            .filter(|v| v.is_finite())
            .map_or(0.0, |v| v.max(0.0));
        self.add_spend(&mut s, add, "tabsUsd", false);
        let state = self.commit(project, s);
        drop(held);
        let Ok(state) = state else {
            warn(&format!(
                "[supervisor] spend not saved: {}",
                json::stringify(&Value::from(project))
            ));
            return;
        };
        if state["mode"] != "off" && state["paused"] != true && self.over_budget(&state) {
            let usd = |v: &Value| v.as_f64().unwrap_or(0.0);
            self.pause_for_fault(
                project,
                &format!(
                    "daily cap reached: ${:.2} of ${} (tab turns it started: ${:.2})",
                    usd(&state["spend"]["usd"]),
                    show(&state["caps"]["dailyBudgetUsd"]),
                    usd(&state["spend"]["tabsUsd"])
                ),
                "budget",
            );
        }
    }
}
