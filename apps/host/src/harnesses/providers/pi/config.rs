//! Import declarative model definitions from the Host user's Pi profile.
//! The child receives only the selected model in its private agent directory.
use reqwest::Url;
use sakti_protocol::AgentModel;
use sakti_runtime_contract::RunErrorCode as E;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const LIMIT: u64 = 1024 * 1024;
const KEY_ENV: &str = "SAKTI_PI_CONFIGURED_API_KEY";

pub(crate) struct Model {
    definition: Value,
    key: String,
}

pub(crate) fn model(value: &str) -> Option<(&str, &str)> {
    let (provider, id) = value.split_once('/')?;
    let valid = |s: &str| {
        !s.is_empty()
            && !s.starts_with('-')
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_./:".contains(&c))
    };
    (value.len() <= 256 && valid(provider) && valid(id)).then_some((provider, id))
}

fn source() -> Option<PathBuf> {
    let agent = match env::var_os("PI_CODING_AGENT_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env::var_os("HOME")?).join(".pi/agent"),
    };
    agent.is_absolute().then(|| agent.join("models.json"))
}

fn read(path: &Path) -> Option<Value> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o022 != 0
        || metadata.len() > LIMIT
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIMIT)
        .then(|| serde_json::from_slice(&bytes).ok())
        .flatten()
}

fn credential(value: &str) -> Option<String> {
    let value = value.trim();
    if value.starts_with('!') {
        return None;
    }
    let key = if let Some(reference) = value.strip_prefix('$') {
        let name = reference
            .strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'))
            .unwrap_or(reference);
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        env::var(name).ok()?
    } else {
        value.to_owned()
    };
    (!key.is_empty() && key.len() <= 4096 && !key.chars().any(char::is_control)).then_some(key)
}

