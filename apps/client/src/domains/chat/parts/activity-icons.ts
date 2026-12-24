type ActivityColor =
  | "activity-files"
  | "activity-git"
  | "activity-search"
  | "activity-project"
  | "activity-workflow"
  | "activity-timeline"
  | "muted-foreground";
type ActivityGlyph = readonly [ActivityColor, string];

const fallback: ActivityGlyph = [
  "activity-timeline",
  '<path d="M8 3h8l5 5v8l-5 5H8l-5-5V8Zm2 6a2 2 0 0 1 4 0c0 2-2 2-2 4m0 3h.01"/>',
];

const icons = new Map<string, ActivityGlyph>([
  ["read", ["activity-files", '<path d="M5 3h9l5 5v13H5zM14 3v5h5M8 12h8m-8 4h8"/>']],
  ["ls", ["activity-files", '<path d="M3 6h6l2 2h10v11H3zM7 12h9m-9 3h9"/>']],
  [
    "find",
    [
      "activity-files",
      '<path d="M3 5h6l2 2h8v4M3 5v14h9"/><circle cx="16" cy="16" r="3"/><path d="m18 18 3 3"/>',
    ],
  ],
  [
    "grep",
    [
      "activity-files",
      '<path d="M3 5h13M3 9h9M3 13h6M3 17h5"/><circle cx="15" cy="14" r="3"/><path d="m17 16 3 3"/>',
    ],
  ],
  ["edit", ["activity-files", '<path d="m5 17-1 3 3-1L20 6l-2-2Z M15 7l2 2"/>']],
  ["write", ["activity-files", '<path d="M4 3h8l4 4M4 3v18h10M16 3v5h3v4m-4 5h6m-3-3v6"/>']],
  ["move", ["activity-files", '<path d="M3 5h8l2 2h5v4M3 5v13h7m3-2h8m-3-3 3 3-3 3"/>']],
  ["rm", ["activity-files", '<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13m-8 4v5m4-5v5"/>']],
  ["bash", ["activity-files", '<path d="M3 4h18v16H3zM7 8l3 3-3 3m6 0h4"/>']],
  ["manage_script", ["activity-files", '<path d="M3 4h18v16H3zM9 8l7 4-7 4Z"/>']],
  ["git_status", ["activity-git", '<path d="M3 4h18v16H3zM7 8h3m-3 4h7m-7 4h5m5 0h1"/>']],
  ["git_diff", ["activity-git", '<path d="M12 4v16M3 8h5m-5 8h5m-2-2v4m9-10h6m-3-3v6m-3 5h6"/>']],
  [
    "git_log",
    [
      "activity-git",
      '<path d="M5 5v14m4-13h11m-11 6h9m-9 6h11"/><circle cx="5" cy="6" r="1.5"/><circle cx="5" cy="12" r="1.5"/><circle cx="5" cy="18" r="1.5"/>',
    ],
  ],
  [
    "git_show",
    [
      "activity-git",
      '<path d="M4 12s3-6 8-6 8 6 8 6-3 6-8 6-8-6-8-6Z"/><circle cx="12" cy="12" r="2"/>',
    ],
  ],
  [
    "git_branches",
    [
      "activity-git",
      '<path d="M6 6v12m12-12v2a4 4 0 0 1-4 4H6"/><circle cx="6" cy="5" r="2"/><circle cx="6" cy="19" r="2"/><circle cx="18" cy="5" r="2"/>',
    ],
  ],
  [
    "codedb_context",
    ["activity-search", '<path d="M4 8V4h4m8 0h4v4M4 16v4h4m12-4v4h-4M8 8h8v8H8z"/>'],
  ],
  ["codedb_explain", ["activity-search", '<path d="M4 5h16v11h-7l-5 4v-4H4zM9 9h6m-6 3h4"/>']],
  [
    "codedb_callpath",
    [
      "activity-search",
      '<path d="M5 7h9a4 4 0 0 1 0 8h-4m2-2-2 2 2 2"/><circle cx="4" cy="7" r="2"/>',
    ],
  ],
  ["codedb_list_dir", ["activity-search", '<path d="M3 6h6l2 2h10v11H3zM8 12v4m0-2h3m-3 2h6"/>']],
  ["codedb_status", ["activity-search", '<path d="M4 12h4l2-5 4 10 2-5h4"/>']],
  [
    "codedb_search",
    [
      "activity-search",
      '<path d="m8 5-4 3 4 3m4-6 4 3-4 3"/><circle cx="15" cy="15" r="3"/><path d="m17 17 3 3"/>',
    ],
  ],
  [
    "codedb_symbol",
    [
      "activity-search",
      '<path d="M9 4H7l-2 3v3l-2 2 2 2v3l2 3h2m6-16h2l2 3v3l2 2-2 2v3l-2 3h-2"/>',
    ],
  ],
  ["codedb_callers", ["activity-search", '<path d="M4 6h5l5 6h6M4 18h5l5-6m3-3 3 3-3 3"/>']],
  [
    "codedb_outline",
    ["activity-search", '<path d="M5 3h9l5 5v13H5zM14 3v5h5M8 11h3m-3 3h8m-6 3h6"/>'],
  ],
  [
    "codedb_read",
    ["activity-search", '<path d="M5 3h9l5 5v13H5zM14 3v5h5M8 13l2-2m-2 2 2 2m6-2-2-2m2 2-2 2"/>'],
  ],
  [
    "web_search",
    [
      "activity-search",
      '<path d="M12 3a9 9 0 0 0 0 18m0-18a9 9 0 0 1 9 9m-9-9c-4 4-4 12 0 18m0-18c2 2 3 5 3 7M3 10h16"/><circle cx="17" cy="16" r="3"/><path d="m19 18 2 2"/>',
    ],
  ],
  ["project_list", ["activity-project", '<path d="M3 5h6l2 2h9v4M3 5v13h6m3-7h8m-8 4h8m-8 4h8"/>']],
  ["project_open", ["activity-project", '<path d="M3 4h6l2 3h9v3M3 4v15h15l3-8H6l-3 8Z"/>']],
  ["project_init", ["activity-project", '<path d="M3 6h6l2 2h10v11H3zM9 13h6m-3-3v6"/>']],
  ["project_clone", ["activity-project", '<path d="M3 5h6l2 2h8v3M3 5v12h8m2-5h8v8h-8z"/>']],
  ["project_register", ["activity-project", '<path d="M3 6h6l2 2h10v11H3zm8 13 3 3 5-5"/>']],
  [
    "create_mission",
    ["activity-project", '<path d="M12 3v18M3 12h18m-4-5 2 2m-14 6 2 2m0-10-2 2m14 6-2 2"/>'],
  ],
  [
    "list_missions",
    ["activity-project", '<path d="M7 4h10v4H7zM7 6H4v14h16V6h-3M8 12h8m-8 4h8"/>'],
  ],
  ["get_mission", ["activity-project", '<path d="M4 4h16v16H4zM8 8h8m-8 4h8m-8 4h5"/>']],
  [
    "read_skill",
    [
      "activity-project",
      '<path d="M3 6c3-2 6-2 9 1 3-3 6-3 9-1v13c-3-2-6-2-9 0-3-2-6-2-9 0zm9 1v12"/>',
    ],
  ],
  [
    "subagent",
    [
      "activity-workflow",
      '<path d="M12 4v4M5 17v-4h14v4m-7-5v5"/><circle cx="12" cy="4" r="2"/><circle cx="5" cy="19" r="2"/><circle cx="12" cy="19" r="2"/><circle cx="19" cy="19" r="2"/>',
    ],
  ],
  [
    "propose_references",
    [
      "activity-workflow",
      '<path d="m10 8 3-3a4 4 0 0 1 6 6l-3 3m-2 2-3 3a4 4 0 0 1-6-6l3-3m1 5 6-6"/>',
    ],
  ],
  [
    "propose_specification",
    ["activity-workflow", '<path d="M5 3h9l5 5v13H5zM14 3v5h5M8 9h3m-3 5h7m-7 3h7"/>'],
  ],
  [
    "request_build_approval",
    ["activity-workflow", '<path d="m12 3 8 4v5c0 4-4 7-8 9-4-2-8-5-8-9V7z M12 8v4m0 4h.1"/>'],
  ],
  [
    "propose_rework_slices",
    [
      "activity-workflow",
      '<path d="M4 5h6v6H4zm0 9h6v6H4zm10-6h6m-3-3 3 3-3 3m-3 5h6m-3-3 3 3-3 3"/>',
    ],
  ],
  [
    "report_scope_hold",
    ["activity-workflow", '<path d="M8 3h8l5 5v8l-5 5H8l-5-5V8zM10 8v8m4-8v8"/>'],
  ],
  [
    "propose_leader_adjustment",
    ["activity-workflow", '<path d="M4 6h16M4 12h16M4 18h16m-9-15v6m4 0v6m-6 0v6"/>'],
  ],
  [
    "orchestration_status",
    ["activity-workflow", '<path d="M4 4h6v6H4zm10 10h6v6h-6zm-10 0h6v6H4zm3-4v4m0 3h7"/>'],
  ],
  [
    "message_worker",
    ["activity-workflow", '<path d="M3 5h18v12H10l-5 4v-4H3zM8 11h8m-3-3 3 3-3 3"/>'],
  ],
  [
    "manage_work_slice",
    ["activity-workflow", '<path d="M4 4h6v16H4zm10 0h6v6h-6zm0 10h6v6h-6z"/>'],
  ],
  [
    "launch_workers",
    [
      "activity-workflow",
      '<path d="M5 19l3-5m2-2 7-8h3v3l-8 7m-2-2-4-1 4-4 4 1m-2 6 1 4 4-4-1-4"/>',
    ],
  ],
  ["retry_build_preparation", ["activity-workflow", '<path d="M5 10a7 7 0 1 1 1 7M5 5v5h5"/>']],
  ["update_todos", ["activity-workflow", '<path d="m4 7 2 2 3-4m-5 9 2 2 3-4m3-5h8m-8 7h8"/>']],
  [
    "message_leader",
    ["activity-workflow", '<path d="M4 5h16v12h-7l-5 4v-4H4zM12 14V8m-3 3 3-3 3 3"/>'],
  ],
  [
    "complete_task",
    ["activity-workflow", '<path d="M7 4h10v4H7zM7 6H4v14h16V6h-3m-9 8 3 3 5-6"/>'],
  ],
  [
    "commit_existing_changes",
    ["activity-workflow", '<path d="M3 12h5m8 0h5"/><circle cx="12" cy="12" r="4"/>'],
  ],
  ["onboarding_ready", ["activity-workflow", '<path d="M4 4h16v16H4zm4 8 3 3 5-6"/>']],
  [
    "submit_verdict",
    ["activity-workflow", '<path d="M12 3v16m-5 1h10M4 6h16m-13 0-4 8h8zm10 0-4 8h8z"/>'],
  ],
  [
    "submit_worker_recovery_advice",
    ["activity-workflow", '<path d="M5 12a7 7 0 1 0 7-7m-7 2v5h5m0 2 2 2 4-4"/>'],
  ],
  [
    "sakti_codemode",
    [
      "activity-timeline",
      '<path d="M5 8v8m7-8v8m7-8v2a2 2 0 0 1-2 2H5"/><circle cx="5" cy="6" r="2"/><circle cx="12" cy="6" r="2"/><circle cx="19" cy="6" r="2"/><circle cx="5" cy="18" r="2"/><circle cx="12" cy="18" r="2"/>',
    ],
  ],
  [
    "thought",
    [
      "activity-timeline",
      '<path d="M12 18V6a3 3 0 0 0-6 0 4 4 0 0 0-2 7 3 3 0 0 0 3 5 3 3 0 0 0 5 0 3 3 0 0 0 5 0 3 3 0 0 0 3-5 4 4 0 0 0-2-7 3 3 0 0 0-6 0"/>',
    ],
  ],
  [
    "permission",
    ["activity-timeline", '<path d="m12 3 8 4v5c0 4-4 7-8 9-4-2-8-5-8-9V7zM9 12l2 2 4-4"/>'],
  ],
  [
    "work",
    ["muted-foreground", '<path d="m14 6 4 4m-2-7 5 5-3 3-2-1-8 8 1 2-2 2-4-4 2-2 2 1 8-8-1-2z"/>'],
  ],
]);

