//! Read-only, revision-bound delivery. Shared by Worker and Verify. Never resolve a path or Git ref.
use super::git;
use reylo::sqlx::{self, Row as _, SqliteConnection, ValueRef as _, sqlite::SqliteRow};
use sakti_protocol::{SpecificationContent, SpecificationOrigin, SpecificationRevision};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const MAX_ARRAY: usize = 32 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    id: String,
    source: Source,
    purpose: Purpose,
    audience_project_ids: Vec<String>,
    version: Version,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    Project { project_id: String, path: String },
    Mission { name: String },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    AcceptanceCriteria,
    ImplementationPlan,
    Context,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Version {
    Git { commit: String },
    Snapshot { sha256: String },
}

#[derive(Serialize)]
pub(crate) struct ResolvedReference {
    #[serde(flatten)]
    metadata: Metadata,
    text: String,
}

impl ResolvedReference {
    pub(crate) fn id(&self) -> &str {
        &self.metadata.id
    }

    pub(crate) fn is_acceptance_criteria(&self) -> bool {
        matches!(self.metadata.purpose, Purpose::AcceptanceCriteria)
    }
}

// Match the writer's component and credential exclusions without consulting
// a mutable checkout. A Mission document is one component, not a path.
fn component(value: &str) -> bool {
    if value.trim().is_empty()
        || value.contains(['/', '\\', ':'])
        || value.chars().any(char::is_control)
    {
        return false;
    }
    let name = value.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let local_config = matches!(
        ext,
        "ini" | "cfg" | "conf" | "json" | "jsonc" | "toml" | "yaml" | "yml" | "properties"
    ) && (name.starts_with("config.")
        || name.starts_with("settings.")
        || name.starts_with("appsettings.")
        || name.contains(".local."));
    !local_config
        && !name.starts_with(".env")
        && !name.starts_with("id_")
        && !name.contains("credential")
        && !name.contains("secret")
        && !matches!(
            name.as_str(),
            "." | ".."
                | ".git"
                | ".gitignore"
                | ".gitattributes"
                | ".gitmodules"
                | ".sakti"
                | ".ssh"
                | ".aws"
                | ".npmrc"
                | ".netrc"
                | ".gnupg"
                | ".gitconfig"
                | ".docker"
                | ".pypirc"
                | ".kube"
                | ".azure"
                | "config"
                | "auth.json"
        )
        && !matches!(
            ext,
            "env"
                | "tfstate"
                | "pem"
                | "der"
                | "key"
                | "p8"
                | "p12"
                | "pfx"
                | "kdbx"
                | "jks"
                | "crt"
                | "cer"
        )
}

