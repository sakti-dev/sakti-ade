use super::Slot;
use serde::{
    Deserialize, Serialize,
    de::{self, MapAccess, Visitor},
};
use std::fmt;

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AuthStatus {
    #[default]
    NotChecked,
    Verified,
    Rejected,
    Unavailable,
}

#[derive(Serialize)]
pub(super) struct CredentialList {
    pub credentials: Vec<CredentialStatus>,
}

#[derive(Serialize)]
pub(super) struct CredentialStatus {
    agent_id: &'static str,
    provider_id: &'static str,
    storage: &'static str,
    configured: Option<bool>,
    auth_status: AuthStatus,
}

impl Slot {
    pub(super) fn status(self, configured: bool, auth: AuthStatus) -> CredentialStatus {
        let managed = self.field.is_some();
        CredentialStatus {
            agent_id: self.agent,
            provider_id: self.provider,
            storage: if managed { "managed" } else { "external" },
            configured: managed.then_some(configured),
            auth_status: if managed && configured {
                auth
            } else {
                AuthStatus::NotChecked
            },
        }
    }
}

// Never derive Debug or Serialize for incoming values. A map visitor rejects
// positional arrays as well as repeated (even escaped) or unknown members.
pub(super) struct SaveCredential {
    pub api_key: String,
}

struct OneKey<'a>(&'a str);

impl<'de> Visitor<'de> for OneKey<'_> {
    type Value = SaveCredential;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("one credential field")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        if map.next_key::<String>()?.as_deref() != Some(self.0) {
            return Err(de::Error::custom("invalid field"));
        }
        let api_key = map.next_value::<String>()?;
        if !(1..=4096).contains(&api_key.len())
            || !api_key.bytes().all(|b| b.is_ascii_graphic())
            || map.next_key::<de::IgnoredAny>()?.is_some()
        {
            return Err(de::Error::custom("invalid credential"));
        }
        Ok(SaveCredential { api_key })
    }
}

impl<'de> Deserialize<'de> for SaveCredential {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_map(OneKey("api_key"))
    }
}

pub(super) fn private_key(bytes: &[u8], field: &str) -> Option<String> {
    use serde::Deserializer;
    let mut d = serde_json::Deserializer::from_slice(bytes);
    let value = d.deserialize_map(OneKey(field)).ok()?;
    d.end().ok()?;
    Some(value.api_key)
}
