use super::{
    Fault, INVALID, PendingReferences, PendingReview, ResultOf, STORE, Specify, artifacts, context,
    references, store,
};
use crate::projects::workflow_skills::{self, Role};
use rusqlite::{Connection, OptionalExtension, params};
use sakti_protocol::{Mission, MissionPhase, MissionTurn, SpecificationContent};
use sakti_runtime_contract::{
    DispatchState, RunErrorCode as E, RunEvent, RunPort, RunPurpose, RunRequest,
};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

struct Job {
    id: String,
    mission: String,
    turn: MissionTurn,
    revision: u32,
}
fn claim(c: &Connection) -> ResultOf<Option<Job>> {
    let row=c.query_row("SELECT mission_id,turn_id,revision_at_submit FROM specify_turns WHERE state='queued' ORDER BY seq LIMIT 1",[],
        |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,u32>(2)?))).optional()?;
    let Some((mission, id, revision)) = row else {
        return Ok(None);
    };
    c.execute(
        "UPDATE specify_turns SET state='running' WHERE turn_id=? AND state='queued'",
        [&id],
    )?;
    let turn = store::turn(c, &mission, &id)?;
    Ok(Some(Job {
        id,
        mission,
        turn,
        revision,
    }))
}
#[derive(Clone, Copy)]
enum End {
    Success,
    HostStop,
    Cancelled,
    Fail(E, DispatchState),
}
impl End {
    fn fields(self) -> (&'static str, Option<&'static str>, &'static str) {
        match self {
            Self::Success => ("completed", None, "dispatched"),
            Self::HostStop => ("interrupted", Some("host_interrupted"), "dispatched"),
            Self::Cancelled => ("cancelled", Some("user_cancelled"), "dispatched"),
            Self::Fail(code, d) => (
                "failed",
                Some(match code {
                    E::Unavailable => "harness_unavailable",
                    E::IndexUnavailable => "index_unavailable",
                    E::AuthRequired => "harness_auth_required",
                    E::UnsupportedConfiguration => "unsupported_configuration",
                    E::PolicyUnsupported => "policy_unsupported",
                    E::Timeout => "harness_timeout",
                    E::ReplyTooLarge => "reply_too_large",
                    E::Protocol | E::ProviderFailed | E::Cancelled => "harness_failed",
                }),
                if d == DispatchState::NotDispatched {
                    "not_dispatched"
                } else {
                    "dispatched"
                },
            ),
        }
    }
}
impl Specify {
    pub(crate) async fn run_pending(&self, mut stop: watch::Receiver<bool>) -> Result<(), String> {
        // The integrator runs one pump under its process lock. Multiple accidental invocations cannot dispatch twice.
        let _owner = self
            .0
            .driver
            .try_lock()
            .map_err(|_| "specify_driver_active")?;
        loop {
            if *stop.borrow() {
                return Ok(());
            }
            if let Some(job) = self.write(claim).await.map_err(|e| e.code())? {
                self.execute(job, stop.clone())
                    .await
                    .map_err(|e| e.code())?;
                continue;
            }
            tokio::select! {
                change=stop.changed()=>{if change.is_err() || *stop.borrow(){return Ok(());}},
                ()=self.0.wake.notified()=>{},
                ()=tokio::time::sleep(Duration::from_secs(1))=>{},
            }
        }
    }

    async fn cancelled(&self, id: &str) -> ResultOf<bool> {
        let id = id.to_owned();
        self.read(move |c| {
            Ok(c.query_row(
                "SELECT cancel_requested FROM specify_turns WHERE turn_id=?",
                [id],
                |r| r.get(0),
            )?)
        })
        .await
    }