fn valid_text(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        && !text
            .lines()
            .any(|line| line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----"))
}

impl Metadata {
    fn valid(&self, id: &str, digest: &str, members: &BTreeSet<String>) -> bool {
        let audience = &self.audience_project_ids;
        if self.id != id
            || (matches!(self.purpose, Purpose::AcceptanceCriteria) && !audience.is_empty())
            || audience.len() > members.len()
            || audience
                .iter()
                .enumerate()
                .any(|(i, p)| !members.contains(p) || audience[..i].contains(p))
        {
            return false;
        }
        let source = match &self.source {
            Source::Project { project_id, path } => {
                members.contains(project_id) && path.len() <= 512 && path.split('/').all(component)
            }
            Source::Mission { name } => name.len() <= 128 && component(name),
        };
        source
            && match &self.version {
                Version::Git { commit } => {
                    matches!(self.source, Source::Project { .. })
                        && git::oid(commit)
                        && commit.bytes().any(|b| b != b'0')
                }
                Version::Snapshot { sha256 } => sha256 == digest,
            }
    }
}

/// Caller supplies one SQLite snapshot. None means independent Verify; a
/// Worker always supplies its target slice Project, never the source Project.
pub(crate) async fn approved_sqlx(
    db: &mut SqliteConnection,
    build_id: &str,
    spec: &SpecificationRevision,
    target: Option<&str>,
) -> sqlx::Result<Vec<ResolvedReference>> {
    resolve_sqlx(db, build_id, spec, target)
        .await
        .map_err(|failure| {
            let build = uuid::Uuid::try_parse(build_id).ok().map(|u| u.to_string());
            tracing::warn!(
                event = "reference_delivery_rejected",
                consumer = if target.is_some() { "worker" } else { "verify" },
                build_id = build.as_deref(),
                reason = failure.reason,
                reference_id = failure.reference_id.as_deref(),
            );
            failure.error
        })
}

struct SqlxRejection {
    error: sqlx::Error,
    reason: &'static str,
    reference_id: Option<String>,
}

impl SqlxRejection {
    fn batch(reason: &'static str) -> Self {
        Self {
            error: sqlx::Error::Protocol(reason.into()),
            reason,
            reference_id: None,
        }
    }
}

impl From<sqlx::Error> for SqlxRejection {
    fn from(error: sqlx::Error) -> Self {
        Self {
            error,
            reason: "reference_store_unavailable",
            reference_id: None,
        }
    }
}

fn bounded_sqlx<'a>(row: &'a SqliteRow, col: usize, limit: usize) -> sqlx::Result<&'a str> {
    let raw = row.try_get_raw(col)?;
    if raw.is_null() {
        return Err(sqlx::Error::Protocol("Expected TEXT column".into()));
    }
    let type_info = raw.type_info();
    let kind = sqlx::TypeInfo::name(type_info.as_ref());
    if kind != "TEXT" {
        return Err(sqlx::Error::Protocol("Expected TEXT storage class".into()));
    }
    let text = row.try_get::<&'a str, _>(col)?;
    if text.len() > limit {
        return Err(sqlx::Error::Protocol("TEXT column exceeds limit".into()));
    }
    Ok(text)
}

