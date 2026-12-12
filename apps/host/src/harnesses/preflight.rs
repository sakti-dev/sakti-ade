use super::{
    Harnesses, catalog_view::Observation, disk, launch, providers, registry::Record, session,
};
use sakti_protocol::{AgentAvailability, AgentDescriptor, AgentProbe, AgentProbeStatus as S};
use sakti_runtime_contract::RunErrorCode as E;
use std::path::Path;

impl Harnesses {
    fn record(&self, r: &Record, path: &Path, descriptor: AgentDescriptor) -> Result<(), String> {
        let fingerprint = Observation::fingerprint(path).ok_or("store_unavailable")?;
        let p = self
            .0
            .root
            .join("harnesses")
            .join(r.key())
            .join("probe.json");
        disk::json(
            &p,
            &Observation {
                executable: path.to_owned(),
                fingerprint,
                descriptor,
            },
        )
        .map_err(|_| "store_unavailable".into())
    }
    pub(super) async fn probe(&self, r: &'static Record) -> Result<AgentProbe, String> {
        let h = self.clone();
        let lease = h.lease().map_err(|_| "store_unavailable")?;
        // The HTTP observer may disappear; owning the child in a supervised job guarantees cleanup.
        tokio::spawn(async move {
            let _lease = lease;
            let cwd = h.workspace()?;
            let mut status = S::Unavailable;
            let mut negotiated = None;
            let mut restricted = None;
            for path in launch::candidates(&h.0.root, r).into_iter().take(5) {
                let result = session::exchange(
                    &h.0.root,
                    &cwd,
                    r,
                    &path,
                    None,
                    h.0.stop.subscribe(),
                    h.0.stop.subscribe(),
                )
                .await;
                match result {
                    Ok(v) => {
                        h.record(r, &path, v.descriptor.clone())?;
                        return Ok(AgentProbe {
                            agent_id: r.key().into(),
                            status: S::Ready,
                            protocol_version: Some(1),
                            sign_in_hint: None,
                            catalog: Some(v.descriptor),
                        });
                    }
                    Err(f) => {
                        status = match f.code {
                            E::AuthRequired => S::AuthRequired,
                            E::PolicyUnsupported => S::PolicyUnsupported,
                            E::Unavailable => S::Unavailable,
                            E::Cancelled => return Err("store_unavailable".into()),
                            _ => S::Incompatible,
                        };
                        negotiated = matches!(status, S::PolicyUnsupported).then_some(1);
                        if matches!(status, S::PolicyUnsupported | S::AuthRequired) {
                            let d = AgentDescriptor {
                                agent_id: r.key().into(),
                                name: r.name.clone(),
                                availability: if status == S::PolicyUnsupported {
                                    AgentAvailability::Unsupported
                                } else {
                                    AgentAvailability::Unavailable
                                },
                                models: vec![],
                                options: vec![],
                            };
                            if status == S::AuthRequired {
                                h.record(r, &path, d)?;
                                restricted = None;
                                break;
                            }
                            restricted = Some((path.clone(), d));
                            continue;
                        }
                        let p = h.0.root.join("harnesses").join(r.key()).join("probe.json");
                        if p.exists() {
                            std::fs::remove_file(p).map_err(|_| "store_unavailable")?;
                        }
                    }
                }
            }
            if let Some((path, d)) = restricted {
                h.record(r, &path, d)?;
                status = S::PolicyUnsupported;
                negotiated = Some(1);
            }
            Ok(AgentProbe {
                agent_id: r.key().into(),
                status,
                protocol_version: negotiated,
                sign_in_hint: (status == S::AuthRequired)
                    .then(|| providers::sign_in(r.key()).into()),
                catalog: None,
            })
        })
        .await
        .map_err(|_| "store_unavailable".to_string())?
    }
}
