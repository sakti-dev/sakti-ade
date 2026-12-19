use crate::{deadline::DeadlineState, ipc::*};
use serde_json::Value;
use std::{
    cell::Cell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, atomic::Ordering::SeqCst},
};
use tokio::sync::mpsc;

// Covers fixed JSON fields, punctuation and a bounded sanitized diagnostic.
// Meter wire-escaped strings separately from the UX byte/item budgets.
const BODY_BUDGET: usize = MAX_IPC_FRAME_BYTES - 32 * 1024;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Tool,
    Discovery,
}

pub(crate) struct State {
    pub deadline: Arc<DeadlineState>,
    pub exit_or_limit: Rc<Cell<bool>>,
    pub closed: bool,
    pub exited: bool,
    pub output_limit: bool,
    pub pending: BTreeMap<u64, Kind>,
    outgoing: mpsc::Sender<HelperToHost>,
    limits: RuntimeLimits,
    total: u64,
    items: Vec<String>,
    console: Vec<ConsoleEntry>,
    emitted_bytes: usize,
    output_wire: usize,
    store_wire: usize,
    store_size: usize,
    values: BTreeMap<String, String>,
    touched: BTreeMap<String, usize>,
}

impl State {
    pub fn new(
        limits: RuntimeLimits,
        snapshot: BTreeMap<String, Value>,
        deadline: Arc<DeadlineState>,
        outgoing: mpsc::Sender<HelperToHost>,
    ) -> Result<Self, String> {
        let mut values = BTreeMap::new();
        let mut store_size = 0;
        for (key, value) in snapshot {
            let raw = value.to_string();
            store_size += key.len() + raw.len();
            if key.is_empty()
                || raw.len() > limits.max_store_value_bytes
                || store_size > limits.max_store_total_bytes
            {
                return Err("invalid store snapshot for this execution".into());
            }
            values.insert(key, raw);
        }
        Ok(Self {
            deadline,
            exit_or_limit: Rc::default(),
            closed: false,
            exited: false,
            output_limit: false,
            pending: BTreeMap::new(),
            outgoing,
            limits,
            total: 0,
            items: Vec::new(),
            console: Vec::new(),
            emitted_bytes: 0,
            output_wire: 0,
            store_wire: 0,
            store_size,
            values,
            touched: BTreeMap::new(),
        })
    }

    pub fn admit(&mut self, kind: &str, name: String, raw: &str) -> Result<u64, String> {
        if self.closed || self.deadline.stopped() {
            return Err("Script already settled; new tool calls are closed".into());
        }
        if self.total >= self.limits.max_total_calls as u64 {
            return Err(format!(
                "Tool call limit exceeded (max {} calls per script)",
                self.limits.max_total_calls
            ));
        }
        if self.pending.len() >= self.limits.max_concurrent_calls {
            return Err(format!(
                "Concurrent tool call limit exceeded (max {} simultaneous calls)",
                self.limits.max_concurrent_calls
            ));
        }
        if raw.len() > MAX_IPC_FRAME_BYTES {
            return Err("Tool arguments exceed IPC frame limit".into());
        }
        let id = self.total + 1;
        let (kind, frame) = if kind == "discovery" {
            let args = serde_json::from_str(raw).map_err(|_| "Expected JSON array")?;
            (
                Kind::Discovery,
                HelperToHost::DiscoveryCall { call_id: id, args },
            )
        } else {
            let args = serde_json::from_str(raw).map_err(|_| "Expected JSON arguments")?;
            (
                Kind::Tool,
                HelperToHost::ToolCall {
                    call_id: id,
                    name,
                    args,
                },
            )
        };
        encode(&frame).map_err(|e| e.to_string())?;
        self.deadline.outstanding.fetch_add(1, SeqCst);
        let mut event = frame;
        // Sync VM / async pipe boundary. Never queue an unbounded stream of JSON.
        loop {
            match self.outgoing.try_send(event) {
                Ok(()) => break,
                Err(mpsc::error::TrySendError::Full(frame)) if !self.deadline.stopped() => {
                    event = frame;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(_) => {
                    self.deadline.outstanding.fetch_sub(1, SeqCst);
                    return Err("Host transport closed or execution stopped".into());
                }
            }
        }
        self.total = id;
        self.pending.insert(id, kind);
        Ok(id)
    }

    pub fn emit(&mut self, level: &str, text: String) -> bool {
        if self.output_limit || self.exited || (self.closed && level != "return") {
            return false;
        }
        let raw = self.emitted_bytes.saturating_add(text.len());
        // Reject oversized input before allocating a wire-escaped copy.
        if raw > self.limits.max_emitted_bytes
            || text.len() > BODY_BUDGET
            || self.items.len() + self.console.len() >= self.limits.max_emitted_items
        {
            return self.overflow();
        }
        let wire = self.output_wire + json_string_bytes(&text) + 32;
        if wire + self.store_wire > BODY_BUDGET {
            return self.overflow();
        }
        self.emitted_bytes = raw;
        self.output_wire = wire;
        if level.is_empty() || level == "return" {
            self.items.push(text);
        } else {
            self.console.push(ConsoleEntry {
                level: level.into(),
                text,
            });
        }
        true
    }

    fn overflow(&mut self) -> bool {
        self.output_limit = true;
        self.closed = true;
        self.exit_or_limit.set(true);
        false
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.values.get(key).cloned()
    }

    pub fn put(&mut self, key: String, value: Option<String>) -> Option<&'static str> {
        if self.closed || self.deadline.stopped() {
            return Some("Script already settled");
        }
        if key.is_empty() {
            return Some("Expected non-empty store key");
        }
        let old = self.values.get(&key).map_or(0, |v| key.len() + v.len());
        if value
            .as_ref()
            .is_some_and(|v| v.len() > self.limits.max_store_value_bytes)
        {
            return Some("Store value exceeds limit");
        }
        // Check serialized data now, not during commit. The Host also uses serde_json
        // (which bounds JSON depth and rejects values it can't represent).
        let canonical = match &value {
            Some(raw) => match serde_json::from_str::<Value>(raw) {
                Ok(v) => v.to_string().len(),
                Err(_) => return Some("Store value is not supported JSON"),
            },
            None => 0,
        };
        let size = self.store_size - old + value.as_ref().map_or(0, |v| key.len() + v.len());
        if size > self.limits.max_store_total_bytes {
            return Some("Store total exceeds limit");
        }
        let wire = json_string_bytes(&key) + canonical + 3;
        let total_wire = self.store_wire - self.touched.get(&key).copied().unwrap_or(0) + wire;
        if total_wire + self.output_wire > BODY_BUDGET {
            return Some("Store delta exceeds IPC frame budget");
        }
        self.store_size = size;
        self.store_wire = total_wire;
        self.touched.insert(key.clone(), wire);
        if let Some(raw) = value {
            self.values.insert(key, raw);
        } else {
            self.values.remove(&key);
        }
        None
    }

