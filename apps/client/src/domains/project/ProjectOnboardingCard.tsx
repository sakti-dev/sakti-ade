import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ActionButton } from "~/shared/ui/plan-controls";
import { useProjectOnboarding } from "./hooks/useProjectOnboarding";
import type { Project } from "./projects-api";

export function ProjectOnboardingCard(props: {
  project: Project;
  onOpen: () => void;
  onDismiss: () => void;
}) {
  const { preflight, session } = useProjectOnboarding(props.project.project_id);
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
              label={inProgress() ? "Open onboarding" : "Run onboarding"}
              size="compact"
              onPress={props.onOpen}
            />
          </>
        }
      />
    </If>
  );
}
