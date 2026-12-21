// Local Host HTTP v1. IDs are canonical lowercase UUID v4s; eligibility is Host-owned.
export interface RecoveryTarget {
  scope: "onboarding" | "captain" | "leader" | "worker" | "verify" | "subagent" | "assessment";
  // Opaque logical target, not necessarily the enclosing Mission or a navigation ID.
  mission_id: string;
  attempt_id: string;
}

export interface RecoveryItem extends RecoveryTarget {
  title: string;
  state: "resumable" | "blocked";
  reason: string | null;
}

export interface WorkspaceRecovery {
  items: RecoveryItem[];
}

export interface ResumeAll {
  request_id: string;
  items: RecoveryTarget[];
}

export interface RecoveryResult extends RecoveryTarget {
  outcome: "resumed" | "blocked" | "stale";
  reason: string | null;
}

export interface RecoveryReceipt {
  request_id: string;
  results: RecoveryResult[];
}

export interface RecoveryError {
  message: string;
}