async fn members_sqlx(
    db: &mut SqliteConnection,
    build_id: &str,
    spec: &SpecificationRevision,
) -> sqlx::Result<BTreeSet<String>> {
    let row = sqlx::query(
        "SELECT b.specification,r.origin,r.source_turn_id,r.content
         FROM build_authorizations b JOIN mission_approvals a USING(mission_id)
         JOIN specify_approvals p ON p.mission_id=b.mission_id AND p.revision=b.revision
         JOIN specify_revisions r ON r.mission_id=b.mission_id AND r.revision=b.revision
         WHERE b.mission_id=? AND b.build_id=? AND b.revision=?",
    )
    .bind(&spec.mission_id)
    .bind(build_id)
    .bind(spec.revision)
    .fetch_one(&mut *db)
    .await?;
    let origin = match spec.origin {
        SpecificationOrigin::User => "user",
        SpecificationOrigin::Leader => "leader",
    };
    fn decode_sqlx<T: serde::de::DeserializeOwned>(raw: &str) -> sqlx::Result<T> {
        serde_json::from_str(raw).map_err(|error| sqlx::Error::Decode(Box::new(error)))
    }
    let stored_spec: SpecificationRevision = decode_sqlx(bounded_sqlx(&row, 0, 128 * 1024)?)?;
    let stored_origin = bounded_sqlx(&row, 1, 6)?;
    let stored_source: Option<String> = row.try_get(2)?;
    let stored_content: SpecificationContent = decode_sqlx(bounded_sqlx(&row, 3, 64 * 1024)?)?;
    if stored_spec != *spec
        || stored_origin != origin
        || stored_source != spec.source_turn_id
        || stored_content != spec.content
    {
        return Err(sqlx::Error::Protocol("Specification mismatch".into()));
    }
    let rows = sqlx::query(
        "SELECT m.project_id,b.state FROM mission_members m
         LEFT JOIN build_members b ON b.project_id=m.project_id AND b.build_id=?
         WHERE m.mission_id=? LIMIT 9",
    )
    .bind(build_id)
    .bind(&spec.mission_id)
    .fetch_all(&mut *db)
    .await?;
    let mut projects = BTreeSet::new();
    for row in &rows {
        let id = bounded_sqlx(row, 0, 36)?;
        if bounded_sqlx(row, 1, 5)? != "ready"
            || !uuid::Uuid::try_parse(id).is_ok_and(|u| {
                u.get_version_num() == 4
                    && u.get_variant() == uuid::Variant::RFC4122
                    && u.to_string() == id
            })
            || !projects.insert(id.to_owned())
        {
            return Err(sqlx::Error::Protocol("Build member mismatch".into()));
        }
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM build_members WHERE build_id=?")
        .bind(build_id)
        .fetch_one(db)
        .await?;
    if !(1..=8).contains(&count) || count as usize != projects.len() {
        return Err(sqlx::Error::Protocol("Build member count mismatch".into()));
    }
    Ok(projects)
}

fn resolve_row_sqlx(
    row: &SqliteRow,
    prior: &[ResolvedReference],
    projects: &BTreeSet<String>,
) -> std::result::Result<ResolvedReference, SqlxRejection> {
    if prior.len() >= 8 {
        return Err(SqlxRejection::batch("reference_batch_budget_exceeded"));
    }
    let ordinal = row
        .try_get::<i64, _>(0)
        .ok()
        .and_then(|v| usize::try_from(v).ok())
        .ok_or_else(|| SqlxRejection::batch("reference_order_invalid"))?;
    if ordinal != prior.len() {
        return Err(SqlxRejection::batch(if ordinal > prior.len() {
            "reference_missing"
        } else {
            "reference_order_invalid"
        }));
    }
    let id = bounded_sqlx(row, 1, 64)
        .ok()
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
        .ok_or_else(|| SqlxRejection::batch("reference_id_invalid"))?;
    let reject = |reason| SqlxRejection {
        reference_id: Some(id.to_owned()),
        ..SqlxRejection::batch(reason)
    };
    let raw = bounded_sqlx(row, 2, MAX_ARRAY).map_err(|_| reject("reference_metadata_invalid"))?;
    let raw_content = row.try_get_raw(3)?;
    if raw_content.is_null() {
        return Err(reject("reference_missing"));
    }
    if sqlx::TypeInfo::name(raw_content.type_info().as_ref()) != "TEXT" {
        return Err(reject("reference_content_invalid"));
    }
    let text = row
        .try_get::<&str, _>(3)
        .map_err(|_| reject("reference_content_invalid"))?;
    if text.len() > 16 * 1024 {
        return Err(reject("reference_budget_exceeded"));
    }
    if !valid_text(text) {
        return Err(reject("reference_content_invalid"));
    }
    let digest = bounded_sqlx(row, 4, 64).map_err(|_| reject("reference_digest_invalid"))?;
    if digest != format!("{:x}", Sha256::digest(text.as_bytes())) {
        return Err(reject("reference_digest_mismatch"));
    }
    let invalid = || reject("reference_metadata_invalid");
    let metadata: Metadata = serde_json::from_str(raw).map_err(|_| invalid())?;
    if prior.iter().any(|r| r.metadata.id == id)
        || !metadata.valid(id, digest, projects)
        || serde_json::to_value(&metadata).map_err(|_| invalid())?
            != serde_json::from_str::<serde_json::Value>(raw).map_err(|_| invalid())?
    {
        return Err(invalid());
    }
    Ok(ResolvedReference {
        metadata,
        text: text.to_owned(),
    })
}

async fn resolve_sqlx(
    db: &mut SqliteConnection,
    build_id: &str,
    spec: &SpecificationRevision,
    target: Option<&str>,
) -> std::result::Result<Vec<ResolvedReference>, SqlxRejection> {
    let schema: Option<String> = sqlx::query_scalar(
        "SELECT (SELECT type FROM main.sqlite_schema
                 WHERE name='specify_revision_references' COLLATE NOCASE)",
    )
    .fetch_one(&mut *db)
    .await?;
    #[cfg(test)]
    if schema.is_none() {
        return Ok(Vec::new());
    }
    if schema.as_deref() != Some("table") {
        return Err(SqlxRejection::batch("reference_store_unavailable"));
    }
    if spec.revision == 0
        || !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM build_authorizations b
             JOIN mission_delivery_gate d USING(mission_id,build_id)
             WHERE b.mission_id=? AND b.build_id=? AND b.revision=? AND b.state='ready'
               AND d.spec_revision=b.revision AND d.approved_revision=b.revision)",
        )
        .bind(&spec.mission_id)
        .bind(build_id)
        .bind(spec.revision)
        .fetch_one(&mut *db)
        .await?
    {
        return Err(SqlxRejection::batch("reference_scope_mismatch"));
    }
    let rows = sqlx::query(
        "SELECT ordinal,reference_id,metadata_json,content,sha256
         FROM main.specify_revision_references
         WHERE mission_id=? AND revision=? ORDER BY ordinal LIMIT 9",
    )
    .bind(&spec.mission_id)
    .bind(spec.revision)
    .fetch_all(&mut *db)
    .await?;
    let mut resolved: Vec<ResolvedReference> = Vec::new();
    let mut projects = BTreeSet::new();
    for row in &rows {
        if resolved.is_empty() {
            projects = members_sqlx(db, build_id, spec).await.map_err(|error| {
                let reason = match error {
                    sqlx::Error::RowNotFound => "reference_approval_missing",
                    sqlx::Error::Protocol(_) => "reference_scope_mismatch",
                    _ => "reference_store_unavailable",
                };
                SqlxRejection {
                    error,
                    reason,
                    reference_id: None,
                }
            })?;
            if target.is_some_and(|p| !projects.contains(p)) {
                return Err(SqlxRejection::batch("reference_scope_mismatch"));
            }
        }
        resolved.push(resolve_row_sqlx(row, &resolved, &projects)?);
    }
    if serde_json::to_vec(&resolved)
        .map_err(|_| SqlxRejection::batch("reference_encoding_failed"))?
        .len()
        > MAX_ARRAY
    {
        return Err(SqlxRejection::batch("reference_batch_budget_exceeded"));
    }
    if let Some(project) = target {
        resolved.retain(|r| {
            let audience = &r.metadata.audience_project_ids;
            audience.is_empty() || audience.iter().any(|p| p == project)
        });
    }
    Ok(resolved)
}

