use super::{
    Fault, INVALID, PendingReferences, PendingReview, ResultOf, STORE, Specify, artifacts, context,
    references, store,
};
use crate::projects::workflow_skills::{self, Role};
use reylo::sqlx::{self, SqliteConnection};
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
async fn claim(db: &mut SqliteConnection) -> ResultOf<Option<Job>> {
    let row: Option<(String, String, u32)> = sqlx::query_as(
        "UPDATE specify_turns SET state='running'
         WHERE seq=(SELECT seq FROM specify_turns WHERE state='queued' ORDER BY seq LIMIT 1)
         AND state='queued' RETURNING mission_id,turn_id,revision_at_submit",
    )
    .fetch_optional(&mut *db)
    .await?;
    let Some((mission, id, revision)) = row else {
        return Ok(None);
    };
    let turn = store::turn_sqlx(db, &mission, &id).await?;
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
                    E::Unavailable | E::StartupBusy => "harness_unavailable",
                    E::IndexUnavailable => "index_unavailable",
                    E::AuthRequired => "harness_auth_required",
                    E::UnsupportedConfiguration => "unsupported_configuration",
                    E::PolicyUnsupported => "policy_unsupported",
                    E::Timeout => "harness_timeout",
                    E::ReplyTooLarge => "reply_too_large",
                    E::Protocol | E::ProviderFailed | E::SubscriptionInactive | E::Cancelled => {
                        "harness_failed"
                    }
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
            if let Some(job) = self
                .write_sqlx(|db| Box::pin(claim(db)))
                .await
                .map_err(|e| e.code())?
            {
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
        self.read_sqlx(async |db| {
            Ok(
                sqlx::query_scalar("SELECT cancel_requested FROM specify_turns WHERE turn_id=?")
                    .bind(id)
                    .fetch_one(db)
                    .await?,
            )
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
        // Re-evaluate the one-way Build gate even for a recovered queue.
        let specify = self
            .read_sqlx(
                async |db| match store::channel_sqlx(db, &m2.mission_id).await? {
                    store::Channel::Specify(_) => {
                        let (revision, refs) = if n == 0 {
                            (None, Vec::new())
                        } else {
                            (
                                Some(store::revision_sqlx(db, &m2.mission_id, n).await?),
                                references::load_sqlx(db, &m2.mission_id, n).await?,
                            )
                        };
                        let instructions =
                            context::instructions(&m2, revision.as_ref(), &refs, false, &skills)?;
                        let history = store::history_sqlx(db, &m2, &id).await?;
                        Ok(Some((history, MissionPhase::Specify, instructions, None)))
                    }
                    store::Channel::Delivery(_) => Ok(None),
                    store::Channel::Unbound => Err(STORE),
                },
            )
            .await?;
        let (history, phase, instructions, intervention) = if let Some(preparation) = specify {
            preparation
        } else {
            // A Build cannot return to Specify. Re-read the delivery phase with its
            // graph and adjustment grant in the transaction used by those ports.
            self.read_sqlx(async move |db| {
                let store::Channel::Delivery(delivery) =
                    store::channel_sqlx(db, &m2.mission_id).await?
                else {
                    return Err(STORE);
                };
                let intervention = match adjusted {
                    Some(install)
                        if matches!(
                            delivery.phase,
                            MissionPhase::Build | MissionPhase::Verify | MissionPhase::InReview
                        ) =>
                    {
                        install(db, &m2, &turn).await?
                    }
                    _ => None,
                };
                let mut instructions = store::delivery_context_sqlx(
                    db,
                    &m2,
                    &delivery,
                    &ports,
                    intervention.is_some(),
                )
                .await?;
                instructions.push_str(&skills);
                let history = store::history_sqlx(db, &m2, &id).await?;
                Ok((history, delivery.phase, instructions, intervention))
            })
            .await?
        };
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
            self.write_sqlx(move |db| {
                Box::pin(async move {
                    sqlx::query(
                        "UPDATE specify_turns SET reply=? WHERE turn_id=? AND state='running'",
                    )
                    .bind(message)
                    .bind(id)
                    .execute(db)
                    .await?;
                    Ok(())
                })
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
            .write_sqlx(move |db| Box::pin(async move {
                let user: bool = sqlx::query_scalar(
                    "SELECT cancel_requested FROM specify_turns WHERE turn_id=? AND mission_id=?",
                ).bind(&id).bind(&mission).fetch_one(&mut *db).await?;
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
                        store::publish_references(db, &mission, &id, &selection, candidate).await?
                    }
                    _ => match structured_draft {
                        Some(mut content)
                            if state == "completed"
                                && store::editable_sqlx(db, &mission).await.is_ok_and(|n| n == expected) =>
                        {
                            if expected != 0 && content.verification_check.is_none() {
                                content.verification_check =
                                    store::revision_sqlx(db, &mission, expected).await?
                                        .content
                                        .verification_check;
                            }
                            Some(save_leader_markdown(db, &mission, expected, &content, &id).await?)
                        }
                        _ => None,
                    },
                };
                if sqlx::query(
                    "UPDATE specify_turns SET state=?,error=?,dispatch_evidence=?
                     WHERE turn_id=? AND state='running'",
                ).bind(state).bind(err).bind(evidence).bind(&id).execute(&mut *db).await?.rows_affected() != 1
                {
                    return Err(STORE);
                }
                if state == "completed" {
                    // Any older physical checkpoint is now behind the completed
                    // exchange boundary, even after switching back to its model.
                    // Keep its metadata and every turn/receipt, not N full copies
                    // of an ever-growing provider transcript.
                    sqlx::query("UPDATE leader_session_turns SET checkpoint=NULL WHERE checkpoint IS NOT NULL
                        AND turn_id IN (SELECT t.turn_id FROM specify_turns t WHERE t.mission_id=?1
                        AND t.seq<(SELECT seq FROM specify_turns WHERE turn_id=?2))")
                        .bind(&mission).bind(&id).execute(&mut *db).await?;
                }
                if let Some(finish) = finish_unified {
                    let matched = if launch.get().is_some() {
                        let (_, accepted) = super::unified::accepted_sqlx(db, &id).await?;
                        accepted == Some(super::unified::stamp_sqlx(db, &mission).await?)
                    } else {
                        true
                    };
                    finish(db, &id, state == "completed" && matched, launch.get()).await?;
                }
                crate::db::activity::finish_sqlx(db, crate::db::activity::Scope::Specify, &id).await?;
                if state == "completed"
                    && let Some(revision) = review
                {
                    // A simultaneous save or Build wins. Never retarget a stale
                    // request or run the automatic draft pass over its revision.
                    sqlx::query(
                        "INSERT INTO toolkit_build_requests(mission_id,revision,turn_id)
                         SELECT t.mission_id,g.spec_revision,t.turn_id FROM specify_turns t
                         JOIN mission_delivery_gate g USING(mission_id)
                         WHERE t.turn_id=?1 AND t.mission_id=?2 AND t.state='completed'
                         AND t.cancel_requested=0 AND t.revision_at_submit=?3
                         AND g.spec_revision=?3 AND g.build_id IS NULL
                         ON CONFLICT(mission_id,revision) DO NOTHING",
                    ).bind(&id).bind(&mission).bind(revision).execute(db).await?;
                }
                Ok((state == "completed", saved))
            }))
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
            .read_sqlx(async move |db| {
                store::check_expected_sqlx(db, &mission, n).await?;
                let (current, refs) = if n == 0 {
                    (None, Vec::new())
                } else {
                    (
                        Some(store::revision_sqlx(db, &mission, n).await?),
                        references::load_sqlx(db, &mission, n).await?,
                    )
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
        let r = self
            .write_sqlx(move |db| {
                Box::pin(
                    async move { save_leader_markdown(db, &m.mission_id, n, &content, &id).await },
                )
            })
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
                            if self.write_sqlx(move |db| Box::pin(async move {
                                let change = sqlx::query(
                                    "UPDATE specify_turns SET reply=reply || ? WHERE turn_id=? AND state='running'",
                                )
                                .bind(s)
                                .bind(id)
                                .execute(db)
                                .await?;
                                if change.rows_affected() != 1 {return Err(STORE);}
                                Ok(())
                            })).await.is_err(){write_failed=true;kill.send_replace(true);}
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

async fn save_leader_markdown(
    db: &mut SqliteConnection,
    mission: &str,
    previous: u32,
    content: &SpecificationContent,
    turn: &str,
) -> ResultOf<sakti_protocol::SpecificationRevision> {
    let saved = store::append_revision(db, mission, previous, content, Some(turn)).await?;
    if previous != 0 {
        references::inherit_sqlx(db, mission, previous, saved.revision).await?;
    }
    Ok(saved)
}