const aliases = new Map([
  ["codemode", "sakti_codemode"],
  ["thinking", "thought"],
  ["explore", "subagent"],
  ["delegate_subagent", "subagent"],
  ["command", "bash"],
  ["run_tests", "bash"],
  ["search", "find"],
  ["inspect_project", "read"],
  ["get_verify_findings", "read"],
  ["read_review_file", "read"],
  ["read_explore_file", "read"],
  ["find_explore_files", "find"],
  ["propose_repair_slices", "propose_rework_slices"],
  ["tool_search", "find"],
  // Canonical dotted Code Mode names (preserving legacy underscore keys above for persisted receipts)
  ["hashline_edit", "edit"],
  ["apply_patch", "edit"],
  ["web_fetch", "web_search"],
  ["codedb.context", "codedb_context"],
  ["codedb.explain", "codedb_explain"],
  ["codedb.callpath", "codedb_callpath"],
  ["codedb.symbol", "codedb_symbol"],
  ["codedb.callers", "codedb_callers"],
  ["codedb.outline", "codedb_outline"],
  ["git.status", "git_status"],
  ["git.diff", "git_diff"],
  ["git.log", "git_log"],
  ["git.show", "git_show"],
  ["git.branches", "git_branches"],
  ["project.list", "project_list"],
  ["project.open", "project_open"],
  ["project.init", "project_init"],
  ["project.clone", "project_clone"],
  ["project.register", "project_register"],
  ["mission.propose", "create_mission"],
  ["mission.list", "list_missions"],
  ["mission.get", "get_mission"],
  ["skill.read", "read_skill"],
  ["skill.list", "read_skill"],
  ["subagent.run", "subagent"],
  ["onboarding.commit_existing_changes", "commit_existing_changes"],
  ["onboarding.main_status", "git_status"],
  ["onboarding.ready", "onboarding_ready"],
  ["specify.propose_references", "propose_references"],
  ["specify.propose", "propose_specification"],
  ["specify.submit", "request_build_approval"],
  ["build.request_approval", "request_build_approval"],
  ["build.retry_preparation", "retry_build_preparation"],
  ["orchestration.launch", "launch_workers"],
  ["orchestration.status", "orchestration_status"],
  ["worker.message", "message_worker"],
  ["worker.update_todos", "update_todos"],
  ["worker.message_leader", "message_leader"],
  ["worker.complete", "complete_task"],
  ["work_slice.manage", "manage_work_slice"],
  ["work_slice.propose_rework", "propose_rework_slices"],
  ["work_slice.report_scope_hold", "report_scope_hold"],
  ["work_slice.propose_adjustment", "propose_leader_adjustment"],
  ["script.manage", "manage_script"],
  ["verify.commit", "git_show"],
  ["verify.diff", "git_diff"],
  ["verify.submit_verdict", "submit_verdict"],
  ["assessment.submit_merge_candidate", "submit_verdict"],
  ["assessment.submit_worker_recovery_advice", "submit_worker_recovery_advice"],
]);

export function resolveActivityIcon(name?: string | null, kind?: string) {
  const key = name || kind || "";
  return icons.get(aliases.get(key) ?? key) ?? fallback;
}
