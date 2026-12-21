//! Verify the exact history binding, model and tool set before submitting any text.
use crate::provider::Model;
use crate::{AccessMode, Event, Fault, Outcome, wire};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(crate) fn id() -> Result<String, Fault> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Fault::Unavailable)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

#[derive(PartialEq, Eq)]
enum Phase {
    Opening,
    Idle,
    Starting,
    Running,
    Closing,
}

pub enum Effect {
    Ignore,
    Ready,
    Progress(Event),
    Reply(Value),
    Done(Outcome),
    Closed,
}

pub struct Bridge {
    pub epoch: String,
    pub history: Vec<crate::sessions::Message>,
    pub truncated: bool,
    expected_pi: Option<String>,
    resume: bool,
    model: Model,
    session: String,
    phase: Phase,
    run: Option<String>,
    stopping: bool,
    next_in: u64,
    next_out: u64,
    last: Vec<u8>,
    partial: HashSet<String>,
    finished: HashSet<String>,
    denied: HashMap<String, Value>,
}

impl Bridge {
    pub fn new(session: &str, model: Model) -> Result<Self, Fault> {
        Ok(Self {
            model,
            history: Vec::new(),
            truncated: false,
            expected_pi: None,
            resume: false,
            epoch: id()?,
            session: session.to_owned(),
            phase: Phase::Opening,
            run: None,
            stopping: false,
            next_in: 1,
            next_out: 1,
            last: Vec::new(),
            partial: HashSet::new(),
            finished: HashSet::new(),
            denied: HashMap::new(),
        })
    }

    fn frame(&mut self, kind: &str, body: Value) -> Value {
        let mut frame = json!({"v":1, "epoch":self.epoch, "seq":self.next_out, "from":"rust",
            "sessionId":self.session, "kind":kind, "body":body});
        if let Some(run) = &self.run {
            frame["runId"] = json!(run);
        }
        self.next_out += 1;
        frame
    }

    pub fn open(&mut self, archive: Option<&crate::provider::Archive>) -> Value {
        let mut body = json!({"intent":"new","mode":"read","provider":self.model.provider,"model":self.model.model});
        if let Some(archive) = archive {
            self.expected_pi = Some(archive.pi_id.clone());
            self.resume = archive.resume;
            if archive.resume {
                body["intent"] = json!("resume");
                body["piSessionId"] = json!(archive.pi_id);
            }
        }
        self.frame("session.open", body)
    }

    pub fn start(&mut self, run: &str, text: String) -> Result<Value, Fault> {
        if self.phase != Phase::Idle {
            return Err(Fault::Busy);
        }
        self.phase = Phase::Starting;
        self.run = Some(run.into());
        self.stopping = false;
        Ok(self.frame("run.start", json!({"text":text})))
    }

    pub fn cancel(&mut self) -> Value {
        self.stopping = true;
        self.frame("run.cancel", json!({}))
    }

    pub fn close(&mut self) -> Value {
        self.phase = Phase::Closing;
        self.frame("session.close", json!({}))
    }

