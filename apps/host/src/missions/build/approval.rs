use super::{Builds, DB, Error, INVALID, Res, git, id, selection, store};
use reylo::sqlx::{self, Connection as _};
use sakti_protocol::{
    ApproveBuild, BuildConflict, BuildConflictCode, BuildPreparation, BuildPreparationStatus as B,
    BuildPreview, MissionPhase, MissionSpecification, ProposalProject, RetryBuildPreparation,
    SpecificationConflict, SpecificationConflictCode, SpecificationOrigin,
};
use std::collections::BTreeSet;
const UNAPPROVED: Error = Error::Code("specification_not_approved");
#[derive(serde::Deserialize, serde::Serialize)]
pub(super) struct ReviewedBuild {
    #[serde(flatten)]
    pub op: ApproveBuild,
    /// Exact orchestration submission the user reviewed, absent before orchestration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submission_id: Option<String>,
    /// Exact selected mode for that submission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub specify_commits: std::collections::BTreeMap<String, String>,
}
fn selected(submission: Option<&str>, mode: Option<&str>) -> Res<Option<(String, String)>> {
    match (submission, mode) {
        (None, None) => Ok(None),
        (Some(submission), Some(mode))
            if !submission.is_empty() && submission.len() <= 64 && !mode.is_empty() =>
        {
            Ok(Some((submission.to_owned(), mode.to_owned())))
        }
        _ => Err(INVALID),
    }
}
fn members(projects: &mut [ProposalProject]) -> Res<()> {
    if !(1..=8).contains(&projects.len()) {
        return Err(INVALID);
    }
    for p in projects.iter_mut() {
        p.project_id = id(&p.project_id)?;
        if p.name.trim().is_empty()
            || p.name.len() > 1024
            || !git::branch(&p.base_branch)
            || !git::oid(&p.base_commit)
        {
            return Err(INVALID);
        }
    }
    projects.sort_by(|a, b| a.project_id.cmp(&b.project_id));
    if projects
        .windows(2)
        .any(|w| w[0].project_id == w[1].project_id)
    {
        return Err(INVALID);
    }
    Ok(())
}
fn stale(p: BuildPreview) -> Error {
    let rev = p.specification.revision;
    Error::Spec(Box::new(SpecificationConflict {
        code: SpecificationConflictCode::SpecificationConflict,
        specification: MissionSpecification {
            mission_id: p.mission_id,
            current: Some(p.specification),
            approved_revision: Some(rev),
        },
    }))
}
impl Builds {
    pub(super) async fn preview(&self, mid: &str) -> Res<(BuildPreview, Vec<git::Location>)> {
        let mission = (self.ports.mission)(mid.into())
            .await
            .map_err(Error::callback)?;
        if mission.mission_id != mid {
            return Err(DB);
        }
        let mut db = store::connect_sqlx(&self.data).await?;
        let (revision, approved, bid) = store::gate(&mut db, mid).await?.ok_or(UNAPPROVED)?;
        // A reviewed orchestration submission authorizes the exact current
        // revision, so Build can preview a specification it is about to approve
        // in the same human click. Without one, the specification must already
        // be approved.
        let pending = selection::pending(&mut db, mid, revision).await?;
        drop(db);
        if approved != Some(revision) && !pending {
            return Err(UNAPPROVED);
        }
        if bid.is_some() || mission.phase != MissionPhase::Specify {
            return Err(Error::Code("build_in_progress"));
        }
        let spec = (self.ports.approved_spec)(mid.into(), revision)
            .await
            .map_err(Error::callback)?
            .ok_or(UNAPPROVED)?;
        let mut projects = mission.projects;
        members(&mut projects).map_err(|_| DB)?;
        let mut seen = BTreeSet::new();
        if spec.mission_id != mid
            || spec.revision != revision
            || spec.content.markdown.trim().is_empty()
            || spec.content.markdown.len() > 48 * 1024
            || store::encode(&spec.content)?.len() > 64 * 1024
            || spec.content.projects.len() > 8
            || !matches!(
                (spec.origin, &spec.source_turn_id),
                (SpecificationOrigin::User, None) | (SpecificationOrigin::Leader, Some(_))
            )
            || spec
                .source_turn_id
                .as_ref()
                .is_some_and(|v| id(v).ok().as_ref() != Some(v))
            || spec.content.projects.iter().any(|p| {
                !seen.insert(&p.project_id)
                    || p.markdown.len() > 16 * 1024
                    || !projects.iter().any(|q| q.project_id == p.project_id)
            })
        {
            return Err(DB);
        }
        let (_keep, stop) = tokio::sync::watch::channel(false);
        let mut locations = Vec::with_capacity(projects.len());
        let mut common_dirs = BTreeSet::new();
        for p in &projects {
            let root = (self.ports.project_location)(p.project_id.clone())
                .await
                .map_err(Error::callback)?;
            let loc = git::location(root, &stop)
                .await
                .map_err(|_| Error::Code("project_unavailable"))?;
            if !common_dirs.insert(loc.common.clone()) {
                return Err(Error::Code("project_unavailable"));
            }
            git::tip(&loc.root, &p.base_branch, &stop)
                .await
                .map_err(|_| Error::Code("base_unavailable"))?;
            // Specify and Build share the Mission pin. Verify reads the live
            // target branch separately when it prepares the eventual merge.
            let kind = git::text(&loc.root, &["cat-file", "-t", &p.base_commit], &stop)
                .await
                .map_err(|_| Error::Code("base_unavailable"))?;
            if kind != "commit" {
                return Err(Error::Code("base_unavailable"));
            }
            locations.push(loc);
        }
        Ok((
            BuildPreview {
                mission_id: mid.into(),
                specification: spec,
                projects,
            },
            locations,
        ))
    }
    pub(super) async fn reviewed_check_digest(
        &self,
        mission: &sakti_protocol::Mission,
        preview: &BuildPreview,
        locations: &[git::Location],
        stop: &git::Stop,
    ) -> Res<Option<String>> {
        let draft_check = preview
            .specification
            .content
            .verification_check
            .as_ref()
            .filter(|check| !check.source.is_pinned_base());
        if let Some(check) = draft_check {
            let [project] = preview.projects.as_slice() else {
                return Err(Error::Code(git::SINGLE_PROJECT_REQUIRED));
            };
            let mut db = store::connect_sqlx(&self.data).await?;
            let reviewed = git::reviewed_check_snapshot(
                &mut db,
                &mission.mission_id,
                preview.specification.revision,
                &project.project_id,
                check,
            )
            .await
            .map_err(Error::Code)?;
            drop(db);
            let location = locations
                .first()
                .ok_or(Error::Code(git::CHECK_UNAVAILABLE))?;
            super::early::confirm_verification_worktree(
                &self.data,
                mission,
                location,
                check,
                &reviewed.sha256,
                stop,
            )
            .await
            .map_err(Error::Code)?;
            Ok(Some(reviewed.sha256))
        } else {
            Ok(None)
        }
    }
    async fn replay(
        &self,
        mid: &str,
        rid: &str,
        kind: &'static str,
        payload: &str,
    ) -> Res<Option<BuildPreparation>> {
        let mut db = store::connect_sqlx(&self.data).await?;
        let mut tx = db.begin().await?;
        store::replay(&mut tx, mid, rid, kind, payload).await
    }
    pub(super) async fn approve(
        &self,
        mid: String,
        reviewed: ReviewedBuild,
    ) -> Res<(bool, BuildPreparation)> {
        let _lock = self.merge_lock(&mid).lock_owned().await;
        let ReviewedBuild {
            mut op,
            submission_id,
            mode,
            specify_commits,
        } = reviewed;
        // A half-specified selection is not the pre-orchestration approval contract.
        let requested = selected(submission_id.as_deref(), mode.as_deref())?;
        if specify_commits.len() > 8
            || specify_commits
                .iter()
                .any(|(k, v)| id(k).ok().as_ref() != Some(k) || !git::oid(v))
        {
            return Err(INVALID);
        }
        op.request_id = id(&op.request_id)?;
        if op.specification_revision == 0 {
            return Err(INVALID);
        }
        // The reviewed preview is sorted. Do not collapse a reordered request into the accepted one.
        if op
            .projects
            .windows(2)
            .any(|w| w[0].project_id.to_ascii_lowercase() >= w[1].project_id.to_ascii_lowercase())
        {
            return Err(INVALID);
        }
        members(&mut op.projects)?;
        let payload = if specify_commits.is_empty() && submission_id.is_none() && mode.is_none() {
            store::encode(&op)?
        } else {
            store::encode(&ReviewedBuild {
                op: op.clone(),
                submission_id: submission_id.clone(),
                mode: mode.clone(),
                specify_commits: specify_commits.clone(),
            })?
        };
        if let Some(b) = self
            .replay(&mid, &op.request_id, "approve", &payload)
            .await?
        {
            return Ok((false, b));
        }
        let (preview, locations) = match self.preview(&mid).await {
            Ok(v) => v,
            Err(e) => {
                if let Some(b) = self
                    .replay(&mid, &op.request_id, "approve", &payload)
                    .await?
                {
                    return Ok((false, b));
                }
                return Err(e);
            }
        };
        if op.specification_revision != preview.specification.revision {
            return Err(stale(preview));
        }
        if op.projects.len() != preview.projects.len()
            || op.projects.iter().zip(&preview.projects).any(|(a, b)| {
                a.project_id != b.project_id || a.base_branch != b.base_branch || a.name != b.name
            })
        {
            return Err(INVALID);
        }
        if op.projects != preview.projects {
            return Err(Error::Bases(Box::new(BuildConflict {
                code: BuildConflictCode::BaseChanged,
                preview,
            })));
        }
        let mission = (self.ports.mission)(mid.clone())
            .await
            .map_err(Error::callback)?;
        let (_keep, stop) = tokio::sync::watch::channel(false);
        let digest = self
            .reviewed_check_digest(&mission, &preview, &locations, &stop)
            .await?;
        let (pins, _) = self
            .reviewed_changes(&mission, Some(op.specification_revision), &stop)
            .await
            .map_err(|_| Error::Code("worktree_conflict"))?;
        if pins != specify_commits {
            return Err(Error::Code("worktree_conflict"));
        }
        for p in &preview.projects {
            if self.received_early(&mission.mission_id, &p.project_id)
                && mission
                    .projects
                    .iter()
                    .find(|item| item.project_id == p.project_id)
                    .is_none_or(|original| original.base_commit != p.base_commit)
            {
                return Err(Error::Code("worktree_conflict"));
            }
        }
        let max_readiness = if mode.as_deref() == Some("max") && digest.is_none() {
            git::contract_freeze_readiness(
                &preview.specification.content,
                &preview.projects,
                locations.first(),
                &stop,
            )
            .await
        } else {
            Ok(())
        };
        let m = mid.clone();
        let result = self.write(move |tx| Box::pin(async move {
            if let Some(b) = store::replay(tx, &m, &op.request_id, "approve", &payload).await? {
                return Ok((false, b));
            }
            // Compare-and-set against the reviewed submission inside the same
            // transaction that consumes the gate. An approval may only ever
            // authorize the plan this Mission currently has for this revision.
            let known: Vec<String> =
                sqlx::query_scalar("SELECT project_id FROM mission_members WHERE mission_id=? ORDER BY ordinal")
                    .bind(&m)
                    .fetch_all(&mut *tx)
                    .await?;
            let authorized = selection::require(
                &mut *tx,
                &m,
                op.specification_revision,
                requested
                    .as_ref()
                    .map(|(submission, mode)| (submission.as_str(), mode.as_str())),
                &known,
            )
            .await?;
            if let Some(deliverables) = &preview.specification.content.deliverables {
                authorized.as_ref()
                    .ok_or(Error::Code("orchestration_selection_required"))?
                    .modes.validate_coverage(deliverables)
                    .map_err(|error| Error::Code(error.code.as_str()))?;
            }
            if authorized.as_ref().is_some_and(|plan| plan.mode == sakti_protocol::OrchestrationMode::Max) {
                max_readiness.map_err(Error::Code)?;
            }
            if let (Some(digest), Some(check)) = (&digest, preview.specification.content.verification_check.as_ref()) {
                let reviewed = git::reviewed_check_snapshot(
                    tx, &m, op.specification_revision, &preview.projects[0].project_id, check,
                ).await.map_err(Error::Code)?;
                if &reviewed.sha256 != digest {
                    return Err(Error::Code(git::CHECK_SNAPSHOT_STALE));
                }
            }
            // One human approval, one transaction: an approved plan authorizes the
            // exact specification revision and the Build together, so no separate
            // selection-only endpoint is on the production path.
            let approved_revision: Option<u32> = sqlx::query_scalar::<_, Option<u32>>(
                "SELECT approved_revision FROM mission_delivery_gate WHERE mission_id=?",
            )
            .bind(&m)
            .fetch_one(&mut *tx)
            .await?;
            if authorized.is_none() && approved_revision != Some(op.specification_revision) {
                return Err(UNAPPROVED);
            }
            let build_id = uuid::Uuid::new_v4().to_string();
            let changed = sqlx::query(
                "UPDATE mission_delivery_gate SET build_id=?1,approved_revision=?3
                 WHERE mission_id=?2 AND spec_revision=?3
                   AND (approved_revision IS NULL OR approved_revision=?3)
                   AND build_id IS NULL",
            )
            .bind(&build_id)
            .bind(&m)
            .bind(op.specification_revision)
            .execute(&mut *tx).await?.rows_affected();
            if changed != 1 {
                return Err(if store::gate(tx, &m).await?.is_some_and(|v| v.2.is_some()) {
                    Error::Code("build_in_progress")
                } else {
                    Error::Code("review_again")
                });
            }
            if authorized.is_some() {
                sqlx::query("INSERT OR IGNORE INTO specify_approvals(mission_id,revision) VALUES(?,?)")
                    .bind(&m)
                    .bind(op.specification_revision)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query("INSERT INTO build_authorizations(build_id,mission_id,revision,specification,state,verification_check_sha256) VALUES(?,?,?,?,'preparing',?)")
                .bind(&build_id)
                .bind(&m)
                .bind(op.specification_revision)
                .bind(store::encode(&preview.specification)?)
                .bind(digest)
                .execute(&mut *tx)
                .await?;
            for (p, loc) in op.projects.iter().zip(locations) {
                let branch = format!("sakti/m/{m}/{}", p.project_id);
                sqlx::query("INSERT INTO build_members(build_id,project_id,base_branch,base_commit,branch,location,state) VALUES(?,?,?,?,?,?,'pending')")
                    .bind(&build_id)
                    .bind(&p.project_id)
                    .bind(&p.base_branch)
                    .bind(&p.base_commit)
                    .bind(branch)
                    .bind(store::encode(&loc)?)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query("INSERT INTO build_operations VALUES(?,?,'approve',?)")
                .bind(&op.request_id)
                .bind(&build_id)
                .bind(payload)
                .execute(&mut *tx)
                .await?;
            if let Some(authorized) = &authorized {
                // Persisted independently of later specifications and provider
                // settings: launch reads this row, never the Leader's payload.
                sqlx::query(
                    "INSERT INTO orchestration_approvals(mission_id,submission_id,revision,mode,request_id)
                     VALUES(?,?,?,?,?)",
                )
                .bind(&m)
                .bind(&authorized.submission_id)
                .bind(authorized.revision)
                .bind(authorized.mode.as_str())
                .bind(&op.request_id)
                .execute(&mut *tx)
                .await?;
            }
            Ok((true, store::current(tx, &m).await?.ok_or(DB)?))
        })).await;
        if matches!(&result, Err(Error::Code("review_again"))) {
            return Err(stale(self.preview(&mid).await?.0));
        }
        if matches!(&result, Ok((true, _))) {
            self.wake.notify_one()
        }
        result
    }
    pub(super) async fn retry(
        &self,
        mid: String,
        mut op: RetryBuildPreparation,
    ) -> Res<(bool, BuildPreparation)> {
        op.request_id = id(&op.request_id)?;
        op.expected_build_id = id(&op.expected_build_id)?;
        let payload = store::encode(&op)?;
        if let Some(b) = self.replay(&mid, &op.request_id, "retry", &payload).await? {
            return Ok((false, b));
        }
        (self.ports.mission)(mid.clone())
            .await
            .map_err(Error::callback)?;
        let result = self
            .write(move |tx| {
                Box::pin(async move {
                    if let Some(b) =
                        store::replay(tx, &mid, &op.request_id, "retry", &payload).await?
                    {
                        return Ok((false, b));
                    }
                    let b = store::current(tx, &mid)
                        .await?
                        .ok_or(Error::Code("build_not_found"))?;
                    if b.build_id != op.expected_build_id {
                        return Err(Error::Code("build_approval_conflict"));
                    }
                    if !matches!(b.status, B::Failed | B::Interrupted) {
                        return Err(Error::Code("build_in_progress"));
                    }
                    store::stage_retry_sqlx(tx, &op, &payload).await?;
                    Ok((true, store::current(tx, &mid).await?.ok_or(DB)?))
                })
            })
            .await?;
        if result.0 {
            self.wake.notify_one()
        }
        Ok(result)
    }
}
