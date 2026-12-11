import { VERIFY_PROMPT_HEADING } from "../mission/mission-prompts.ts";

export interface ReviewTurnReservation {
  readonly round: number;
  readonly runId?: string | undefined;
  readonly resumeTurnId?: string | undefined;
}

/**
 * A review stays current until the Mission records its verdict by advancing
 * verify_round or leaving In Progress. Match the old first-round IDs and the
 * generated prompt of older later rounds for databases created before metadata.
 */
export const CURRENT_REVIEW_TURNS_SQL = `
  SELECT workspace_id, turn_id, status, review_round, first_prompt, run_id
  FROM (
    SELECT w.id AS workspace_id, t.id AS turn_id, t.status,
      w.verify_round + 1 AS review_round, original.id AS run_id,
      FIRST_VALUE(t.user_text) OVER (PARTITION BY w.id ORDER BY t.seq) AS first_prompt,
      ROW_NUMBER() OVER (PARTITION BY w.id ORDER BY t.seq DESC) AS newest
    FROM workspaces w
    JOIN turns t ON t.workspace_id = w.id
    LEFT JOIN orchestration_runs original ON w.verify_round = 0
      AND original.id = (SELECT id FROM orchestration_runs WHERE mission_workspace_id = w.id
                         ORDER BY created_at DESC, rowid DESC LIMIT 1)
      AND EXISTS (SELECT 1 FROM turns initial WHERE initial.id = 'review:' || original.id
                  AND initial.workspace_id = w.id)
    WHERE w.kind = 'mission' AND w.phase = 'verify' AND w.status = 'in_progress'
      AND (t.verify_round = w.verify_round + 1
        OR (t.verify_round IS NULL AND (
          t.id = 'review:' || original.id OR t.id GLOB 'review:' || original.id || ':*'
          OR (instr(t.user_text, '${VERIFY_PROMPT_HEADING}' || char(10)) = 1
              AND instr(t.user_text, char(10) || 'Review round ' || (w.verify_round + 1) || ' of ') > 0)
        )))
  )
  WHERE newest = 1
`;

export const RESUMABLE_REVIEWS_SQL = `
  SELECT workspace_id, turn_id, review_round, first_prompt, run_id
  FROM (${CURRENT_REVIEW_TURNS_SQL})
  WHERE status IN ('interrupted', 'error', 'completed')
`;
