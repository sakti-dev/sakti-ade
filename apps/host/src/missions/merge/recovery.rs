//! A claim never outlives its approval. Reconciliation can prove and record an old
//! effect, but only a new user operation can advance to the next Project.
use super::{
    Acceptance, DB, Job, RepairOutcome, RepairRequest, Res, Service, Stop, checkpoint,
    git::{self, Candidate, Observed},
    stopping,
    store::{self, End, Intent, Receipts},
};

impl Service {
    async fn end(&self, job: &Job, end: End) -> Res<()> {
        self.checked(job, move |db, j| {
            Box::pin(async move { store::finish(db, j, end).await })
        })
        .await
    }

    async fn fail(&self, job: &Job, index: usize, code: &'static str, end: End) -> Res<()> {
        self.checked(job, move |db, j| {
            Box::pin(async move { store::failure(db, j, index, code, None, end).await })
        })
        .await?;
        tracing::warn!(event = "merge_project_blocked", operation_id = %job.id,
            project_id = %job.scope.members[index].project, code);
        Ok(())
    }

    async fn problem(&self, job: &Job, index: usize, code: &'static str) -> Res<()> {
        let end = if matches!(code, git::MOVED | "candidate_unreviewed") {
            End::Stale(code.into())
        } else {
            End::Attention(code.into())
        };
        self.fail(job, index, code, end).await
    }

    /// Validate all surviving pins, including receipts from earlier reviews. Prefer
    /// reporting a stale review over a fixable checkout obstruction on another Project.
    async fn preflight(&self, job: &Job, stop: &Stop) -> Res<Option<(Receipts, Vec<bool>)>> {
        let results = self
            .checked(job, |db, j| Box::pin(store::receipts_sqlx(db, &j.scope)))
            .await?;
        let mut checkouts = Vec::new();
        let mut problem = None;
        let input = &job.scope.input;
        for (index, (m, p)) in job.scope.members.iter().zip(&input.projects).enumerate() {
            if stopping(stop) {
                return Ok(None);
            }
            let expected = self
                .root
                .join("missions")
                .join(&input.build.mission_id)
                .join("worktrees")
                .join(&m.project);
            let result = if m.tree != expected {
                Err("identity_changed")
            } else {
                git::inspect(m, p, results.get(&m.project), stop).await
            };
            match result {
                Ok(checked) => checkouts.push(checked),
                Err(code) if code == git::MOVED || problem.is_none() => {
                    problem = Some((index, code))
                }
                Err(_) => {}
            }
        }
        if stopping(stop) {
            return Ok(None);
        }
        if let Some((index, code)) = problem {
            self.problem(job, index, code).await?;
            return Ok(None);
        }
        Ok(Some((results, checkouts)))
    }

    async fn repair_one(&self, job: &Job, index: usize, stop: &Stop) -> Res<()> {
        let evidence = self
            .checked(job, |db, job| Box::pin(store::repair_evidence(db, job)))
            .await?;
        let request = RepairRequest {
            operation_id: job.id.clone(),
            input: job.scope.input.clone(),
            project_id: job.scope.members[index].project.clone(),
            evidence,
            leader: job.scope.leader.clone(),
        };
        let member = &job.scope.members[index];
        let p = &job.scope.input.projects[index];
        let active = git::candidate(member, p, stop).await;
        if !matches!(active, Ok(Candidate::Conflict(ref e)) if e == &request.evidence) {
            if stopping(stop) {
                return Ok(());
            }
            return self
                .fail(
                    job,
                    index,
                    "conflict_changed",
                    End::Stale("conflict_changed".into()),
                )
                .await;
        }
        self.checked(job, |_, _| Box::pin(async { Ok(()) })).await?;
        if stopping(stop) {
            return Ok(());
        }
        // Pass the latched stop through. Do not drop a running callback and orphan its child.
        let outcome = (self.repair)(request.clone(), stop.clone()).await;
        if stopping(stop) {
            return Ok(());
        }
        let proof = match outcome {
            Ok(RepairOutcome::AssessmentParked) => {
                return self.fail(job, index, "assessment_parked", End::Await).await;
            }
            Ok(RepairOutcome::Equivalent {
                candidate_commit,
                evidence_id,
            }) => Acceptance {
                request,
                candidate: candidate_commit,
                evidence_id,
            },
            Ok(RepairOutcome::RequiresReview { reason }) => {
                let reason: String = reason.chars().take(1024).collect();
                return self
                    .fail(job, index, "requires_review", End::Stale(reason))
                    .await;
            }
            Err(_) => {
                return self
                    .fail(
                        job,
                        index,
                        "repair_failed",
                        End::Stale("repair_failed".into()),
                    )
                    .await;
            }
        };
        if self.preflight(job, stop).await?.is_none() {
            return Ok(());
        }
        if git::equivalent(job, index, &proof, stop).await.is_err() {
            if stopping(stop) {
                return Ok(());
            }
            return self
                .checked(job, move |db, j| {
                    Box::pin(async move { store::reject(db, j, index, &proof).await })
                })
                .await;
        }
        self.checked(job, move |db, j| {
            Box::pin(async move { store::accept(db, j, &proof).await })
        })
        .await
    }