// Both isolated consumer suites seed the frozen contract, not a sibling API.
#[cfg(test)]
#[allow(
    dead_code,
    reason = "Only the reference delivery fixtures seed this schema"
)]
pub(crate) mod fixtures {
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS specify_revision_references (
    mission_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    ordinal INTEGER NOT NULL CHECK (ordinal BETWEEN 0 AND 7),
    reference_id TEXT NOT NULL,
    metadata_json TEXT NOT NULL,
    content TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    PRIMARY KEY (mission_id, revision, reference_id),
    UNIQUE (mission_id, revision, ordinal),
    FOREIGN KEY (mission_id, revision)
        REFERENCES specify_revisions (mission_id, revision) ON DELETE CASCADE
);";

    pub(crate) async fn insert_sqlx(
        db: &mut reylo::sqlx::SqliteConnection,
        mission: &str,
        ordinal: usize,
        mut metadata: Value,
        text: &str,
    ) -> Value {
        let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
        if metadata.get("version").is_none() {
            metadata["version"] = json!({"kind":"snapshot","sha256":digest});
        }
        reylo::sqlx::query("INSERT INTO specify_revision_references VALUES(?,1,?,?,?,?,?)")
            .bind(mission)
            .bind(i64::try_from(ordinal).unwrap())
            .bind(metadata["id"].as_str().unwrap())
            .bind(metadata.to_string())
            .bind(text)
            .bind(digest)
            .execute(db)
            .await
            .unwrap();
        metadata["text"] = json!(text);
        metadata
    }
}
