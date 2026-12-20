import type { PermissionMode } from "~/contracts/permission-mode";
import { Text } from "nsh";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ActionButton } from "~/shared/ui/plan-controls";
import { useProjectOnboarding } from "./hooks/useProjectOnboarding";
import type { Project } from "./projects-api";

export function ProjectOnboardingCard(props: {
  project: Project;
  permissionMode: PermissionMode;
  onOpen: (missionId: string) => void;
  onDismiss: () => void;
}) {
  const { current, preflight, session, busy, issue, submit, start } = useProjectOnboarding({
    projectId: props.project.project_id,
  });
  async function open() {
    if (busy()) return;
    const permissionMode = props.permissionMode;
    const id =
      current()?.mission_id ??
      (await submit({ action: "prepare", permission_mode: permissionMode }));
    if (!id) return;
    if (preflight()?.changes?.entries.length === 0) {
      const started = await start(false, permissionMode);
      if (!started && !session()) return;
    }
    props.onOpen(id);
  }
  const needsSetup = () => {
    const status = preflight();
    return status && (!status.has_agents || !status.has_config);
  };
  const inProgress = () => {
    const state = session()?.state;
    return state && state !== "done";
  };
  return (
    <If when={needsSetup() || inProgress()}>
      <TransitionCard
        title="Project onboarding"
        eyebrow={props.project.name}
        description="Set up your project for Sakti. Create or update AGENTS.md to guide coding agents, configure project scripts, and choose workflow skills. You’ll review the draft before Sakti saves it."
        actions={
          <>
            <ActionButton
              label="Dismiss"
              variant="secondary"
              size="compact"
              onPress={props.onDismiss}
            />
            <ActionButton
              label={current()?.mission_id ? "Open onboarding" : "Run onboarding"}
              size="compact"
              disabled={busy()}
              onPress={() => void open()}
            />
          </>
        }
      >
        <If when={issue()}>
          <Text class="text-xs text-destructive" accessibilityLiveRegion="polite">
            {issue()}
          </Text>
        </If>
      </TransitionCard>
    </If>
  );
}