    async fn prepare(
        &self,
        job: &Job,
        m: Mission,
        skills: &str,
    ) -> ResultOf<(Mission, RunRequest, Option<RunPort>)> {
        let mut m = m;
        let m2 = m.clone();
        let id = job.id.clone();
        let n = job.revision;
        let ports = self.0.ports.clone();
        let adjusted = self.0.adjustments.get().cloned();
        let turn = job.turn.clone();
        let skills = skills.to_owned();
        let (history, phase, instructions, intervention) = self
            .read(move |c| {
                // Re-evaluate the one-way Build gate even for a recovered queue.
                // A previously accepted message can still finish after Verify,
                // but a pinned Build can never regain the draft grant.
                let (phase, instructions, intervention) = match store::channel(c, &m2.mission_id)? {
                    store::Channel::Specify(_) => {
                        let rev = (n != 0)
                            .then(|| store::revision(c, &m2.mission_id, n))
                            .transpose()?;
                        let refs = if n == 0 {
                            Vec::new()
                        } else {
                            references::load(c, &m2.mission_id, n)?
                        };
                        (
                            MissionPhase::Specify,
                            context::instructions(&m2, rev.as_ref(), &refs, false, &skills)?,
                            None,
                        )
                    }
                    store::Channel::Delivery(d) => {
                        let intervention = match adjusted {
                            Some(install)
                                if matches!(
                                    d.phase,
                                    MissionPhase::Build
                                        | MissionPhase::Verify
                                        | MissionPhase::InReview
                                ) =>
                            {
                                install(c, &m2, &turn)?
                            }
                            _ => None,
                        };
                        let mut instructions =
                            store::delivery_context(c, &m2, &d, &ports, intervention.is_some())?;
                        instructions.push_str(&skills);
                        (d.phase, instructions, intervention)
                    }
                    store::Channel::Unbound => return Err(STORE),
                };
                Ok((
                    store::history(c, &m2, &id)?,
                    phase,
                    instructions,
                    intervention,
                ))
            })
            .await?;
        m.phase = phase;
        let root = self.0.root.clone();
        let cwd = tokio::task::spawn_blocking(move || artifacts::runtime_dir(&root))
            .await
            .map_err(|_| STORE)??;
        let req = RunRequest {
            attempt_id: job.id.clone(),
            selection: job.turn.selection.clone(),
            data_dir: self.0.root.clone(),
            cwd,
            purpose: RunPurpose::Specify,
            instructions,
            history,
            prompt: job.turn.user_text.clone(),
        };
        Ok((m, req, intervention))
    }

