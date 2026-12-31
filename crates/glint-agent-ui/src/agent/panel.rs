//! What the host of an extension panel can show and answer. A question's
//! identity and the user's replies stay on this side of the sandbox.
use super::AgentView;
use glint_agent::{Decision, PendingPermission};
use gpui_kit::Context;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;

/// The public parts of one question. No tool input or raw request id leaves Glint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    /// The agent's question, as it must be returned to the same agent.
    pub text: String,
    /// The labels in the order the agent offered them.
    pub choices: Vec<String>,
    /// The descriptions alongside the labels.
    pub descriptions: Vec<String>,
    /// The index the agent explicitly recommended, when there is one.
    pub recommended: Option<usize>,
    /// Whether it accepts more than one choice.
    pub multiple: bool,
}

/// A pending group of questions. Kept by native code until the person answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    request_id: String,
    ticket: u64,
    /// The questions as Glint received them.
    pub items: Vec<Prompt>,
    /// A custom reply is possible for agents which take text rather than option ids.
    pub accepts_text: bool,
}

/// A value from Glint's own controls. There is deliberately no decoder for guest replies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Indices into the original choices.
    Choice(Vec<usize>),
    /// A multiple choice can include an extra answer in the text field.
    Mixed(Vec<usize>, String),
    /// What the person wrote.
    Text(String),
    /// The person submitted a partial set of answers.
    Skip,
}

impl Question {
    /// A key to associate this snapshot with the corresponding pending request.
    /// This is for host-side matching only.
    pub fn ticket(&self) -> u64 {
        self.ticket
    }

    /// True even if the same session is shown in two windows, false if the
    /// agent has since asked another question under the same protocol id.
    pub fn same_request(&self, other: &Self) -> bool {
        self.ticket == other.ticket
    }

    fn from_request(pending: &PendingPermission, accepts_text: bool) -> Option<Self> {
        if !pending.is_question() || pending.request.tool_name != "AskUserQuestion" {
            return None;
        }
        let raw = pending.request.input.get("questions")?.as_array()?;
        if raw.is_empty() || raw.len() > 16 {
            return None;
        }
        let mut names = HashSet::new();
        let mut items = Vec::new();
        for q in raw {
            let text = q.get("question")?.as_str()?;
            // Replies use the question as key. Do not lose one to another.
            if text.trim().is_empty() || text.len() > 4096 || !names.insert(text) {
                return None;
            }
            let options = q
                .get("options")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            if options.len() > 32 || (!accepts_text && options.is_empty()) {
                return None;
            }
            let mut choices = Vec::new();
            let mut descriptions = Vec::new();
            let mut recommended = None;
            for (index, option) in options.iter().enumerate() {
                let name = option.get("label")?.as_str()?;
                if name.trim().is_empty()
                    || name.len() > 1024
                    || choices.iter().any(|value| value == name)
                    || (!accepts_text && (name.trim() != name || name.contains(", ")))
                {
                    return None;
                }
                let description = option
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if description.len() > 2048 {
                    return None;
                }
                if recommended.is_none()
                    && option.get("recommended").and_then(Value::as_bool) == Some(true)
                {
                    recommended = Some(index)
                }
                choices.push(name.to_owned());
                descriptions.push(description.to_owned());
            }
            items.push(Prompt {
                text: text.into(),
                choices,
                descriptions,
                recommended,
                multiple: q.get("multiSelect").and_then(Value::as_bool) == Some(true),
            });
        }
        Some(Self {
            request_id: pending.request_id.clone(),
            ticket: pending.ticket(),
            items,
            accepts_text,
        })
    }

    fn decision(&self, request: &PendingPermission, answers: &[Answer]) -> Option<Decision> {
        if answers.len() != self.items.len() {
            return None;
        }
        if answers.iter().all(|v| matches!(v, Answer::Skip)) {
            return Some(super::question::skipped());
        }
        let mut result = serde_json::Map::new();
        for (q, answer) in self.items.iter().zip(answers) {
            let label = match answer {
                Answer::Choice(indices) | Answer::Mixed(indices, _) => {
                    if indices.is_empty() || (!q.multiple && indices.len() > 1) {
                        return None;
                    }
                    let mut chosen = HashSet::new();
                    let mut labels = Vec::new();
                    for i in indices {
                        if !chosen.insert(i) {
                            return None;
                        }
                        labels.push(q.choices.get(*i)?.as_str());
                    }
                    if let Answer::Mixed(_, text) = answer {
                        if !q.multiple
                            || !self.accepts_text
                            || text.trim().is_empty()
                            || text.len() > 4096
                        {
                            return None;
                        }
                        labels.push(text.as_str());
                    }
                    labels.join(", ")
                }
                Answer::Text(text)
                    if self.accepts_text && !text.trim().is_empty() && text.len() <= 4096 =>
                {
                    text.clone()
                }
                Answer::Text(_) => return None,
                // ACP resolves exact option labels. Passing the prose used
                // by other agents could accidentally select that option.
                Answer::Skip if !self.accepts_text => continue,
                Answer::Skip => super::question::SKIPPED.into(),
            };
            result.insert(q.text.clone(), Value::String(label));
        }
        let questions = &request.request.input["questions"];
        Some(Decision::Allow {
            input: json!({"questions":questions,"answers":result}),
            permissions: Vec::new(),
        })
    }
}

impl AgentView {
    /// Which pending requests can safely be answered with the native panel controls.
    pub fn panel_questions(&self) -> Vec<Question> {
        if self.lost_machine() {
            return Vec::new();
        }
        self.session
            .thread()
            .pending_permissions()
            .iter()
            .filter(|p| p.is_question())
            // The extra group lets the host flag a partial snapshot.
            .take(17)
            .filter(|p| self.session.accepts_question(&p.request_id, p.ticket()))
            .filter_map(|p| Question::from_request(p, !self.agent().speaks_acp()))
            .collect()
    }

    /// Whether the answer was queued. A caller that reports delivery to
    /// the person must await the task from `send_panel_answer` instead.
    pub fn answer_panel(
        &mut self,
        question: &Question,
        answers: &[Answer],
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(write) = self.send_panel_answer(question, answers, cx) {
            write.detach();
            return true;
        }
        false
    }

    /// Reserve this exact request. The returned task finishes once the
    /// process wrote the reply or restored the failed request for retry.
    pub fn send_panel_answer(
        &mut self,
        question: &Question,
        answers: &[Answer],
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::Task<bool>> {
        if self.lost_machine() {
            return None;
        }
        let mut same_id = self
            .session
            .thread()
            .pending_permissions()
            .iter()
            .filter(|p| p.request_id == question.request_id);
        let live = same_id.next()?;
        if same_id.next().is_some() || !live.is_question() || live.ticket() != question.ticket {
            return None;
        }
        let current = Question::from_request(live, !self.agent().speaks_acp())?;
        let decision = current.decision(live, answers)?;
        let write =
            self.session
                .answer_question(&question.request_id, question.ticket, decision)?;
        self.check_tab(cx);
        cx.notify();
        Some(cx.spawn(async move |this, cx| {
            let result = write.wait().await;
            this.update(cx, |this, cx| {
                let sent = this.session.finish_question_write(result);
                this.check_tab(cx);
                cx.notify();
                sent
            })
            .unwrap_or(false)
        }))
    }
}
