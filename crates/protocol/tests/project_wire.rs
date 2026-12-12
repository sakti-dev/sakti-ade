use sakti_protocol::{
    PROJECTS_PATH, Project, ProjectHttpError, ProjectHttpErrorCode, ProjectSnapshot,
    RegisterProject,
};
use serde_json::{json, to_value};

#[test]
fn registry_routes_and_payloads_are_stable() {
    assert_eq!(PROJECTS_PATH, "/v1/projects");
    let registration = RegisterProject {
        path: "/work/Repo One/src".into(),
    };
    let request = json!({"path":"/work/Repo One/src"});
    assert_eq!(to_value(&registration).unwrap(), request);
    assert_eq!(
        serde_json::from_value::<RegisterProject>(request).unwrap(),
        registration
    );

    let dto = json!({
        "project_id":"e2cf15d2-fe02-41b3-8dbc-220fe9362009",
        "name":"Repo One","root_path":"/work/Repo One"
    });
    let project: Project = serde_json::from_value(dto.clone()).unwrap();
    assert_eq!(to_value(&project).unwrap(), dto);
    let empty = ProjectSnapshot { projects: vec![] };
    assert_eq!(to_value(empty).unwrap(), json!({"projects":[]}));
    let snapshot = ProjectSnapshot {
        projects: vec![project],
    };
    assert_eq!(to_value(snapshot).unwrap(), json!({"projects":[dto]}));
}

#[test]
fn registry_errors_never_contain_git_output() {
    use ProjectHttpErrorCode::*;
    for (code, name) in [
        (InvalidRequest, "invalid_request"),
        (InvalidCheckout, "invalid_checkout"),
        (StoreUnavailable, "store_unavailable"),
    ] {
        let error = ProjectHttpError { code };
        let expected = json!({"code":name});
        assert_eq!(to_value(error).unwrap(), expected);
        assert_eq!(
            serde_json::from_value::<ProjectHttpError>(expected).unwrap(),
            error
        );
    }
}
