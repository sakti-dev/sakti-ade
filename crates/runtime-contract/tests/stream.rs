use sakti_protocol::{AgentConfiguration, AgentSelection};
use sakti_runtime_contract::{
    DispatchState, RunErrorCode, RunEvent, RunFailure, RunPort, RunPurpose, RunRequest,
};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::{mpsc, watch};

#[tokio::test]
async fn injected_runtime_streams_without_a_provider_and_observes_cancellation() {
    let port: RunPort = Arc::new(|_request, events, mut stop| {
        Box::pin(async move {
            events
                .send(RunEvent::TextDelta("durable partial reply".into()))
                .await
                .unwrap();
            if !*stop.borrow() {
                let _ = stop.changed().await;
            }
            Err(RunFailure {
                code: RunErrorCode::Cancelled,
                dispatch: DispatchState::Dispatched,
            })
        })
    });
    let request = RunRequest {
        attempt_id: "11111111-1111-4111-8111-111111111111".into(),
        selection: AgentSelection {
            configuration: AgentConfiguration {
                agent_id: "pi".into(),
                model: None,
                options: BTreeMap::new(),
            },
            profile_id: None,
        },
        data_dir: "/isolated/data".into(),
        cwd: "/isolated/session".into(),
        purpose: RunPurpose::Specify,
        instructions: "Read-only".into(),
        history: vec![],
        prompt: "Continue".into(),
    };
    let (sender, mut receiver) = mpsc::channel(4);
    let (stop, stopped) = watch::channel(false);
    let running = tokio::spawn(port(request, sender, stopped));
    assert_eq!(
        receiver.recv().await,
        Some(RunEvent::TextDelta("durable partial reply".into()))
    );
    stop.send_replace(true);
    assert_eq!(
        running.await.unwrap(),
        Err(RunFailure {
            code: RunErrorCode::Cancelled,
            dispatch: DispatchState::Dispatched
        })
    );
    assert!(receiver.recv().await.is_none());
}
