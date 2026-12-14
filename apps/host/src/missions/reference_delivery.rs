//! Read-only, revision-bound delivery. Shared by Worker and Verify. Never resolve a path or Git ref.
use super::git;
use rusqlite::{Connection, Error, Result, Row, params, types::ValueRef};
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

// Check SQLite storage class and byte length before allocating owned strings.
// In particular, SQLite length(TEXT) would stop at an embedded NUL.
fn bounded<'a>(row: &'a Row<'_>, col: usize, limit: usize) -> Result<&'a str> {
    match row.get_ref(col)? {
        ValueRef::Text(bytes) if bytes.len() <= limit => {
            std::str::from_utf8(bytes).map_err(|_| Error::InvalidQuery)
        }
        _ => Err(Error::InvalidQuery),
    }
}

fn decode<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T> {
    serde_json::from_str(raw).map_err(|_| Error::InvalidQuery)
}

fn members(
    db: &Connection,
    build_id: &str,
    spec: &SpecificationRevision,
) -> Result<BTreeSet<String>> {
    db.query_row(
        "SELECT b.specification,r.origin,r.source_turn_id,r.content
         FROM build_authorizations b JOIN mission_approvals a USING(mission_id)
         JOIN specify_approvals p ON p.mission_id=b.mission_id AND p.revision=b.revision
         JOIN specify_revisions r ON r.mission_id=b.mission_id AND r.revision=b.revision
         WHERE b.mission_id=? AND b.build_id=? AND b.revision=?",
        params![spec.mission_id, build_id, spec.revision],
        |r| {
            let origin = match spec.origin {
                SpecificationOrigin::User => "user",
                SpecificationOrigin::Leader => "leader",
            };
            if decode::<SpecificationRevision>(bounded(r, 0, 128 * 1024)?)? != *spec
                || bounded(r, 1, 6)? != origin
                || r.get::<_, Option<String>>(2)? != spec.source_turn_id
                || decode::<SpecificationContent>(bounded(r, 3, 64 * 1024)?)? != spec.content
            {
                return Err(Error::InvalidQuery);
            }
            Ok(())
        },
    )?;
    let mut stmt = db.prepare(
        "SELECT m.project_id,b.state FROM mission_members m
         LEFT JOIN build_members b ON b.project_id=m.project_id AND b.build_id=?
         WHERE m.mission_id=? LIMIT 9",
    )?;
    let mut rows = stmt.query(params![build_id, spec.mission_id])?;
    let mut projects = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let id = bounded(row, 0, 36)?;
        if bounded(row, 1, 5)? != "ready"
            || !uuid::Uuid::try_parse(id).is_ok_and(|u| {
                u.get_version_num() == 4
                    && u.get_variant() == uuid::Variant::RFC4122
                    && u.to_string() == id
            })
            || !projects.insert(id.to_owned())
        {
            return Err(Error::InvalidQuery);
        }
    }
    let count: usize = db.query_row(
        "SELECT count(*) FROM build_members WHERE build_id=?",
        [build_id],
        |r| r.get(0),
    )?;
    if !(1..=8).contains(&count) || count != projects.len() {
        return Err(Error::InvalidQuery);
    }
    Ok(projects)
}

// Carry the original SQL error to the consumer, but never format it, a
// selection path, or any evidence into an operator diagnostic.
struct Rejection {
    error: Error,
    reason: &'static str,
    reference_id: Option<String>,
}

impl Rejection {
    fn batch(reason: &'static str) -> Self {
        Self {
            error: Error::InvalidQuery,
            reason,
            reference_id: None,
        }
    }
}

impl From<Error> for Rejection {
    fn from(error: Error) -> Self {
        Self {
            error,
            reason: "reference_store_unavailable",
            reference_id: None,
        }
    }
}

fn resolve_row(
    row: &Row<'_>,
    prior: &[ResolvedReference],
    projects: &BTreeSet<String>,
) -> Result<ResolvedReference, Rejection> {
    if prior.len() >= 8 {
        return Err(Rejection::batch("reference_batch_budget_exceeded"));
    }
    let ordinal = row
        .get::<_, usize>(0)
        .map_err(|_| Rejection::batch("reference_order_invalid"))?;
    if ordinal != prior.len() {
        // A gap identifies a missing row, not the ID of the row after it.
        return Err(Rejection::batch(if ordinal > prior.len() {
            "reference_missing"
        } else {
            "reference_order_invalid"
        }));
    }
    // Only the bounded SQLite key can label a row failure. Never emit an
    // unvalidated or conflicting ID from a corrupt metadata document.
    let id = bounded(row, 1, 64)
        .ok()
        .filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
        .ok_or_else(|| Rejection::batch("reference_id_invalid"))?;
    let reject = |reason| Rejection {
        reference_id: Some(id.to_owned()),
        ..Rejection::batch(reason)
    };
    let raw = bounded(row, 2, MAX_ARRAY).map_err(|_| reject("reference_metadata_invalid"))?;
    let text = match row.get_ref(3)? {
        ValueRef::Null => return Err(reject("reference_missing")),
        ValueRef::Text(bytes) if bytes.len() > 16 * 1024 => {
            return Err(reject("reference_budget_exceeded"));
        }
        ValueRef::Text(bytes) => {
            std::str::from_utf8(bytes).map_err(|_| reject("reference_content_invalid"))?
        }
        _ => return Err(reject("reference_content_invalid")),
    };
    if !valid_text(text) {
        return Err(reject("reference_content_invalid"));
    }
    let digest = bounded(row, 4, 64).map_err(|_| reject("reference_digest_invalid"))?;
    if digest != format!("{:x}", Sha256::digest(text.as_bytes())) {
        return Err(reject("reference_digest_mismatch"));
    }
    let invalid = || reject("reference_metadata_invalid");
    let metadata: Metadata = decode(raw).map_err(|_| invalid())?;
    if prior.iter().any(|r| r.metadata.id == id)
        || !metadata.valid(id, digest, projects)
        // Serde also accepts positional structs. Require the exact object shape.
        || serde_json::to_value(&metadata).map_err(|_| invalid())?
            != decode::<serde_json::Value>(raw).map_err(|_| invalid())?
    {
        return Err(invalid());
    }
    Ok(ResolvedReference {
        metadata,
        text: text.to_owned(),
    })
}