    async fn reconcile(&self, job: &Job, stop: &Stop) -> Res<()> {
        if let Some(pid) = &job.repair {
            let index = job
                .scope
                .members
                .iter()
                .position(|m| &m.project == pid)
                .ok_or(DB)?;
            // A callback might already have run. Never dispatch it again on startup.
            return self
                .fail(job, index, "repair_interrupted", End::Uncertain)
                .await;
        }
        if let Some(effect) = self
            .checked(job, |db, job| Box::pin(store::outstanding(db, job)))
            .await?
        {
            let seen = git::observe(job, &effect, stop).await;
            if stopping(stop) {
                return Ok(());
            }
            match seen {
                Ok(Observed::Applied) => {
                    self.checked(job, move |db, j| {
                        Box::pin(async move { store::confirm(db, j, &effect).await })
                    })
                    .await?;
                }
                Ok(Observed::Untouched) => {
                    return self
                        .fail(job, effect.index, "not_applied", End::Await)
                        .await;
                }
                Err(_) => {
                    return self
                        .fail(job, effect.index, "merge_uncertain", End::Uncertain)
                        .await;
                }
            }
        }
        self.settle(job, stop).await
    }

    async fn settle(&self, job: &Job, stop: &Stop) -> Res<()> {
        let Some((results, _)) = self.preflight(job, stop).await? else {
            return Ok(());
        };
        let done = results.len() == job.scope.input.projects.len();
        self.end(job, if done { End::Done } else { End::Await })
            .await
    }

    pub(super) async fn drive(&self, job: &Job, stop: &Stop) -> Res<()> {
        if job.recovering {
            return self.reconcile(job, stop).await;
        }
        let Some((results, _)) = self.preflight(job, stop).await? else {
            return Ok(());
        };
        if let Some(pid) = &job.repair {
            let index = job
                .scope
                .members
                .iter()
                .position(|m| &m.project == pid)
                .ok_or(DB)?;
            return self.repair_one(job, index, stop).await;
        }
        for (index, m) in job.scope.members.iter().enumerate() {
            if results.contains_key(&m.project) {
                continue;
            }
            if stopping(stop) {
                return Ok(());
            }
            let p = &job.scope.input.projects[index];
            let Some((_, checked)) = self.preflight(job, stop).await? else {
                return Ok(());
            };
            let approved = self
                .checked(job, move |db, j| {
                    Box::pin(async move {
                        store::accepted(db, j, &j.scope.members[index].project).await
                    })
                })
                .await?;
            let candidate = if let Some(proof) = approved {
                if git::equivalent(job, index, &proof, stop).await.is_err() {
                    if stopping(stop) {
                        return Ok(());
                    }
                    return self
                        .fail(
                            job,
                            index,
                            "requires_review",
                            End::Stale("proof_changed".into()),
                        )
                        .await;
                }
                proof.candidate
            } else {
                match git::candidate(m, p, stop).await {
                    Ok(Candidate::Ready(oid)) => oid,
                    Ok(Candidate::Conflict(e)) => {
                        self.checked(job, move |db, j| {
                            Box::pin(async move {
                                store::failure(
                                    db,
                                    j,
                                    index,
                                    "merge_conflict",
                                    Some(&e),
                                    End::Attention("merge_conflict".into()),
                                )
                                .await
                            })
                        })
                        .await?;
                        tracing::warn!(event = "merge_project_blocked", operation_id = %job.id,
                            project_id = %m.project, code = "merge_conflict");
                        return Ok(());
                    }
                    Err(code) => return self.problem(job, index, code).await,
                }
            };
            let effect = Intent {
                index,
                candidate,
                checked_out: checked[index],
            };
            let record = effect.clone();
            self.checked(job, move |db, j| {
                Box::pin(async move { store::intent(db, j, &record).await })
            })
            .await?;
            checkpoint(&self.root, "intent").await;
            let Some((_, now)) = self.preflight(job, stop).await? else {
                return Ok(());
            };
            if now[index] != effect.checked_out {
                return self.problem(job, index, "checkout_changed").await;
            }
            let applied = git::apply(self, job, &effect, stop).await;
            if stopping(stop) {
                return Ok(());
            }
            if applied == Err(git::MOVED) {
                return self.problem(job, index, git::MOVED).await;
            }
            checkpoint(&self.root, "git").await;
            let observed = git::observe(job, &effect, stop).await;
            if stopping(stop) {
                return Ok(());
            }
            match observed {
                Ok(Observed::Applied) => {
                    self.checked(job, move |db, j| {
                        Box::pin(async move { store::confirm(db, j, &effect).await })
                    })
                    .await?;
                    checkpoint(&self.root, "receipt").await;
                }
                Ok(Observed::Untouched) => {
                    return self
                        .problem(job, index, applied.err().unwrap_or("not_applied"))
                        .await;
                }
                Err(_) => {
                    return self
                        .fail(job, index, "merge_uncertain", End::Uncertain)
                        .await;
                }
            }
        }
        self.settle(job, stop).await
    }
}
