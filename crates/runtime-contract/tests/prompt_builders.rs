use sakti_runtime_contract::prompts::{
    self, CaptainRepositoryContext, LeaderDeliveryContext, SpecifyContext, VerifyTools,
};

const SKILLS: &str =
    "\n\nRequired Project skills, loaded by Sakti.\n{\"name\":\"review-checklist\"}\n";
const TOOLS: &str = "Code Mode via sakti_codemode: call read and codedb.context.";
const SPECIFY: SpecifyContext<'static> = SpecifyContext {
    approved_brief: r#"{"objective":"Record successful sign-ins"}"#,
    projects: r#"[{"project_id":"api"}]"#,
    draft: "null",
    references: "[]",
};
const BUILD: LeaderDeliveryContext<'static> = LeaderDeliveryContext {
    mission_id: "audit-events",
    projects: r#"[{"project_id":"api"}]"#,
    delivery: r#"{"phase":"build"}"#,
    specification: r#"{"revision":1,"objective":"Record successful sign-ins"}"#,
    graph: r#"[{"slice_id":"add-audit-events"}]"#,
    review: "null",
    merged: "[]",
};

fn examples() -> Vec<(&'static str, String)> {
    let specify = prompts::leader_specify_turn(&SPECIFY, SKILLS);
    let specify = prompts::leader_specify_runtime(&specify, TOOLS).unwrap();
    let build = prompts::leader_build_turn(&BUILD);
    let build = prompts::leader_delivery_runtime(&build, TOOLS).unwrap();
    vec![
        (
            "captain",
            prompts::captain_repository_turn(
                Some(CaptainRepositoryContext {
                    selected_projects: &r#"["api"]"#,
                    repository_evidence: &r#"[{"path":"src/auth.rs"}]"#,
                }),
                "",
            ),
        ),
        (
            "onboarding",
            format!(
                "{}\n\n--- User message ---\n\n{}",
                prompts::onboarding_codemode_turn(
                    &prompts::onboarding_turn(r#"["review-checklist"]"#),
                    TOOLS
                ),
                prompts::onboarding_kickoff()
            ),
        ),
        (
            "leader-specify",
            format!(
                "{}\n\n--- Turn context ---\n\n{}",
                specify.standing, specify.context
            ),
        ),
        (
            "leader-build",
            format!(
                "{}\n\n--- Turn context ---\n\n{}\n\n--- Build graph request ---\n\n{}",
                build.standing,
                build.context,
                prompts::leader_build_graph_request("build-1")
            ),
        ),
        (
            "worker-resume",
            prompts::worker_resume(prompts::worker_task(&r#"{"title":"Add audit event"}"#)),
        ),
        (
            "verify-follow-up",
            prompts::verify_candidate(VerifyTools::CodeMode, true, SKILLS),
        ),
        (
            "explore",
            prompts::explore_subagent(&r#"[{"path":"src/auth.rs"}]"#),
        ),
    ]
}

#[test]
fn the_named_builders_render_the_reviewable_examples() {
    for (name, actual) in examples() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/prompt-fixtures")
            .join(format!("{name}.md"));
        if std::env::var_os("SAKTI_UPDATE_PROMPT_FIXTURES").is_some() {
            std::fs::write(&path, format!("{actual}\n")).unwrap();
        }
        let expected = std::fs::read_to_string(&path).unwrap();
        assert_eq!(format!("{actual}\n"), expected, "{}", path.display());
    }
}

#[test]
fn runtime_sections_keep_role_context_and_tool_guide_distinct() {
    let specify = prompts::leader_specify_turn(&SPECIFY, "");
    let specify = prompts::leader_specify_runtime(&specify, TOOLS).unwrap();
    assert!(specify.standing.ends_with(TOOLS));
    assert!(
        specify
            .standing
            .contains("Write one specification for all three execution modes")
    );
    assert!(
        !specify
            .standing
            .contains("Plan all three previews from the same deliverables")
    );
    assert!(!specify.standing.contains(SPECIFY.approved_brief));
    assert!(specify.context.contains(SPECIFY.approved_brief));
    assert!(specify.workflow.is_empty());

    assert!(prompts::tools::leader::SPECIFY_SUBMIT.contains("modes.coverage.max"));
    assert!(
        prompts::tools::leader::ORCHESTRATION_LAUNCH
            .contains("approved mode, steps and saved coverage")
    );

    let delivery = prompts::leader_build_turn(&BUILD);
    let delivery = prompts::leader_delivery_runtime(&delivery, TOOLS).unwrap();
    assert!(
        delivery
            .standing
            .contains("Use only the phase-specific Host bindings")
    );
    assert!(!delivery.standing.contains("This turn is discussion-only"));
    assert!(delivery.context.starts_with("Mission: audit-events\n"));
    assert!(prompts::leader_specify_runtime("missing evidence boundary", TOOLS).is_none());
}

#[test]
fn verify_only_requests_json_on_routes_without_a_verdict_tool() {
    let code = prompts::verify_candidate(VerifyTools::CodeMode, false, "");
    let legacy = prompts::verify_candidate(VerifyTools::PinnedReaderAndVerdict, false, "");
    let snapshot = prompts::verify_candidate(VerifyTools::PinnedReader, false, "");
    let evidence = prompts::verify_candidate(VerifyTools::EvidenceOnly, false, "");
    for prompt in [&code, &legacy] {
        assert!(!prompt.contains("Return the verdict as one JSON object"));
    }
    for prompt in [&snapshot, &evidence] {
        assert!(
            prompt
                .ends_with("Return the verdict as one JSON object, without any surrounding prose.")
        );
    }
}
