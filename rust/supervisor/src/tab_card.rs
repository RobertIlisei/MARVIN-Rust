//! What a card shows of the tab it would open: the same fields, whoever asks
//! for the tab.

use marvin_sessions::posture::Direction;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::perform::NewTab;
use crate::util::show;

/// `base`: the branch and the commit its tree is cut from. `label`: the name
/// of its model.
pub(crate) fn tab_card(
    tab: &NewTab,
    base: &Value,
    label: &str,
    wider: &[String],
    requested_by: &Value,
) -> Value {
    let text = |key: &str, none: &str| match &tab.posture[key] {
        Value::Null => none.to_string(),
        v => show(v),
    };
    let follow = tab.follow.as_ref();
    json!({"firstMessage": tab.first_message, "title": tab.title,
        "tree": {"baseRef": base["baseRef"], "baseSha": base["baseSha"], "mode": "worktree"},
        "posture": {"model": tab.posture["model"], "modelLabel": label,
            "effort": text("thinkingMode", ""), "strategy": text("permissionStrategy", ""),
            "mode": text("mode", "agent")},
        "wider": wider, "notCompared": null, "requestedBy": requested_by, "delegation": tab.delegation,
        "follow": follow.map(|(until, _)| json!({"until": until}))})
}

impl Supervisor {
    /// The app's catalogue names the model; without it the id stands.
    pub(crate) fn model_label(&self, model: &str) -> String {
        let shown = (self.model_info)();
        let label = shown["label"]
            .as_str()
            .filter(|_| shown["resolved"] == model);
        label.unwrap_or(model).to_string()
    }

    /// `baseRef` and `baseSha` of a tree made now.
    pub(crate) async fn tree_base(&self, work_dir: &str) -> Value {
        let git = self.followups.trees.git();
        let read = async |args: &[&str]| {
            let out = git.read_or(work_dir, args, "").await;
            Some(marvin_base::js::trim(&out).to_string()).filter(|o| !o.is_empty())
        };
        json!({"baseRef": read(&["symbolic-ref", "--quiet", "--short", "HEAD"]).await,
            "baseSha": read(&["rev-parse", "HEAD"]).await})
    }

    /// The card of a tab that the engine itself would open.
    pub(crate) async fn own_tab_card(
        &self,
        project: &str,
        work_dir: &str,
        tab: &NewTab,
        requested_by: &Value,
    ) -> Value {
        let changes = self.beside_users(project, &tab.posture).await;
        // "Nothing wider" and "not known" must not look the same.
        let not_compared = changes.as_ref().err().map(|e| match e.code {
            Some(_) => "No open tab is known to be yours, so it could not be compared".to_string(),
            None => format!("Its settings could not be compared: {}", e.error),
        });
        let wider: Vec<String> = changes
            .unwrap_or_default()
            .iter()
            .filter(|c| c.direction == Direction::Widen)
            .map(|c| c.field.to_string())
            .collect();
        let label = self.model_label(tab.posture["model"].as_str().unwrap_or_default());
        let base = self.tree_base(work_dir).await;
        let mut card = tab_card(tab, &base, &label, &wider, requested_by);
        card["notCompared"] = not_compared.into();
        card
    }
}
