import { Scroll, Text, View } from "nsh";
import { Button } from "nsh/base";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { ActionButton } from "~/shared/ui/plan-controls";
import type { Reference, ReferenceScope } from "./references";

const purposeLabel = {
  acceptance_criteria: "Acceptance criteria",
  implementation_plan: "Implementation plan",
  context: "Context",
};

function referencePath(reference: Reference) {
  return reference.source.kind === "project" ? reference.source.path : reference.source.name;
}

function referenceTitle(reference: Reference, scope: ReferenceScope) {
  const { source } = reference;
  if (source.kind === "mission") return source.name;
  const project = scope.projects.find(({ project_id }) => project_id === source.project_id);
  return (project?.name ?? "Project") + " / " + source.path;
}

function ReferenceDocument(props: {
  reference: Reference;
  scope: ReferenceScope;
  revision: number;
}) {
  const path = () => referencePath(props.reference);
  return (
    <Scroll class="min-h-0 flex-1">
      <View class="w-full max-w-[890px] self-center gap-3 p-4">
        <Text class="text-sm font-semibold text-foreground">
          {referenceTitle(props.reference, props.scope)}
        </Text>
        <Text class="text-xs text-muted-foreground">
          {purposeLabel[props.reference.purpose] + " · Specification revision " + props.revision}
        </Text>
        <If
          when={/\.(md|markdown|mdx)$/i.test(path())}
          else={
            <View selectable>
              <Text class="font-mono text-sm text-foreground">{props.reference.text}</Text>
            </View>
          }
        >
          <ChatMarkdown markdown={props.reference.text} streaming={false} />
        </If>
      </View>
    </Scroll>
  );
}

export function SpecificationDocuments(props: {
  revision: number;
  scope: ReferenceScope | null;
  references?: readonly Reference[];
  failed: boolean;
  onOpenSpecification?: () => void;
  onOpenDocument?: (document: ChatDocument) => void;
  onRetry?: () => void;
  referenceNamespace?: string;
}) {
  function open(reference: Reference) {
    const scope = props.scope;
    if (!scope) return;
    const revision = props.revision;
    const title = referenceTitle(reference, scope);
    props.onOpenDocument?.({
      id:
        (props.referenceNamespace ?? "specification-reference") +
        ":" +
        revision +
        ":" +
        reference.id,
      title,
      description: title + " · revision " + revision,
      render: () => <ReferenceDocument reference={reference} scope={scope} revision={revision} />,
    });
  }
  return (
    <View class="gap-1">
      <If when={props.onOpenSpecification}>
        {(open) => (
          <View class="items-start">
            <ActionButton
              size="compact"
              variant="secondary"
              label="Open specification"
              onPress={open()}
            />
          </View>
        )}
      </If>
      <If when={props.onOpenDocument && props.scope && props.revision}>
        <Each of={props.references ?? []} key={(item) => item.id}>
          {(item) => (
            <Button
              class="min-h-8 items-start justify-center rounded-md px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
              onPress={() => open(item())}
            >
              <Text class="text-sm text-foreground">{referenceTitle(item(), props.scope!)}</Text>
              <Text class="text-xs text-muted-foreground">{purposeLabel[item().purpose]}</Text>
            </Button>
          )}
        </Each>
        <If when={!props.references}>
          <Text class="text-xs text-muted-foreground">
            {props.failed ? "Could not load specification files." : "Loading specification files…"}
          </Text>
        </If>
        <If when={props.failed && !!props.onRetry}>
          <View class="items-start">
            <ActionButton
              size="compact"
              variant="secondary"
              label="Retry loading specification files"
              onPress={() => props.onRetry?.()}
            />
          </View>
        </If>
      </If>
    </View>
  );
}
