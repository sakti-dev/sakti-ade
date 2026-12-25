import { Scroll, Text, View, type JSX } from "nsh";
import { Button } from "nsh/base";
import type { VerificationCheckSnapshot } from "~/contracts/specify";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ActivityIcon } from "~/domains/chat/parts/ActivityIcon";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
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

type DocumentsProps = {
  revision: number;
  scope: ReferenceScope | null;
  references?: readonly Reference[];
  failed: boolean;
  onOpenSpecification?: () => void;
  onOpenDocument?: (document: ChatDocument) => void;
  onRetry?: () => void;
  referenceNamespace?: string;
  cardRows?: boolean;
  testID?: string;
};

function DocumentRow(props: { name: string; project?: string; onPress: () => void }) {
  return (
    <Button
      accessibilityLabel={props.project ? props.project + " / " + props.name : props.name}
      class="min-h-8 min-w-0 flex-row items-center gap-2 rounded-md px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
      onPress={props.onPress}
    >
      <ActivityIcon name="read" />
      <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{props.name}</Text>
      <If when={props.project}>
        <Text class="text-xs text-muted-foreground">{props.project}</Text>
      </If>
      <DisclosureChevron />
    </Button>
  );
}

export function VerificationCheckDocument(props: {
  mission: string;
  revision: number;
  snapshot: VerificationCheckSnapshot;
  onOpenDocument: (document: ChatDocument) => void;
}) {
  return (
    <DocumentRow
      name={props.snapshot.path}
      project="Verification check"
      onPress={() => {
        const { mission, revision, snapshot } = props;
        props.onOpenDocument({
          id: ["verification-check", mission, revision, snapshot.sha256].join(":"),
          title: snapshot.path,
          description: "Verification check · Revision " + revision,
          render: () => (
            <Scroll class="min-h-0 flex-1">
              <View class="w-full max-w-[890px] self-center gap-3 p-4">
                <Text class="text-sm font-semibold text-foreground">{snapshot.path}</Text>
                <Text class="text-xs text-muted-foreground">
                  {"Mission worktree · Revision " + revision}
                </Text>
                <View selectable>
                  <Text class="font-mono text-sm text-foreground">{snapshot.text}</Text>
                </View>
              </View>
            </Scroll>
          ),
        });
      }}
    />
  );
}

export function SpecificationCard(
  props: DocumentsProps & { title: string; headerAction?: JSX.Element },
) {
  return (
    <TransitionCard
      title={props.title}
      icon={<ActivityIcon name="read" />}
      meta={"Revision " + props.revision}
      headerAction={props.headerAction}
    >
      <SpecificationDocuments
        revision={props.revision}
        scope={props.scope}
        references={props.references}
        failed={props.failed}
        onOpenSpecification={props.onOpenSpecification}
        onOpenDocument={props.onOpenDocument}
        onRetry={props.onRetry}
        referenceNamespace={props.referenceNamespace}
        testID={props.testID}
        cardRows
      />
    </TransitionCard>
  );
}

export function SpecificationDocuments(props: DocumentsProps) {
  const projectName = (reference: Reference) => {
    const source = reference.source;
    if (source.kind === "project")
      return (
        props.scope?.projects.find(({ project_id }) => project_id === source.project_id)?.name ??
        "Project"
      );
  };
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
    <View class={props.cardRows ? "min-w-0" : "gap-1"} testID={props.testID}>
      <If when={props.onOpenSpecification}>
        {(open) =>
          props.cardRows ? (
            <DocumentRow name="Specification" onPress={open()} />
          ) : (
            <View class="items-start">
              <ActionButton
                size="compact"
                variant="secondary"
                label="Open specification"
                onPress={open()}
              />
            </View>
          )
        }
      </If>
      <If when={props.onOpenDocument && props.scope && props.revision}>
        <Each of={props.references ?? []} key={(item) => item.id}>
          {(item) =>
            props.cardRows ? (
              <DocumentRow
                name={referencePath(item())}
                project={projectName(item())}
                onPress={() => open(item())}
              />
            ) : (
              <Button
                class="min-h-8 items-start justify-center rounded-md px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                onPress={() => open(item())}
              >
                <Text class="text-sm text-foreground">{referenceTitle(item(), props.scope!)}</Text>
                <Text class="text-xs text-muted-foreground">{purposeLabel[item().purpose]}</Text>
              </Button>
            )
          }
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