fn endpoint(value: &Value) -> Option<&str> {
    let value = value.as_str()?;
    let url = Url::parse(value).ok()?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    (url.host().is_some()
        && (url.scheme() == "https" || (local && url.scheme() == "http"))
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(value)
}

fn headers_absent(value: &Value) -> bool {
    value
        .get("headers")
        .is_none_or(|headers| headers.as_object().is_some_and(Map::is_empty))
}

impl Model {
    pub(crate) fn identity(&self, salt: &str) -> Result<String, E> {
        let source = source()
            .and_then(|p| p.canonicalize().ok())
            .ok_or(E::AuthRequired)?;
        self.identity_at(&source, salt)
    }

    fn identity_at(&self, source: &Path, salt: &str) -> Result<String, E> {
        let mut hash = Sha256::new();
        hash.update(b"sakti.pi.plan.profile.v1");
        hash.update(salt.as_bytes());
        hash.update(source.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(serde_json::to_vec(&self.definition).map_err(|_| E::UnsupportedConfiguration)?);
        hash.update([0]);
        hash.update(self.key.as_bytes());
        Ok(format!("{:x}", hash.finalize()))
    }

    fn from_provider(provider_id: &str, provider: &Value, model: &Value) -> Option<Self> {
        if !headers_absent(provider) || !headers_absent(model) {
            return None;
        }
        let api = model.get("api").unwrap_or(&provider["api"]).as_str()?;
        if !matches!(
            api,
            "openai-completions"
                | "openai-responses"
                | "anthropic-messages"
                | "google-generative-ai"
                | "mistral-conversations"
        ) {
            return None;
        }
        let url = endpoint(model.get("baseUrl").unwrap_or(&provider["baseUrl"]))?;
        let key = credential(
            model
                .get("apiKey")
                .unwrap_or(&provider["apiKey"])
                .as_str()?,
        )?;
        let mut selected = Map::new();
        for field in [
            "id",
            "name",
            "reasoning",
            "input",
            "contextWindow",
            "maxTokens",
            "cost",
            "compat",
            "inputLimits",
            "promptCache",
            "thinkingLevelMap",
        ] {
            if let Some(value) = model.get(field) {
                selected.insert(field.into(), value.clone());
            }
        }
        let mut entry = json!({
            "api": api, "baseUrl": url, "apiKey": format!("${KEY_ENV}"),
            "models": [selected],
        });
        if let Some(compat) = provider.get("compat") {
            entry["compat"] = compat.clone();
        }
        Some(Self {
            definition: json!({"providers": {provider_id: entry}}),
            key,
        })
    }

    pub(crate) fn configure(
        self,
        agent: &Path,
        command: &mut tokio::process::Command,
    ) -> Result<String, E> {
        let bytes =
            serde_json::to_vec(&self.definition).map_err(|_| E::UnsupportedConfiguration)?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(agent.join("models.json"))
            .and_then(|mut file| file.write_all(&bytes))
            .map_err(|_| E::Unavailable)?;
        command.env(KEY_ENV, &self.key);
        Ok(self.key)
    }
}

fn select(config: &Value, provider_id: &str, id: &str) -> Result<Option<Model>, E> {
    let provider = &config["providers"][provider_id];
    let Some(models) = provider["models"].as_array() else {
        return Ok(None);
    };
    let mut matches = models.iter().filter(|model| model["id"] == id);
    let Some(model) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Err(E::UnsupportedConfiguration);
    }
    Model::from_provider(provider_id, provider, model)
        .map(Some)
        .ok_or(E::UnsupportedConfiguration)
}

pub(crate) fn configured(provider: &str, id: &str) -> Result<Option<Model>, E> {
    let Some(config) = source().and_then(|path| read(&path)) else {
        return Ok(None);
    };
    select(&config, provider, id)
}

pub(crate) fn inventory() -> Vec<AgentModel> {
    let Some(config) = source().and_then(|path| read(&path)) else {
        return vec![];
    };
    let Some(providers) = config["providers"].as_object() else {
        return vec![];
    };
    providers
        .iter()
        .filter_map(|(name, provider)| Some((name, provider["models"].as_array()?)))
        .flat_map(|(name, values)| values.iter().map(move |value| (name, value)))
        .filter_map(|(provider, value)| {
            let id = value["id"].as_str()?;
            let model_id = format!("{provider}/{id}");
            if model(&model_id) != Some((provider, id))
                || !matches!(select(&config, provider, id), Ok(Some(_)))
            {
                return None;
            }
            let name = value["name"].as_str().filter(|name| {
                !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
            });
            Some(AgentModel {
                name: name.unwrap_or(&model_id).to_owned(),
                model_id,
            })
        })
        .take(256)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Value {
        json!({"providers":{"kei":{
            "api":"openai-completions", "baseUrl":"https://example.test/v1",
            "apiKey":"example_key", "compat":{"supportsStore":false},
            "models":[{"id":"glm-5.3-flash","maxTokens":2048},{"id":"other"}],
        }}})
    }

    #[test]
    fn selected_model_has_a_single_provider_and_keeps_its_key_out_of_the_file() {
        let model = select(&config(), "kei", "glm-5.3-flash").unwrap().unwrap();
        assert_eq!(model.key, "example_key");
        assert!(!model.definition.to_string().contains("example_key"));
        assert_eq!(
            model.definition["providers"]["kei"]["apiKey"],
            "$SAKTI_PI_CONFIGURED_API_KEY"
        );
        assert_eq!(
            model.definition["providers"]["kei"]["models"],
            json!([{"id":"glm-5.3-flash","maxTokens":2048}])
        );
        assert!(select(&config(), "kei", "missing").unwrap().is_none());
    }

    #[test]
    fn selected_model_rejects_command_credentials_insecure_urls_and_duplicate_ids() {
        for (field, value) in [
            ("apiKey", json!("!credential command")),
            ("baseUrl", json!("http://remote.example.test/v1")),
            ("headers", json!({"Authorization":"value"})),
            (
                "models",
                json!([{"id":"glm-5.3-flash"},{"id":"glm-5.3-flash"}]),
            ),
        ] {
            let mut config = config();
            config["providers"]["kei"][field] = value;
            assert!(matches!(
                select(&config, "kei", "glm-5.3-flash"),
                Err(E::UnsupportedConfiguration)
            ));
        }
    }

    #[test]
    fn profile_identity_changes_when_only_the_key_changes() {
        let mut config = config();
        let original = select(&config, "kei", "glm-5.3-flash").unwrap().unwrap();
        config["providers"]["kei"]["apiKey"] = json!("rotated_example_key");
        let rotated = select(&config, "kei", "glm-5.3-flash").unwrap().unwrap();
        assert_eq!(original.definition, rotated.definition);
        let path = Path::new("/example/pi/models.json");
        assert_ne!(
            original.identity_at(path, "worker:attempt").unwrap(),
            rotated.identity_at(path, "worker:attempt").unwrap()
        );
    }
}