    async fn execute(&self, job: Job, stop: watch::Receiver<bool>) -> ResultOf<()> {
        let mission = self.mission(&job.mission).await;
        let skills = match &mission {
            Ok(mission) if mission.phase == MissionPhase::Specify => {
                workflow_skills::load(
                    &self.0.root,
                    mission
                        .projects
                        .iter()
                        .map(|p| p.project_id.clone())
                        .collect(),
                    Role::Specify,
                )
                .await
            }
            _ => Ok(String::new()),
        };
        let mut draft = None;
        let mut review = None;
        let mut structured_draft = None;
        let mut proposed = None;
        let launch = std::sync::Arc::new(std::sync::OnceLock::new());
        let stopped = *stop.borrow();
        let result = if stopped {
            End::HostStop
        } else if self.cancelled(&job.id).await? {
            End::Cancelled
        } else if let Err(message) = &skills {
            let id = job.id.clone();
            let message = message.clone();
            self.write(move |c| {
                c.execute(
                    "UPDATE specify_turns SET reply=? WHERE turn_id=? AND state='running'",
                    params![message, id],
                )?;
                Ok(())
            })
            .await?;
            End::Fail(E::UnsupportedConfiguration, DispatchState::NotDispatched)
        } else if let Ok(mission) = mission
            && let Ok((mission, mut req, intervention)) = self
                .prepare(&job, mission, skills.as_deref().unwrap_or_default())
                .await
        {
            // Revision zero has no delivery gate yet. It can propose files,
            // but never request Build approval.
            let selections = PendingReferences::default();
            let (run, pending, specification) = if let Some(unified) = self.0.unified.get() {
                let review = PendingReview::default();
                let draft = super::PendingDraft::default();
                let bound = unified(super::UnifiedTurn {
                    mission: mission.clone(),
                    turn: job.turn.clone(),
                    request: req.clone(),
                    revision: job.revision,
                    launch: launch.clone(),
                    references: selections.clone(),
                    validate: references::validator(&mission),
                    draft: draft.clone(),
                    review: review.clone(),
                })
                .await;
                let run = bound.unwrap_or_else(|reason| {
                    tracing::warn!(event = "leader_codemode_bind_failed", turn_id = %job.id, %reason);
                    std::sync::Arc::new(|_, _, _| {
                        Box::pin(async {
                            Err(sakti_runtime_contract::RunFailure {
                                code: E::PolicyUnsupported,
                                dispatch: DispatchState::NotDispatched,
                            })
                        })
                    })
                });
                (run, review, draft)
            } else {
                match self.0.tools.get() {
                    Some(tools) if mission.phase == MissionPhase::Specify => {
                        req.instructions.push_str(
                        "\nA Host-offered review request can include propose_mission_references: \
                         stage one complete replacement list for human review. This never approves. \
                         Without the tool, discuss the draft normally.",
                    );
                        tools(
                            &mission,
                            &req,
                            job.revision,
                            selections.clone(),
                            references::validator(&mission),
                        )
                    }
                    _ => (
                        intervention.unwrap_or_else(|| self.0.ports.run.clone()),
                        PendingReview::default(),
                        super::PendingDraft::default(),
                    ),
                }
            };
            let (outcome, reply) = self
                .invoke(&job.id, req.clone(), stop.clone(), Some(run))
                .await?;
            // Only the typed, Host-bound intervention tool can affect delivery.
            // A structured-looking chat reply is still transcript text, never a draft.
            if matches!(outcome, End::Success) && mission.phase == MissionPhase::Specify {
                review = pending.get().copied();
                if let Some(proposal) = selections.get() {
                    // The peer has exited successfully. No checkout read was
                    // authorized by the acknowledgement alone.
                    let stopped = *stop.borrow();
                    proposed = Some(match proposal {
                        Some(args) if !stopped => tokio::time::timeout(
                            Duration::from_secs(30),
                            references::capture_leader(
                                self,
                                mission,
                                &job.turn,
                                job.revision,
                                args,
                            ),
                        )
                        .await
                        .unwrap_or(Err(STORE)),
                        _ => Err(INVALID),
                    });
                } else if review.is_none() {
                    if let Some(mut content) = specification.get().cloned() {
                        context::validate_content(&mut content)?;
                        context::scope(&content, &mission)?;
                        structured_draft = Some(content);
                    } else if cfg!(test) && self.0.tools.get().is_none() {
                        draft = Some((mission, req, reply));
                    }
                }
            }
            outcome
        } else {
            End::Fail(E::Protocol, DispatchState::NotDispatched)
        };
        let id = job.id.clone();
        let mission = job.mission.clone();
        let stopping = stop.clone();
        let selection = job.turn.selection.clone();
        let expected = job.revision;
        let finish_unified = self.0.finish_unified.get().copied();
        let (completed, saved) = self
            .write(move |c| {
                let user: bool = c.query_row(
                    "SELECT cancel_requested FROM specify_turns WHERE turn_id=? AND mission_id=?",
                    params![id, mission],
                    |r| r.get(0),
                )?;
                let (state, err, evidence) = if user {
                    End::Cancelled
                } else if *stopping.borrow() {
                    End::HostStop
                } else {
                    result
                }
                .fields();
                let saved = match proposed {
                    Some(candidate) if state == "completed" && review.is_none() => {
                        store::publish_references(c, &mission, &id, &selection, candidate)?
                    }
                    _ => match structured_draft {
                        Some(mut content)
                            if state == "completed"
                                && store::editable(c, &mission).is_ok_and(|n| n == expected) =>
                        {
                            if expected != 0 && content.verification_check.is_none() {
                                content.verification_check =
                                    store::revision(c, &mission, expected)?
                                        .content
                                        .verification_check;
                            }
                            Some(store::save(c, &mission, expected, &content, None, Some(&id))?.1)
                        }
                        _ => None,
                    },
                };
                if c.execute(
                    "UPDATE specify_turns SET state=?,error=?,dispatch_evidence=?
                     WHERE turn_id=? AND state='running'",
                    params![state, err, evidence, id],
                )? != 1
                {
                    return Err(STORE);
                }
                if state == "completed" {
                    // Any older physical checkpoint is now behind the completed
                    // exchange boundary, even after switching back to its model.
                    // Keep its metadata and every turn/receipt, not N full copies
                    // of an ever-growing provider transcript.
                    c.execute("UPDATE leader_session_turns SET checkpoint=NULL WHERE checkpoint IS NOT NULL
                        AND turn_id IN (SELECT t.turn_id FROM specify_turns t WHERE t.mission_id=?1
                        AND t.seq<(SELECT seq FROM specify_turns WHERE turn_id=?2))",params![mission,id])?;
                }
                if let Some(finish) = finish_unified {
                    let matched = if launch.get().is_some() {
                        let (_, accepted) = super::unified::accepted(c, &id)?;
                        accepted == Some(super::unified::stamp(c, &mission)?)
                    } else {
                        true
                    };
                    finish(c, &id, state == "completed" && matched, launch.get())?;
                }
                crate::db::activity::finish(c, crate::db::activity::Scope::Specify, &id)?;
                if state == "completed"
                    && let Some(revision) = review
                {
                    // A simultaneous save or Build wins. Never retarget a stale
                    // request or run the automatic draft pass over its revision.
                    c.execute(
                        "INSERT INTO toolkit_build_requests(mission_id,revision,turn_id)
                         SELECT t.mission_id,g.spec_revision,t.turn_id FROM specify_turns t
                         JOIN mission_delivery_gate g USING(mission_id)
                         WHERE t.turn_id=?1 AND t.mission_id=?2 AND t.state='completed'
                         AND t.cancel_requested=0 AND t.revision_at_submit=?3
                         AND g.spec_revision=?3 AND g.build_id IS NULL
                         ON CONFLICT(mission_id,revision) DO NOTHING",
                        params![id, mission, revision],
                    )?;
                }
                Ok((state == "completed", saved))
            })
            .await?;
        if let Some(revision) = saved {
            self.materialize(revision).await;
        }
        let stopped = *stop.borrow();
        if completed
            && let Some((mission, req, reply)) = draft
            && !stopped
            && let Err(e) = self.draft(&job, mission, req, &reply, stop).await
        {
            // A stale or malformed draft must never roll back the completed natural-language reply.
            tracing::info!(reason = e.code(), "Specify candidate not saved");
        }
        Ok(())
    }

    async fn draft(
        &self,
        job: &Job,
        m: Mission,
        mut req: RunRequest,
        reply: &str,
        stop: watch::Receiver<bool>,
    ) -> ResultOf<()> {
        let mission = job.mission.clone();
        let n = job.revision;
        let draft_mission = m.clone();
        let skills = workflow_skills::load(
            &self.0.root,
            m.projects.iter().map(|p| p.project_id.clone()).collect(),
            Role::Specify,
        )
        .await;
        req.instructions = self
            .read(move |c| {
                let cur = store::editable(c, &mission)?;
                if cur != n {
                    return Err(Fault::Stale(Box::new(store::specification(c, &mission)?)));
                }
                let current = (n != 0)
                    .then(|| store::revision(c, &mission, n))
                    .transpose()?;
                let refs = if n == 0 {
                    Vec::new()
                } else {
                    references::load(c, &mission, n)?
                };
                let skills = skills.map_err(|_| Fault::Code("draft_failed"))?;
                context::instructions(&draft_mission, current.as_ref(), &refs, true, &skills)
            })
            .await?;
        req.purpose = RunPurpose::SpecificationDraft;
        req.attempt_id = uuid::Uuid::new_v4().to_string();
        // Keep the already completed exchange whole. No clipping JSON or splitting UTF-8.
        let exchange = sakti_runtime_contract::ContextExchange {
            user: req.prompt,
            assistant: reply.to_owned(),
        };
        req.history.push(exchange);
        let mut size: usize = req
            .history
            .iter()
            .map(|e| e.user.len() + e.assistant.len())
            .sum();
        let mut drop_count = 0;
        for e in &req.history {
            if size <= 65536 {
                break;
            }
            size -= e.user.len() + e.assistant.len();
            drop_count += 1;
        }
        req.history.drain(..drop_count);
        req.prompt =
            "Produce the updated SpecificationContent object, or null if no draft is warranted."
                .into();
        let (end, output) = self.invoke(&job.id, req, stop, None).await?;
        if !matches!(end, End::Success) {
            return Err(Fault::Code("draft_failed"));
        }
        let val: serde_json::Value =
            serde_json::from_str(&output).map_err(|_| Fault::Code("invalid_candidate"))?;
        if val.is_null() {
            return Ok(());
        }
        let mut content: SpecificationContent =
            serde_json::from_str(&output).map_err(|_| Fault::Code("invalid_candidate"))?;
        if serde_json::to_value(&content)? != val {
            return Err(Fault::Code("invalid_candidate"));
        }
        context::validate_content(&mut content)?;
        context::scope(&content, &m)?;
        let id = job.id.clone();
        let (_, r) = self
            .write(move |c| store::save(c, &m.mission_id, n, &content, None, Some(&id)))
            .await?;
        self.materialize(r).await;
        Ok(())
    }

    async fn invoke(
        &self,
        id: &str,
        req: RunRequest,
        mut host: watch::Receiver<bool>,
        interactive: Option<RunPort>,
    ) -> ResultOf<(End, String)> {
        if *host.borrow() {
            return Ok((End::HostStop, String::new()));
        }
        let (tx, mut rx) = mpsc::channel(8);
        let (kill, signal) = watch::channel(false);
        let persist = interactive.is_some();
        let port = interactive.as_ref().unwrap_or(&self.0.ports.run);
        let mut run = port(req, tx, signal);
        let mut result = None;
        let mut open = true;
        let mut override_end = None;
        let mut write_failed = false;
        let mut output = String::new();
        let mut poll = tokio::time::interval(Duration::from_millis(50));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        while result.is_none() || open {
            tokio::select! {
                end=&mut run,if result.is_none()=>{
                    result=Some(end);
                    // The port must already have reaped and released every sender. Drain queued events before committing.
                    rx.close();
                },
                event=rx.recv(),if open=>match event{
                    None=>open=false,
                    Some(RunEvent::TextDelta(s))=>{
                        if s.is_empty() || write_failed || matches!(override_end,Some(End::Fail(E::ReplyTooLarge,_))){continue;}
                        if output.len().saturating_add(s.len())>32768 {
                            override_end=Some(End::Fail(E::ReplyTooLarge,DispatchState::Dispatched));kill.send_replace(true);continue;
                        }
                        output.push_str(&s);
                        if persist {
                            let id=id.to_owned();
                            if self.write(move|c|{
                                if c.execute("UPDATE specify_turns SET reply=reply || ? WHERE turn_id=? AND state='running'",params![s,id])?!=1{return Err(STORE);}
                                Ok(())
                            }).await.is_err(){write_failed=true;kill.send_replace(true);}
                        }
                    }
                },
                changed=host.changed(),if override_end.is_none()=>{
                    if changed.is_err() || *host.borrow(){override_end=Some(End::HostStop);kill.send_replace(true);}
                },
                _=poll.tick(),if persist && override_end.is_none() && !write_failed=>{
                    match self.cancelled(id).await {
                        Ok(true)=>{override_end=Some(End::Cancelled);kill.send_replace(true);},
                        Ok(false)=>{},
                        Err(_)=>{write_failed=true;kill.send_replace(true);},
                    }
                }
            }
        }
        if write_failed {
            return Err(STORE);
        }
        let end = override_end.unwrap_or(match result.ok_or(STORE)? {
            Ok(_) => End::Success,
            // Global adapter shutdown and the Host signal race. Either
            // ordering must leave an interrupted (not provider-failed) turn.
            Err(e) if e.code == E::Cancelled && *host.borrow() => End::HostStop,
            Err(e) => End::Fail(e.code, e.dispatch),
        });
        Ok((end, output))
    }
}
