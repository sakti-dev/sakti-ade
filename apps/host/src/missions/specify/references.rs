//! Explicit, revision-scoped evidence. Only capture touches a checkout. Replays,
//! previews, approvals and subsequent drafts read the same immutable SQLite rows.
use super::{INVALID, LARGE, ResultOf, STORE, Specify, context, store};
use crate::{builds::git, projects};
use reylo::sqlx::{self, Row as _, SqliteConnection};
use sakti_protocol::{
    Mission, ProjectSpecification, SpecificationContent, SpecificationRevision, VerificationCheck,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
use tokio::task::spawn_blocking;

const COUNT: usize = 8;
const TEXT_BYTES: usize = 16 * 1024;
const ARRAY_BYTES: usize = 32 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Draft {
    pub request_id: String,
    pub expected_revision: u32,
    pub content: SpecificationContent,
    pub references: Vec<Selection>,
}

// One typed staging slot for the whole proposal. A content-only change keeps the
// last saved document set, an explicit empty list clears it, and a reference-only
// change keeps the last saved Specification body. Both parts are saved together.
#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Proposal {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    markdown: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    projects: Option<Vec<ProjectSpecification>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verification_check: Option<VerificationCheck>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    references: Option<Vec<Selection>>,
}

impl Proposal {
    // Absent means inherit; only a present body may replace the document sections.
    // Reject an update that would change nothing and bound every field before I/O.
    fn check(&self) -> ResultOf<()> {
        if self.markdown.is_none()
            && self.projects.is_none()
            && self.verification_check.is_none()
            && self.references.is_none()
        {
            return Err(INVALID);
        }
        if self.markdown.is_none() && (self.projects.is_some() || self.verification_check.is_some())
        {
            return Err(INVALID);
        }
        if self.markdown.as_ref().is_some_and(|m| m.len() > 48 * 1024)
            || self.projects.as_ref().is_some_and(|projects| {
                projects.len() > 8 || projects.iter().any(|p| p.markdown.len() > 16 * 1024)
            })
            || self
                .verification_check
                .as_ref()
                .is_some_and(|check| !check.is_valid())
        {
            return Err(LARGE);
        }
        for project in self.projects.iter().flatten() {
            context::uuid(&project.project_id)?;
        }
        Ok(())
    }
}

fn proposal(args: &serde_json::Value) -> ResultOf<Proposal> {
    let parsed: Proposal = serde_json::from_value(args.clone()).map_err(|_| INVALID)?;
    if serde_json::to_value(&parsed)? != *args {
        return Err(INVALID);
    }
    parsed.check()?;
    Ok(parsed)
}