    pub fn finish(
        &mut self,
        mut status: FinishStatus,
        mut error: Option<ScriptErrorInfo>,
    ) -> ExecutionResult {
        self.closed = true;
        if self.deadline.aborted.load(SeqCst) {
            status = FinishStatus::Aborted;
            error = Some(problem(
                "aborted",
                self.deadline
                    .reason
                    .get()
                    .map_or("Host aborted execution", String::as_str),
            ));
        } else if self.deadline.timed_out() {
            status = FinishStatus::TimedOut;
            error = Some(problem("timeout", "Script exceeded its execution deadline"));
        } else if self.output_limit {
            status = FinishStatus::Failed;
            error = Some(problem("output_limit", "Output limit exceeded"));
        } else if self.exited {
            status = FinishStatus::Completed;
            error = None;
        }
        let mut store_writes = None;
        if status == FinishStatus::Completed && !self.touched.is_empty() {
            let mut delta = StoreDelta {
                set: BTreeMap::new(),
                delete: Vec::new(),
            };
            for (key, _) in std::mem::take(&mut self.touched) {
                if let Some(raw) = self.values.remove(&key) {
                    // Validated at mutation, unchanged ever since.
                    delta.set.insert(
                        key,
                        serde_json::from_str(&raw).expect("validated store value"),
                    );
                } else {
                    delta.delete.push(key);
                }
            }
            store_writes = Some(delta);
        }
        ExecutionResult {
            status,
            error,
            store_writes,
            items: std::mem::take(&mut self.items),
            console: std::mem::take(&mut self.console),
            duration_ms: self
                .deadline
                .epoch
                .elapsed()
                .as_millis()
                .min(u128::from(u64::MAX)) as u64,
        }
    }
}

fn json_string_bytes(s: &str) -> usize {
    2 + s
        .bytes()
        .map(|b| match b {
            b'"' | b'\\' | b'\x08' | b'\x0c' | b'\n' | b'\r' | b'\t' => 2,
            0..=31 => 6,
            _ => 1,
        })
        .sum::<usize>()
}

pub(crate) fn problem(code: &str, message: &str) -> ScriptErrorInfo {
    ScriptErrorInfo {
        code: code.into(),
        message: message
            .chars()
            .filter(|c| !c.is_control())
            .take(2048)
            .collect(),
        line: None,
        column: None,
    }
}
