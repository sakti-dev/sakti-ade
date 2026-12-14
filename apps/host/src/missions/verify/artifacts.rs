//! Worktree copies of the latest saved review. SQLite owns the verdict.
use std::{fmt::Write as _, path::Path};

use rusqlite::Connection;

use super::{DB, Res, id};
use crate::{
    builds::projection::{Dir, REVIEW_REPORT},
    lifecycle_contract::{ReviewInput, ReviewVerdict, ReviewedProject},
};

fn report(input: &ReviewInput, project: &ReviewedProject, verdict: &ReviewVerdict) -> String {
    let mut text = format!(
        "# Verify report\n\n- Review: `{}`\n- Round: {}\n- Specification revision: {}\n\
         - Mission commit: `{}`\n- Target commit: `{}`\n",
        input.review_id,
        input.round,
        input.build.spec_revision,
        project.mission_commit,
        project.target_commit,
    );
    match verdict {
        ReviewVerdict::Passed { summary } => {
            text.push_str("\n**Verdict: Passed**\n\n");
            text.push_str(summary);
            text.push('\n');
        }
        ReviewVerdict::Findings { findings } => {
            text.push_str("\n**Verdict: Findings**\n");
            for finding in findings
                .iter()
                .filter(|f| f.project_id == project.project_id)
            {
                let _ = writeln!(text, "\n### {}\n\n{}", finding.summary, finding.evidence);
            }
            if !findings.iter().any(|f| f.project_id == project.project_id) {
                text.push_str("\nThe reviewer reported findings in other Projects.\n");
            }
        }
    }
    text
}

pub(super) fn refresh(db: &Connection, root: &Path, mission: Option<&str>) -> Res<()> {
    let mut query = db.prepare(
        "SELECT b.mission_id,b.build_id,r.review_id,r.input_json,r.verdict_json,
                m.project_id,m.path,m.directory_id,m.projection_id
         FROM build_authorizations b
         JOIN mission_delivery_gate g USING(mission_id,build_id)
         JOIN build_members m USING(build_id)
         JOIN lifecycle_reviews r ON r.rowid=(
             SELECT rowid FROM lifecycle_reviews
             WHERE build_id=b.build_id AND verdict_json IS NOT NULL
             ORDER BY round DESC,rowid DESC LIMIT 1)
         WHERE m.state='ready' AND (?1 IS NULL OR b.mission_id=?1)",
    )?;
    let mut rows = query.query([mission])?;
    while let Some(row) = rows.next()? {
        let mission: String = row.get(0)?;
        let build: String = row.get(1)?;
        let review: String = row.get(2)?;
        let input: ReviewInput = serde_json::from_str(&row.get::<_, String>(3)?)?;
        let verdict: ReviewVerdict = serde_json::from_str(&row.get::<_, String>(4)?)?;
        let project: String = row.get(5)?;
        let path: String = row.get(6)?;
        let directory: String = row.get(7)?;
        let projection: String = row.get(8)?;
        if !id(&mission)
            || !id(&project)
            || input.build.mission_id != mission
            || input.build.build_id != build
            || input.review_id != review
        {
            return Err(DB);
        }
        let Some(project_pin) = input.projects.iter().find(|p| p.project_id == project) else {
            continue;
        };
        let tree = root
            .join("missions")
            .join(&mission)
            .join("worktrees")
            .join(&project);
        let output = tree.join(".agents/missions").join(&mission);
        let result = (|| {
            if tree != Path::new(&path) || Dir::walk(&tree, false)?.identity()? != directory {
                return Err(sakti_protocol::BuildPreparationError::WorktreeChanged);
            }
            let dir = Dir::walk(&output, false)?;
            if dir.identity()? != projection {
                return Err(sakti_protocol::BuildPreparationError::WorktreeChanged);
            }
            let text = report(&input, project_pin, &verdict);
            let bytes = text.as_bytes();
            match dir.read(REVIEW_REPORT)? {
                Some(old) if old == bytes => Ok(()),
                Some(old) if old.starts_with(b"# Verify report\n\n- Review: `") => {
                    dir.publish_file(REVIEW_REPORT, bytes, true)
                }
                Some(_) => Err(sakti_protocol::BuildPreparationError::WorktreeChanged),
                None => dir.publish_file(REVIEW_REPORT, bytes, false),
            }
        })();
        if result.is_err() {
            tracing::warn!(event = "verify_report_projection_failed", mission_id = %mission, project_id = %project);
        }
    }
    Ok(())
}
