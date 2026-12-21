use crate::{
    deadline::DeadlineState,
    ipc::*,
    state::{State, problem},
};
use rquickjs::{
    AsyncContext, AsyncRuntime, Ctx, Error, Function, Object, Promise, Value, context::EvalOptions,
    qjs,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::{Receiver, RecvTimeoutError, Sender},
    },
};
use tokio::sync::{OwnedSemaphorePermit, mpsc};

pub(crate) enum Reply {
    Result(u64, Vec<u8>, OwnedSemaphorePermit),
    Wake(Arc<AtomicBool>),
}

pub(crate) fn wake(tx: &Sender<Reply>, pending: &Arc<AtomicBool>) {
    if !pending.swap(true, SeqCst) {
        let _ = tx.send(Reply::Wake(pending.clone()));
    }
}

type Shared = Rc<RefCell<State>>;
type End = (FinishStatus, Option<ScriptErrorInfo>);

pub(crate) async fn run_eval(
    code: String,
    catalog: CatalogMeta,
    snapshot: BTreeMap<String, serde_json::Value>,
    limits: RuntimeLimits,
    clock: Arc<DeadlineState>,
    replies: Receiver<Reply>,
    output: mpsc::Sender<HelperToHost>,
) -> Result<ExecutionResult, String> {
    let heap = limits.memory_limit_bytes;
    let stack = limits.stack_limit_bytes;
    let state = Rc::new(RefCell::new(State::new(
        limits,
        snapshot,
        clock.clone(),
        output,
    )?));
    let rt = AsyncRuntime::new().map_err(|e| e.to_string())?;
    rt.set_memory_limit(heap).await;
    rt.set_max_stack_size(stack).await;
    let local_stop = state.borrow().exit_or_limit.clone();
    let interrupt = clock.clone();
    rt.set_interrupt_handler(Some(Box::new(move || {
        local_stop.get() || interrupt.stopped()
    })))
    .await;
    let (status, error) = match AsyncContext::full(&rt).await {
        Err(_) => (
            FinishStatus::Failed,
            Some(problem("memory_limit", "Cannot allocate JS context")),
        ),
        Ok(context) => {
            context
                .with(|ctx| drive(&ctx, &code, &catalog, &state, &clock, &replies))
                .await
        }
    };
    Ok(state.borrow_mut().finish(status, error))
}