    pub fn accept(&mut self, line: Vec<u8>, retired: &HashSet<String>) -> Result<Effect, Fault> {
        let f = wire::decode(&line)?;
        let epoch = f["epoch"].as_str().unwrap();
        if retired.contains(epoch) {
            return Ok(Effect::Ignore);
        }
        if epoch != self.epoch || f["sessionId"] != self.session {
            return Err(Fault::Protocol);
        }
        if self.last == line {
            return Ok(Effect::Ignore);
        }
        if f["seq"] != self.next_in {
            return Err(Fault::Protocol);
        }
        self.next_in += 1;
        self.last = line;
        let kind = f["kind"].as_str().unwrap();
        let b = &f["body"];
        if kind == "worker.error" {
            if self.phase == Phase::Opening
                && (self.expected_pi.is_some() || self.model != crate::provider::MOCK)
            {
                return Ok(Effect::Done(Outcome::Failed(
                    b["code"].as_str().unwrap().into(),
                )));
            }
            return Err(Fault::WorkerLost);
        }
        if f["runId"].as_str() != self.run.as_deref() {
            return Err(Fault::Protocol);
        }
        match (&self.phase, kind) {
            (Phase::Opening, "history.item") if self.resume => {
                let message_id = b["messageId"].as_str().unwrap().to_owned();
                if self.history.len() >= 100 || !self.finished.insert(message_id.clone()) {
                    return Err(Fault::Protocol);
                }
                self.history.push(crate::sessions::Message {
                    run_id: format!("history-{message_id}"),
                    message_id,
                    role: if b["role"] == "user" {
                        "user"
                    } else {
                        "assistant"
                    },
                    text: b["text"].as_str().unwrap().to_owned(),
                });
                Ok(Effect::Ignore)
            }
            (Phase::Opening, "session.ready") => {
                self.truncated = b["historyTruncated"] == true;
                if b["provider"] != self.model.provider
                    || b["model"] != self.model.model
                    || b["sdkVersion"] != "1.10.0"
                    || self
                        .expected_pi
                        .as_ref()
                        .is_some_and(|id| b["piSessionId"] != *id)
                    || (self.truncated && self.history.len() != 100)
                    || (self.resume && self.history.is_empty())
                {
                    return Err(Fault::Protocol);
                }
                let expected = AccessMode::Read.tools();
                let active = b["activeTools"].as_array().unwrap();
                if active.len() != expected.len()
                    || !expected.iter().all(|t| active.iter().any(|a| a == t))
                {
                    return Err(Fault::ToolsetMismatch);
                }
                self.phase = Phase::Idle;
                Ok(Effect::Ready)
            }
            (Phase::Starting, "run.started") => {
                self.phase = Phase::Running;
                Ok(if self.stopping {
                    Effect::Ignore
                } else {
                    Effect::Progress(Event::Started)
                })
            }
            (Phase::Running, "run.retrying") => Ok(if self.stopping {
                Effect::Ignore
            } else {
                Effect::Progress(Event::Retrying {
                    attempt: b["attempt"].as_u64().unwrap(),
                    delay_ms: b["delayMs"].as_u64().unwrap(),
                })
            }),
            (Phase::Running, "text.delta" | "message.final") => {
                let message_id = b["messageId"].as_str().unwrap().to_owned();
                if self.finished.contains(&message_id) {
                    return Err(Fault::Protocol);
                }
                if self.stopping {
                    return Ok(Effect::Ignore);
                }
                if kind == "text.delta" {
                    self.partial.insert(message_id.clone());
                    Ok(Effect::Progress(Event::Delta {
                        message_id,
                        text: b["delta"].as_str().unwrap().into(),
                    }))
                } else {
                    self.partial.remove(&message_id);
                    self.finished.insert(message_id.clone());
                    Ok(Effect::Progress(Event::Final {
                        message_id,
                        text: b["text"].as_str().unwrap().into(),
                    }))
                }
            }
            (Phase::Running, "tool.request") => self.deny_tool(b),
            (Phase::Starting | Phase::Running, "run.settled") => {
                let outcome = match (self.stopping, b["outcome"].as_str()) {
                    (true, Some("cancelled")) => Outcome::Cancelled,
                    (false, Some("failed")) => {
                        Outcome::Failed(b["error"]["code"].as_str().unwrap().into())
                    }
                    (false, Some("completed"))
                        if self.phase == Phase::Running && self.partial.is_empty() =>
                    {
                        Outcome::Completed
                    }
                    (false, Some("handled"))
                        if self.phase == Phase::Running && self.partial.is_empty() =>
                    {
                        Outcome::Handled
                    }
                    _ => return Err(Fault::Protocol),
                };
                self.finished.extend(self.partial.drain());
                self.denied.clear();
                self.phase = Phase::Idle;
                self.run = None;
                Ok(Effect::Done(outcome))
            }
            (Phase::Closing, "session.closed") => Ok(Effect::Closed),
            _ => Err(Fault::Protocol),
        }
    }