/// Caller supplies one SQLite snapshot. None means independent Verify; a
/// Worker always supplies its target slice Project, never the source Project.
pub(crate) fn approved(
    db: &Connection,
    build_id: &str,
    spec: &SpecificationRevision,
    target: Option<&str>,
) -> Result<Vec<ResolvedReference>> {
    resolve(db, build_id, spec, target).map_err(|failure| {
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

fn resolve(
    db: &Connection,
    build_id: &str,
    spec: &SpecificationRevision,
    target: Option<&str>,
) -> Result<Vec<ResolvedReference>, Rejection> {
    let schema: Option<String> = db.query_row(
        "SELECT (SELECT type FROM main.sqlite_schema
                 WHERE name='specify_revision_references' COLLATE NOCASE)",
        [],
        |r| r.get(0),
    )?;
    // Standalone pre-feature fixtures do not run the Services migrations.
    // Never mask an existing but malformed table, view or failed query.
    #[cfg(test)]
    if schema.is_none() {
        return Ok(Vec::new());
    }
    // A stale key must not turn a referenced revision into an apparently
    // empty legacy task by selecting an unrelated revision number.
    if schema.as_deref() != Some("table") {
        return Err(Rejection::batch("reference_store_unavailable"));
    }
    if spec.revision == 0
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM build_authorizations b
             JOIN mission_delivery_gate d USING(mission_id,build_id)
             WHERE b.mission_id=? AND b.build_id=? AND b.revision=? AND b.state='ready'
               AND d.spec_revision=b.revision AND d.approved_revision=b.revision)",
            params![spec.mission_id, build_id, spec.revision],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Rejection::batch("reference_scope_mismatch"));
    }
    let mut stmt = db.prepare(
        "SELECT ordinal,reference_id,metadata_json,content,sha256
         FROM main.specify_revision_references
         WHERE mission_id=? AND revision=? ORDER BY ordinal LIMIT 9",
    )?;
    let mut rows = stmt.query(params![spec.mission_id, spec.revision])?;
    let mut resolved: Vec<ResolvedReference> = Vec::new();
    let mut projects = BTreeSet::new();
    while let Some(row) = rows.next()? {
        if resolved.is_empty() {
            projects = members(db, build_id, spec).map_err(|error| {
                let reason = match error {
                    Error::QueryReturnedNoRows => "reference_approval_missing",
                    Error::InvalidQuery => "reference_scope_mismatch",
                    _ => "reference_store_unavailable",
                };
                Rejection {
                    error,
                    reason,
                    reference_id: None,
                }
            })?;
            if target.is_some_and(|p| !projects.contains(p)) {
                return Err(Rejection::batch("reference_scope_mismatch"));
            }
        }
        resolved.push(resolve_row(row, &resolved, &projects)?);
    }
    // A broken or over-budget revision is not valid for *any* audience.
    if serde_json::to_vec(&resolved)
        .map_err(|_| Rejection::batch("reference_encoding_failed"))?
        .len()
        > MAX_ARRAY
    {
        return Err(Rejection::batch("reference_batch_budget_exceeded"));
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
    use rusqlite::{Connection, params};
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

    pub(crate) fn insert(
        db: &Connection,
        mission: &str,
        ordinal: usize,
        mut metadata: Value,
        text: &str,
    ) -> Value {
        let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
        if metadata.get("version").is_none() {
            metadata["version"] = json!({"kind":"snapshot","sha256":digest});
        }
        db.execute(
            "INSERT INTO specify_revision_references VALUES(?,1,?,?,?,?,?)",
            params![
                mission,
                ordinal,
                metadata["id"].as_str().unwrap(),
                metadata.to_string(),
                text,
                digest,
            ],
        )
        .unwrap();
        metadata["text"] = json!(text);
        metadata
    }
}