// The binding never needs a checkout or a second copy of the reference policy:
// parse the exact tool arguments here and re-check SQLite at capture time.
pub(crate) fn parse_proposal(args: &serde_json::Value) -> Result<Proposal, String> {
    proposal(args).map_err(|error| error.code().to_owned())
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Selection {
    id: String,
    source: Source,
    purpose: Purpose,
    audience_project_ids: Vec<String>,
    input: Input,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Input {
    Git { commit: String },
    Worktree,
    Text { text: String },
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    Project { project_id: String, path: String },
    Mission { name: String },
}

#[derive(Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    AcceptanceCriteria,
    ImplementationPlan,
    Context,
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Version {
    Git { commit: String },
    Snapshot { sha256: String },
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Metadata {
    id: String,
    source: Source,
    purpose: Purpose,
    audience_project_ids: Vec<String>,
    version: Version,
}

#[derive(Serialize, PartialEq, Eq)]
pub(super) struct Resolved {
    #[serde(flatten)]
    metadata: Metadata,
    text: String,
}

#[derive(Serialize)]
pub(super) struct Preview {
    pub specification: SpecificationRevision,
    references: Vec<Resolved>,
}

// Match the sensitive-name checks in projects/git.rs and Verify, without
// applying discovery exclusions to explicitly selected docs such as .agents/.
fn component(name: &str) -> bool {
    if name.trim().is_empty()
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let name = lower.as_str();
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let local = matches!(
        ext,
        "ini" | "cfg" | "conf" | "json" | "jsonc" | "toml" | "yaml" | "yml" | "properties"
    ) && (name.starts_with("config.")
        || name.starts_with("settings.")
        || name.starts_with("appsettings.")
        || name.contains(".local."));
    !local
        && !matches!(
            name,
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
                | ".git-credentials"
                | ".gitconfig"
                | ".docker"
                | ".pypirc"
                | ".kube"
                | ".azure"
                | "config"
                | "auth.json"
        )
        && !name.starts_with(".env")
        && !name.starts_with("id_")
        && !name.contains("credential")
        && !name.contains("secret")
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

fn valid_commit(commit: &str) -> bool {
    git::oid(commit) && commit.bytes().any(|b| b != b'0')
}

fn validate(
    id: &str,
    source: &Source,
    purpose: Purpose,
    audience: &[String],
    members: &BTreeSet<String>,
) -> ResultOf<()> {
    if !(1..=64).contains(&id.len())
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || (purpose == Purpose::AcceptanceCriteria && !audience.is_empty())
        || audience.len() > members.len()
        || audience.iter().any(|id| !members.contains(id))
        || audience.iter().collect::<BTreeSet<_>>().len() != audience.len()
    {
        return Err(INVALID);
    }
    match source {
        Source::Project { project_id, path }
            if members.contains(project_id)
                && path.len() <= 512
                && path.split('/').all(component) =>
        {
            Ok(())
        }
        Source::Mission { name } if name.len() <= 128 && component(name) => Ok(()),
        _ => Err(INVALID),
    }
}

fn check_text(text: &str) -> ResultOf<()> {
    if text.len() > TEXT_BYTES {
        return Err(LARGE);
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        || text
            .lines()
            .any(|line| line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----"))
    {
        return Err(INVALID);
    }
    Ok(())
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn budget(items: &[Resolved]) -> ResultOf<()> {
    if serde_json::to_vec(items)?.len() > ARRAY_BYTES {
        return Err(LARGE);
    }
    Ok(())
}

pub(super) fn validate_members(ids: BTreeSet<String>) -> ResultOf<BTreeSet<String>> {
    if !(1..=8).contains(&ids.len())
        || ids
            .iter()
            .any(|id| context::uuid(id).ok().as_ref() != Some(id))
    {
        return Err(STORE);
    }
    Ok(ids)
}

#[derive(PartialEq, Eq)]
struct Registration {
    root: PathBuf,
    common: PathBuf,
}

async fn registration_sqlx(db: &mut SqliteConnection, id: &str) -> ResultOf<Registration> {
    let (root, common): (String, String) =
        sqlx::query_as("SELECT root_path,common_dir FROM projects WHERE project_id=?")
            .bind(id)
            .fetch_optional(db)
            .await?
            .ok_or(INVALID)?;
    Ok(Registration {
        root: root.into(),
        common: common.into(),
    })
}

pub(crate) async fn max_parallel_blocker(
    db: &mut SqliteConnection,
    mission: &Mission,
    revision: u32,
    stop: &git::Stop,
) -> ResultOf<Option<&'static str>> {
    let content = store::revision_sqlx(db, &mission.mission_id, revision)
        .await?
        .content;
    let location = if content.verification_check.is_some()
        && let [project] = mission.projects.as_slice()
        && let Ok(registration) = registration_sqlx(db, &project.project_id).await
    {
        git::location(registration.root, stop)
            .await
            .ok()
            .filter(|location| location.common == registration.common)
    } else {
        None
    };
    Ok(
        git::contract_freeze_readiness(&content, &mission.projects, location.as_ref(), stop)
            .await
            .err(),
    )
}

async fn preflight(
    db: &mut SqliteConnection,
    m: &Mission,
    expected: u32,
    references: Option<&[Selection]>,
) -> ResultOf<BTreeMap<String, Registration>> {
    store::check_expected_sqlx(db, &m.mission_id, expected).await?;
    let ids =
        sqlx::query_scalar("SELECT project_id FROM mission_members WHERE mission_id=? LIMIT 9")
            .bind(&m.mission_id)
            .fetch_all(&mut *db)
            .await?;
    let approved = validate_members(ids.into_iter().collect())?;
    if m.projects
        .iter()
        .map(|p| p.project_id.clone())
        .collect::<BTreeSet<_>>()
        != approved
    {
        return Err(STORE);
    }
    let Some(items) = references else {
        return Ok(BTreeMap::new());
    };
    if items.len() > COUNT {
        return Err(LARGE);
    }
    validate_items(items, &approved)?;
    let mut locations = BTreeMap::new();
    for item in items {
        if let Source::Project { project_id, .. } = &item.source {
            locations.insert(project_id.clone(), registration_sqlx(db, project_id).await?);
        }
    }
    Ok(locations)
}

fn validate_items(items: &[Selection], approved: &BTreeSet<String>) -> ResultOf<()> {
    let mut ids = BTreeSet::new();
    if items.len() > COUNT {
        return Err(LARGE);
    }
    for item in items {
        if !ids.insert(&item.id) {
            return Err(INVALID);
        }
        validate(
            &item.id,
            &item.source,
            item.purpose,
            &item.audience_project_ids,
            approved,
        )?;
        match (&item.source, &item.input) {
            (Source::Mission { .. }, Input::Text { text }) => check_text(text)?,
            (Source::Project { .. }, Input::Git { commit }) if valid_commit(commit) => {}
            (Source::Project { .. }, Input::Worktree) => {}
            _ => return Err(INVALID),
        }
    }
    Ok(())
}

// One proposal carries the Specification body, its Project appendices, and the
// complete document selection. Missing parts inherit the last saved revision;
// the approved objective is the only body available for the first revision.
// The model never supplies a Mission, revision, or request id.
pub(super) async fn capture_proposal(
    service: &Specify,
    mission: Mission,
    turn: &sakti_protocol::MissionTurn,
    expected: u32,
    staged: Proposal,
) -> ResultOf<Captured> {
    // Re-validate the typed draft so a stale clone cannot bypass the wire check.
    let proposal = proposal(&serde_json::to_value(&staged)?)?;
    service.writable_hint(&mission).await?;
    let id = mission.mission_id.clone();
    let turn_id = turn.turn_id.clone();
    let selection = turn.selection.clone();
    let prior = service
        .read_sqlx(async move |db| {
            store::check_leader(db, &id, &turn_id, &selection, expected).await?;
            store::check_expected_sqlx(db, &id, expected).await?;
            if expected == 0 {
                return Ok(None);
            }
            Ok(Some(store::revision_sqlx(db, &id, expected).await?.content))
        })
        .await?;
    let mut content = match proposal.markdown {
        Some(markdown) => {
            let projects = proposal
                .projects
                .or_else(|| prior.as_ref().map(|prior| prior.projects.clone()))
                .unwrap_or_default();
            let verification_check = proposal.verification_check.or_else(|| {
                prior
                    .as_ref()
                    .and_then(|prior| prior.verification_check.clone())
            });
            SpecificationContent {
                markdown,
                projects,
                verification_check,
            }
        }
        None => prior.unwrap_or_else(|| SpecificationContent {
            markdown: mission.brief.objective.clone(),
            projects: Vec::new(),
            verification_check: None,
        }),
    };
    context::validate_content(&mut content)?;
    context::scope(&content, &mission)?;
    capture(service, mission, expected, content, proposal.references).await
}

pub(super) struct Captured {
    expected: u32,
    content: SpecificationContent,
    // None inherits the previous revision's documents inside the same write.
    references: Option<Vec<Resolved>>,
    locations: BTreeMap<String, Registration>,
}

pub(super) async fn capture(
    s: &Specify,
    m: Mission,
    expected: u32,
    content: SpecificationContent,
    references: Option<Vec<Selection>>,
) -> ResultOf<Captured> {
    let (content, references, locations) = s
        .read_sqlx(async move |db| {
            let locations = preflight(db, &m, expected, references.as_deref()).await?;
            Ok((content, references, locations))
        })
        .await?;
    // Both database snapshots end before checkout I/O. Pin directory handles
    // once per Project so multiple selected paths share the same identity.
    let pins = spawn_blocking(move || {
        locations
            .into_iter()
            .map(|(id, location)| Ok((id, Checkout::open(location)?)))
            .collect::<ResultOf<BTreeMap<_, _>>>()
    })
    .await
    .map_err(|_| STORE)??;
    let resolved = match references {
        Some(items) => {
            let mut references = Vec::new();
            for item in items {
                let (text, commit) = match (&item.source, item.input) {
                    (Source::Mission { .. }, Input::Text { text }) => (text, None),
                    (Source::Project { project_id, path }, Input::Worktree) => {
                        let root = pins.get(project_id).ok_or(STORE)?.root.try_clone()?;
                        let path = path.clone();
                        let text = spawn_blocking(move || worktree(&root, &path))
                            .await
                            .map_err(|_| STORE)??;
                        (text, None)
                    }
                    (Source::Project { project_id, path }, Input::Git { commit }) => {
                        let checkout = pins.get(project_id).ok_or(STORE)?;
                        (checkout.blob(&commit, path).await?, Some(commit))
                    }
                    _ => return Err(INVALID),
                };
                check_text(&text)?;
                let version = match commit {
                    Some(commit) => Version::Git { commit },
                    None => Version::Snapshot {
                        sha256: digest(&text),
                    },
                };
                references.push(Resolved {
                    metadata: Metadata {
                        id: item.id,
                        source: item.source,
                        purpose: item.purpose,
                        audience_project_ids: item.audience_project_ids,
                        version,
                    },
                    text,
                });
            }
            budget(&references)?;
            Some(references)
        }
        None => None,
    };
    let locations = spawn_blocking(move || {
        pins.into_iter()
            .map(|(id, checkout)| {
                checkout.verify()?;
                Ok((id, checkout.location))
            })
            .collect::<ResultOf<BTreeMap<_, _>>>()
    })
    .await
    .map_err(|_| STORE)??;
    Ok(Captured {
        expected,
        content,
        references: resolved,
        locations,
    })
}

impl Captured {
    pub(super) async fn save(
        self,
        db: &mut SqliteConnection,
        op: &store::Op,
    ) -> ResultOf<(bool, Preview)> {
        let (created, specification) =
            store::insert_revision_sqlx(db, op, self.expected, &self.content).await?;
        let preview = self
            .persist(db, &op.mission, created, specification)
            .await?;
        Ok((created, preview))
    }

    pub(super) async fn save_leader(
        self,
        db: &mut SqliteConnection,
        mission: &str,
        turn: &str,
        selection: &sakti_protocol::AgentSelection,
    ) -> ResultOf<(SpecificationRevision, String)> {
        store::check_leader(db, mission, turn, selection, self.expected).await?;
        let specification =
            store::append_revision(db, mission, self.expected, &self.content, Some(turn)).await?;
        let preview = self.persist(db, mission, true, specification).await?;
        let sources: Vec<_> = preview
            .references
            .iter()
            .map(|item| &item.metadata.source)
            .collect();
        // Report the authoritative outcome: the exact revision and what it attached.
        let notice = format!(
            "\n\nHost: Specification revision {} saved for human review (not approved) with {} attached document(s). Sources (JSON): {}",
            preview.specification.revision,
            preview.references.len(),
            serde_json::to_string(&sources)?
        );
        Ok((preview.specification, notice))
    }

    async fn persist(
        self,
        db: &mut SqliteConnection,
        mission: &str,
        created: bool,
        specification: SpecificationRevision,
    ) -> ResultOf<Preview> {
        if created {
            for (id, location) in self.locations {
                if registration_sqlx(db, &id).await? != location {
                    return Err(STORE);
                }
            }
            match &self.references {
                Some(items) => {
                    for (ordinal, item) in items.iter().enumerate() {
                        let ordinal = i64::try_from(ordinal).map_err(|_| STORE)?;
                        let change = sqlx::query(INSERT_REFERENCE)
                            .bind(&specification.mission_id)
                            .bind(specification.revision)
                            .bind(ordinal)
                            .bind(&item.metadata.id)
                            .bind(serde_json::to_string(&item.metadata)?)
                            .bind(&item.text)
                            .bind(digest(&item.text))
                            .execute(&mut *db)
                            .await?;
                        if change.rows_affected() != 1 {
                            return Err(STORE);
                        }
                    }
                }
                // Same transaction as the new body: the next revision cannot
                // reference a different document set.
                None if self.expected != 0 => {
                    inherit_sqlx(db, mission, self.expected, specification.revision).await?;
                }
                None => {}
            }
        }
        let references = load_sqlx(db, &specification.mission_id, specification.revision).await?;
        if created
            && let Some(items) = &self.references
            && items != &references
        {
            return Err(STORE);
        }
        Ok(Preview {
            specification,
            references,
        })
    }
}

const INSERT_REFERENCE: &str = "INSERT INTO specify_revision_references
     (mission_id,revision,ordinal,reference_id,metadata_json,content,sha256) VALUES(?,?,?,?,?,?,?)";

pub(super) async fn replay(db: &mut SqliteConnection, op: &store::Op) -> ResultOf<Option<Preview>> {
    let Some(specification) = store::replay_revision_sqlx(db, op).await? else {
        return Ok(None);
    };
    let references = load_sqlx(db, &op.mission, specification.revision).await?;
    Ok(Some(Preview {
        specification,
        references,
    }))
}

const INHERIT: &str = "INSERT INTO specify_revision_references
         (mission_id,revision,ordinal,reference_id,metadata_json,content,sha256)
         SELECT mission_id,?3,ordinal,reference_id,metadata_json,content,sha256
         FROM specify_revision_references WHERE mission_id=?1 AND revision=?2 ORDER BY ordinal";

pub(super) async fn inherit_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
    prior: u32,
    next: u32,
) -> ResultOf<()> {
    let references = load_sqlx(db, mission, prior).await?;
    if !references.is_empty() {
        let result = sqlx::query(INHERIT)
            .bind(mission)
            .bind(prior)
            .bind(next)
            .execute(db)
            .await?;
        if result.rows_affected() != references.len() as u64 {
            return Err(STORE);
        }
    }
    Ok(())
}

pub(super) async fn load_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
    revision: u32,
) -> ResultOf<Vec<Resolved>> {
    // Reject oversized values and invalid storage classes before they leave SQLite.
    let rows = sqlx::query(
        "SELECT ordinal,
                CASE WHEN typeof(reference_id)='text' AND length(CAST(reference_id AS BLOB))<=64 THEN reference_id END,
                CASE WHEN typeof(metadata_json)='text' AND length(CAST(metadata_json AS BLOB))<=?3 THEN metadata_json END,
                CASE WHEN typeof(content)='text' AND length(CAST(content AS BLOB))<=?4 THEN content END,
                CASE WHEN typeof(sha256)='text' AND length(CAST(sha256 AS BLOB))<=64 THEN sha256 END
         FROM specify_revision_references WHERE mission_id=?1 AND revision=?2
         ORDER BY ordinal LIMIT 9",
    )
    .bind(mission)
    .bind(revision)
    .bind(ARRAY_BYTES as i64)
    .bind(TEXT_BYTES as i64)
    .fetch_all(&mut *db)
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let approved =
        sqlx::query_scalar("SELECT project_id FROM mission_members WHERE mission_id=? LIMIT 9")
            .bind(mission)
            .fetch_all(&mut *db)
            .await?;
    let approved = validate_members(approved.into_iter().collect())?;
    let mut references = Vec::new();
    for row in rows {
        let ordinal = usize::try_from(row.try_get::<i64, _>(0)?).map_err(|_| STORE)?;
        let required = |column| row.try_get::<Option<&str>, _>(column)?.ok_or(STORE);
        let reference = parse_reference(
            ordinal,
            required(1)?,
            required(2)?,
            required(3)?,
            required(4)?,
            &references,
            &approved,
        )?;
        references.push(reference);
    }
    budget(&references).map_err(|_| STORE)?;
    Ok(references)
}

fn parse_reference(
    ordinal: usize,
    id: &str,
    raw: &str,
    text: &str,
    stored_hash: &str,
    prior: &[Resolved],
    approved: &BTreeSet<String>,
) -> ResultOf<Resolved> {
    if prior.len() >= COUNT
        || ordinal != prior.len()
        || raw.len() > ARRAY_BYTES
        || check_text(text).is_err()
    {
        return Err(STORE);
    }
    let metadata: Metadata = serde_json::from_str(raw)?;
    let hash = digest(text);
    if metadata.id != id
        || hash != stored_hash
        || prior.iter().any(|row| row.metadata.id == id)
        || serde_json::to_value(&metadata)? != serde_json::from_str::<serde_json::Value>(raw)?
    {
        return Err(STORE);
    }
    validate(
        &metadata.id,
        &metadata.source,
        metadata.purpose,
        &metadata.audience_project_ids,
        approved,
    )
    .map_err(|_| STORE)?;
    match &metadata.version {
        Version::Snapshot { sha256 } if sha256 == &hash => {}
        Version::Git { commit }
            if matches!(&metadata.source, Source::Project { .. }) && valid_commit(commit) => {}
        _ => return Err(STORE),
    }
    Ok(Resolved {
        metadata,
        text: text.to_owned(),
    })
}

fn descriptor(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

fn directory(path: &Path) -> ResultOf<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| INVALID)
}

struct Checkout {
    location: Registration,
    root: File,
    common: File,
    width: usize,
}

impl Checkout {
    fn open(location: Registration) -> ResultOf<Self> {
        let mut checkout = Self {
            root: directory(&location.root)?,
            common: directory(&location.common)?,
            location,
            width: 0,
        };
        checkout.width = checkout.verify()?;
        Ok(checkout)
    }

    // Same canonical registration check as services::project_location, plus
    // identity checks on both directory handles across the bounded reads.
    fn verify(&self) -> ResultOf<usize> {
        for (file, path) in [
            (&self.root, &self.location.root),
            (&self.common, &self.location.common),
        ] {
            let live = fs::symlink_metadata(path).map_err(|_| INVALID)?;
            let pinned = file.metadata()?;
            if !live.is_dir()
                || (live.dev(), live.ino()) != (pinned.dev(), pinned.ino())
                || descriptor(file).canonicalize().map_err(|_| INVALID)? != *path
            {
                return Err(INVALID);
            }
        }
        let actual = projects::git::checkout(&self.location.root).map_err(|_| INVALID)?;
        if actual.root != self.location.root || actual.common_dir != self.location.common {
            return Err(INVALID);
        }
        Ok(actual.commit.len())
    }

    async fn blob(&self, commit: &str, path: &str) -> ResultOf<String> {
        // Use the pinned *common* directory as cwd, not a discoverable checkout.
        // The Build helper scrubs Git overrides, disables replacement objects,
        // bounds stdout and reaps the child. Never search a repo-relative PATH.
        let search = std::env::var_os("PATH").ok_or(INVALID)?;
        if commit.len() != self.width
            || std::env::split_paths(&search).any(|dir| !dir.is_absolute())
        {
            return Err(INVALID);
        }
        let dir = descriptor(&self.common);
        let (_keep, stop) = tokio::sync::watch::channel(false);
        let kind = git::text(
            &dir,
            &["--git-dir=.", "--no-lazy-fetch", "cat-file", "-t", commit],
            &stop,
        )
        .await
        .map_err(|_| INVALID)?;
        if kind != "commit" {
            return Err(INVALID);
        }
        let record = git::run(
            &dir,
            &[
                "--git-dir=.",
                "--no-lazy-fetch",
                "--literal-pathspecs",
                "ls-tree",
                "--full-tree",
                "-z",
                "-l",
                commit,
                "--",
                path,
            ],
            &stop,
        )
        .await
        .map_err(|_| INVALID)?;
        let (header, found) = std::str::from_utf8(&record)
            .ok()
            .and_then(|record| record.strip_suffix('\0'))
            .and_then(|record| record.split_once('\t'))
            .ok_or(INVALID)?;
        let mut fields = header.split_ascii_whitespace();
        if found != path
            || !matches!(fields.next(), Some("100644" | "100755"))
            || fields.next() != Some("blob")
        {
            return Err(INVALID);
        }
        let oid = fields.next().ok_or(INVALID)?;
        let size = fields
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or(INVALID)?;
        if fields.next().is_some() || !git::oid(oid) || oid.len() != self.width {
            return Err(INVALID);
        }
        if size > TEXT_BYTES {
            return Err(LARGE);
        }
        // Raw object only. No checkout fallback, filters, textconv or rev:path.
        let bytes = git::run(
            &dir,
            &["--git-dir=.", "--no-lazy-fetch", "cat-file", "blob", oid],
            &stop,
        )
        .await
        .map_err(|_| INVALID)?;
        if bytes.len() != size {
            return Err(INVALID);
        }
        String::from_utf8(bytes).map_err(|_| INVALID)
    }
}

// As in the CodeDB projection, resolve beneath a pinned directory in a single
// kernel walk. Pin with O_PATH first: even a device or FIFO is never read-opened.
fn worktree(root: &File, path: &str) -> ResultOf<String> {
    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let name = CString::new(path).map_err(|_| INVALID)?;
    let how = How {
        flags: (libc::O_PATH | libc::O_CLOEXEC) as u64,
        mode: 0,
        // RESOLVE_BENEATH | NO_SYMLINKS | NO_MAGICLINKS | NO_XDEV
        resolve: 0x08 | 0x04 | 0x02 | 0x01,
    };
    // SAFETY: live directory fd, NUL-terminated path, open_how v0 layout.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            name.as_ptr(),
            &raw const how,
            size_of::<How>(),
        )
    };
    if fd < 0 {
        return Err(INVALID);
    }
    // SAFETY: openat2 returned a new descriptor, transferred exactly once.
    let pin = unsafe { File::from_raw_fd(fd as i32) };
    let before = pin.metadata()?;
    if !before.is_file() || before.nlink() != 1 || before.mode() & 0o444 == 0 {
        return Err(INVALID);
    }
    if before.len() > TEXT_BYTES as u64 {
        return Err(LARGE);
    }
    let mut bytes = Vec::new();
    File::open(descriptor(&pin))
        .map_err(|_| INVALID)?
        .take(before.len() + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    let after = pin.metadata()?;
    if bytes.len() as u64 != before.len()
        || before.len() != after.len()
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
    {
        return Err(INVALID);
    }
    String::from_utf8(bytes).map_err(|_| INVALID)
}