    // No file tools are implemented or authorized in T02, even when the adapter advertises them.
    fn deny_tool(&mut self, b: &Value) -> Result<Effect, Fault> {
        let call = b["toolCallId"].as_str().unwrap();
        if !AccessMode::Read
            .tools()
            .contains(&b["name"].as_str().unwrap())
        {
            return Err(Fault::ToolsetMismatch);
        }
        if let Some(previous) = self.denied.get(call) {
            return if b == previous {
                Ok(Effect::Ignore)
            } else {
                Err(Fault::Protocol)
            };
        }
        self.denied.insert(call.into(), b.clone());
        let code = if self.stopping { "CANCELLED" } else { "DENIED" };
        Ok(Effect::Reply(self.frame("tool.result", json!({
            "toolCallId":call, "name":b["name"], "ok":false, "error":{"code":code,"message":"工具未执行"}
        }))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(epoch: &str) -> Value {
        json!({"v":1,"from":"pi","epoch":epoch,"seq":1,"sessionId":"s","kind":"session.ready",
            "body":{"sdkVersion":"1.10.0","provider":"mock","model":"fixture-v1",
            "activeTools":["workspace_read","workspace_list"],"historyTruncated":false,"piSessionId":"pi"}})
    }

    #[test]
    fn a08_reject_duplicate_excess_or_misbound_history_before_ready() {
        for case in [
            "duplicate",
            "excess",
            "mismatch",
            "truncation",
            "new",
            "missing",
        ] {
            let mut bridge = Bridge::new("s", crate::provider::MOCK).unwrap();
            bridge.resume = case != "new";
            bridge.expected_pi = Some("pi".into());
            let retired = HashSet::new();
            let count = match case {
                "missing" => 0,
                "duplicate" => 2,
                "excess" => 101,
                _ => 1,
            };
            let mut rejected = false;
            for seq in 1..=count {
                let message = if case == "duplicate" { 1 } else { seq };
                let frame = json!({"v":1,"epoch":bridge.epoch,"seq":seq,"from":"pi","sessionId":"s","kind":"history.item",
                    "body":{"messageId":format!("m{message}"),"role":"user","text":"test"}});
                if matches!(
                    bridge.accept(serde_json::to_vec(&frame).unwrap(), &retired),
                    Err(Fault::Protocol)
                ) {
                    rejected = true;
                    break;
                }
            }
            if matches!(case, "new" | "duplicate" | "excess") {
                assert!(rejected, "{case}");
            } else {
                assert!(!rejected, "{case}");
                let mut data = ready(&bridge.epoch);
                data["seq"] = json!(count + 1);
                if case == "mismatch" {
                    data["body"]["piSessionId"] = json!("other");
                }
                if case == "truncation" {
                    data["body"]["historyTruncated"] = json!(true);
                }
                assert!(
                    matches!(
                        bridge.accept(serde_json::to_vec(&data).unwrap(), &retired),
                        Err(Fault::Protocol)
                    ),
                    "{case}"
                );
            }
            assert_eq!(bridge.start("r", "blocked".into()), Err(Fault::Busy));
        }
    }

    #[test]
    fn retired_epoch_cannot_advance_a_replacement_or_authorize_a_run() {
        let mut bridge = Bridge::new("s", crate::provider::MOCK).unwrap();
        let retired = HashSet::from([String::from("retired")]);
        let old = serde_json::to_vec(&ready("retired")).unwrap();
        assert!(matches!(bridge.accept(old, &retired), Ok(Effect::Ignore)));
        assert_eq!(bridge.start("r", "not ready".into()), Err(Fault::Busy));
        let mut reply = ready(&bridge.epoch);
        let bytes = serde_json::to_vec(&reply).unwrap();
        assert!(matches!(
            bridge.accept(bytes.clone(), &retired),
            Ok(Effect::Ready)
        ));
        assert!(matches!(bridge.accept(bytes, &retired), Ok(Effect::Ignore)));
        reply["body"]["piSessionId"] = json!("changed");
        assert!(matches!(
            bridge.accept(serde_json::to_vec(&reply).unwrap(), &retired),
            Err(Fault::Protocol)
        ));
    }

    #[test]
    fn unknown_epoch_and_early_success_do_not_complete_a_run() {
        let mut bridge = Bridge::new("s", crate::provider::MOCK).unwrap();
        let retired = HashSet::new();
        let foreign = serde_json::to_vec(&ready("foreign")).unwrap();
        assert!(matches!(
            bridge.accept(foreign, &retired),
            Err(Fault::Protocol)
        ));
        let current = serde_json::to_vec(&ready(&bridge.epoch)).unwrap();
        bridge.accept(current, &retired).unwrap();
        bridge.start("r", "go".into()).unwrap();
        let early = json!({"v":1,"from":"pi","epoch":bridge.epoch,"seq":2,"sessionId":"s","runId":"r",
            "kind":"run.settled","body":{"outcome":"completed"}});
        assert!(matches!(
            bridge.accept(serde_json::to_vec(&early).unwrap(), &retired),
            Err(Fault::Protocol)
        ));
    }
}
