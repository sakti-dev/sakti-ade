// Composition-only fixture: explicit physical IDs, as supplied by a role projection.
import { mount, signal, View } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { ContextPane, type ContextSession } from "../ContextPane";
import { useContextSnapshot } from "../useConversationContext";

function SessionFixture() {
  const one = "02651328-f921-4705-ad69-067e99e76243";
  const two = "e5b5e4bc-a7b9-4dcc-8373-1a4a376eaab4";
  const three = "e43e5719-9704-4589-a0db-e66cfab293f7";
  const child = signal(false);
  const session = (): ContextSession => ({
    title: child() ? "Child" : "Verify",
    conversationId: child() ? three : one,
    // Same local row key on both tabs. It is not a network operation ID.
    turns: [{ id: "review row 1", operationId: child() ? three : one,
      continuationIds: child() ? [] : [two], status: "completed", userText: null, reply: "Done" }],
  });
  const snapshot = useContextSnapshot(session, () => true);
  return (
    <View class="min-h-0 flex-1">
      <ActionButton label="Switch fixture conversation" onPress={() => child.update(active => !active)} />
      <ContextPane session={session()} snapshot={snapshot} enabled={() => true} />
    </View>
  );
}
mount(SessionFixture);