fn drive<'js>(
    ctx: &Ctx<'js>,
    code: &str,
    catalog: &CatalogMeta,
    state: &Shared,
    clock: &DeadlineState,
    replies: &Receiver<Reply>,
) -> End {
    let mut phase = "runtime_error";
    let result: rquickjs::Result<End> = (|| {
        let bridge = install(ctx, catalog, state)?;
        let settle: Function = bridge.get("settle")?;
        let returned: Function = bridge.get("returned")?;
        let mut opts = EvalOptions::default();
        opts.filename = Some("sakti-script.js".into());
        phase = "syntax_error";
        let root: Promise = ctx.eval_with_options(
            format!("(async function __sakti_main() {{\n{code}\n}})()"),
            opts,
        )?;
        phase = "runtime_error";
        // No Rust futures are registered with rquickjs. All possible work is
        // either a native QuickJS job or a correlated Host reply.
        loop {
            if clock.stopped() || state.borrow().exit_or_limit.get() {
                return Ok((FinishStatus::Failed, None)); // finish() gives the authoritative cause.
            }
            if let Some(result) = root.result::<Value>() {
                state.borrow_mut().closed = true;
                let value = result?;
                returned.call::<_, ()>((value,))?;
                return Ok((FinishStatus::Completed, None));
            }
            // Do not starve a ready result behind an indefinitely replenished job queue.
            match replies.try_recv() {
                Ok(reply) => deliver(ctx, &settle, reply, state)?,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    clock.aborted.store(true, SeqCst);
                    continue;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            if one_job(ctx)? {
                continue;
            }
            if state.borrow().pending.is_empty() {
                return Ok((
                    FinishStatus::Stalled,
                    Some(problem(
                        "stalled",
                        "Script stalled: unresolved promise with no pending tool calls",
                    )),
                ));
            }
            clock.park();
            let next = match clock.wait_time() {
                Some(time) => replies.recv_timeout(time),
                None => replies.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            clock.unpark();
            match next {
                Ok(reply) => deliver(ctx, &settle, reply, state)?,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => clock.aborted.store(true, SeqCst),
            }
        }
    })();
    match result {
        Ok(end) => end,
        Err(err) => {
            state.borrow_mut().closed = true;
            // Don't visit arbitrary guest accessors after a fatal limit/exit.
            let info = if clock.stopped() || state.borrow().exit_or_limit.get() {
                None
            } else {
                Some(diagnostic(ctx, err, phase))
            };
            (FinishStatus::Failed, info)
        }
    }
}

fn one_job(ctx: &Ctx<'_>) -> rquickjs::Result<bool> {
    // 0.15 removed AsyncRuntime::execute_pending_job. Its safe drain_jobs()
    // drains the ENTIRE queue; checking the root between individual jobs is
    // essential. SAFETY: AsyncContext::with owns the runtime lock; there is
    // exactly one context. The out pointer is borrowed and never freed/stored.
    let mut owner = std::ptr::null_mut();
    let count =
        unsafe { qjs::JS_ExecutePendingJob(qjs::JS_GetRuntime(ctx.as_raw().as_ptr()), &mut owner) };
    match count {
        0 => Ok(false),
        n if n > 0 => Ok(true),
        _ => Err(Error::Exception), // diagnostic() consumes the sole context's exception.
    }
}

fn deliver<'js>(
    ctx: &Ctx<'js>,
    settle: &Function<'js>,
    reply: Reply,
    state: &Shared,
) -> rquickjs::Result<()> {
    match reply {
        Reply::Wake(flag) => flag.store(false, SeqCst),
        Reply::Result(id, body, _permit) => {
            let mut s = state.borrow_mut();
            s.pending.remove(&id);
            s.deadline.outstanding.fetch_sub(1, SeqCst);
            drop(s);
            let value = ctx.json_parse(body)?;
            settle.call::<_, ()>((id, value))?;
        }
    }
    Ok(())
}

fn install<'js>(
    ctx: &Ctx<'js>,
    catalog: &CatalogMeta,
    state: &Shared,
) -> rquickjs::Result<Object<'js>> {
    let native = Object::new(ctx.clone())?;
    // JS reflection cannot inspect a Proxy without possibly calling guest traps.
    // This private predicate only classifies a value; it cannot unwrap the proxy.
    native.set(
        "isProxy",
        Function::new(ctx.clone(), |value: Value<'js>| value.is_proxy())?,
    )?;
    let s = state.clone();
    native.set(
        "call",
        Function::new(
            ctx.clone(),
            move |kind: String, name: String, raw: String| match s
                .borrow_mut()
                .admit(&kind, name, &raw)
            {
                Ok(id) => format!("#{id}"),
                Err(message) => message,
            },
        )?,
    )?;
    let s = state.clone();
    native.set(
        "emit",
        Function::new(ctx.clone(), move |level: String, text: String| {
            s.borrow_mut().emit(&level, text)
        })?,
    )?;
    let s = state.clone();
    native.set(
        "get",
        Function::new(ctx.clone(), move |key: String| s.borrow().get(&key))?,
    )?;
    let s = state.clone();
    native.set(
        "put",
        Function::new(ctx.clone(), move |key: String, raw: Option<String>| {
            s.borrow_mut().put(key, raw)
        })?,
    )?;
    let s = state.clone();
    native.set(
        "close",
        Function::new(ctx.clone(), move || {
            !std::mem::replace(&mut s.borrow_mut().closed, true)
        })?,
    )?;
    let s = state.clone();
    native.set(
        "stop",
        Function::new(ctx.clone(), move || {
            let mut s = s.borrow_mut();
            s.exited = true;
            s.exit_or_limit.set(true);
        })?,
    )?;
    let factory: Function = ctx.eval(include_str!("prelude.js"))?;
    let names = ctx.json_parse(serde_json::to_vec(&catalog.tools).expect("string list"))?;
    factory.call((names, native))
}

fn diagnostic(ctx: &Ctx<'_>, err: Error, phase: &str) -> ScriptErrorInfo {
    if !matches!(err, Error::Exception) {
        return problem(phase, &err.to_string());
    }
    let thrown = ctx.catch();
    let Some(object) = thrown.as_object() else {
        let msg = thrown.as_string().and_then(|s| s.to_string().ok());
        return problem(
            phase,
            msg.as_deref().unwrap_or("Script threw a non-Error value"),
        );
    };
    let message = object
        .get::<_, String>("message")
        .unwrap_or_else(|_| "Script exception".into());
    let kind = if message == "out of memory" {
        "memory_limit"
    } else if object.get::<_, String>("code").ok().as_deref() == Some("call_limit") {
        "call_limit"
    } else {
        phase
    };
    let mut info = problem(kind, &message);
    let stack: String = object.get("stack").unwrap_or_default();
    for frame in stack.lines() {
        if let Some((_, pos)) = frame.rsplit_once("sakti-script.js:") {
            let mut coords = pos.split(|c: char| !c.is_ascii_digit());
            if let Some(line) = coords.next().and_then(|s| s.parse::<u32>().ok()) {
                info.line = Some(line.saturating_sub(1).max(1));
                info.column = coords.next().and_then(|s| s.parse().ok());
                break;
            }
        }
    }
    if info.line.is_none()
        && object.get::<_, String>("fileName").ok().as_deref() == Some("sakti-script.js")
    {
        info.line = object
            .get::<_, u32>("lineNumber")
            .ok()
            .map(|n| n.saturating_sub(1).max(1));
        info.column = object.get::<_, u32>("columnNumber").ok();
    }
    info
}
