import { Text, View } from "nsh";
import { Input } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import type { AgentSelection, Brief, ProjectBase, ProjectRef, ProposalInput } from "./wire";

export function selectionLabel(s: AgentSelection | null, compact = false) {
  if (!s) return "No Leader selected";
  const c = s.configuration;
  if (compact) return c.model ?? c.agent_id;
  const options = Object.entries(c.options).map(([k, v]) => k + "=" + v);
  return [
    c.agent_id,
    c.model ?? "runtime default model",
    ...options,
    s.profile_id ? "profile " + s.profile_id : "no profile",
  ].join(" · ");
}
export function Review(props: { brief: Brief; projects: ProjectBase[]; compact?: boolean }) {
  return (
    <View class="gap-2">
      <If when={!props.compact}>
        <Text class="text-base font-semibold text-foreground">{props.brief.title}</Text>
      </If>
      <Text class="text-sm text-foreground">{props.brief.objective}</Text>
      <Text class="text-sm text-muted-foreground">Constraints</Text>
      <Text class="text-sm text-foreground">{props.brief.constraints.join("\n") || "None"}</Text>
      <Text class="text-sm text-muted-foreground">Acceptance criteria</Text>
      <Text class="text-sm text-foreground">{props.brief.acceptance_criteria.join("\n")}</Text>
      <Text class="text-sm text-muted-foreground">Exploration evidence</Text>
      <Text class="text-sm text-foreground">
        {props.compact && props.brief.exploration_ids.length
          ? String(props.brief.exploration_ids.length) + " linked"
          : props.brief.exploration_ids.join("\n") || "None linked"}
      </Text>
      <Text class="text-sm text-muted-foreground">Reviewed repositories</Text>
      <Each of={props.projects} key={(p) => p.project_id}>
        {(p) => (
          <View class="gap-1">
            <Text class="text-sm font-medium text-foreground">{p().name}</Text>
            <If when={!props.compact}>
              <Text class="text-xs text-muted-foreground">{p().project_id}</Text>
            </If>
            <Text class="text-sm text-foreground">{p().base_branch}</Text>
            <Text class="text-xs text-muted-foreground">{p().base_commit}</Text>
          </View>
        )}
      </Each>
    </View>
  );
}
function Field(props: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  multiline?: boolean;
  onSubmit?: () => void;
}) {
  return (
    <View class="gap-1">
      <Text class="text-sm text-muted-foreground">{props.label}</Text>
      <Input
        class="rounded-(--radius) border border-input bg-background px-3 py-2 text-sm text-foreground focus-visible:ring-2 focus-visible:ring-ring"
        accessibilityLabel={props.label}
        value={props.value}
        multiline={props.multiline}
        onChange={({ value }) => props.onChange(value)}
        onSubmit={() => props.onSubmit?.()}
      />
    </View>
  );
}
// Index identifies a fixed edit slot, not its changing text. When a slot is removed, controlled values move with it.
type ListField = "constraints" | "acceptance_criteria" | "exploration_ids";
function Lines(props: {
  label: string;
  items: string[];
  onChange: (v: string[]) => void;
  multiline?: boolean;
}) {
  const set = (i: number, v: string) =>
    props.onChange(props.items.map((item, j) => (j === i ? v : item)));
  return (
    <View class="gap-2">
      <Each of={props.items.map((_, i) => i)} key={(i) => i}>
        {(i) => (
          <View class="gap-1">
            <Field
              label={props.label + " " + (i() + 1)}
              value={props.items[i()]}
              multiline={props.multiline}
              onChange={(v) => set(i(), v)}
            />
            <ActionButton
              label={"Remove " + props.label + " " + (i() + 1)}
              onPress={() => props.onChange(props.items.filter((_, j) => j !== i()))}
            />
          </View>
        )}
      </Each>
      <ActionButton
        label={"Add " + props.label}
        disabled={props.items.length >= 32}
        onPress={() => props.onChange([...props.items, ""])}
      />
    </View>
  );
}
export function Editor(props: {
  value: ProposalInput;
  onChange: (v: ProposalInput) => void;
  onSave: () => void;
}) {
  const brief = (v: Partial<Brief>) =>
    props.onChange({ ...props.value, brief: { ...props.value.brief, ...v } });
  const setLines = (key: ListField, v: string[]) => brief({ [key]: v });
  const projects = (v: ProjectRef[]) => props.onChange({ ...props.value, projects: v });
  const ref = (i: number, v: Partial<ProjectRef>) =>
    projects(props.value.projects.map((p, j) => (i === j ? { ...p, ...v } : p)));
  return (
    <View class="gap-2">
      <Field
        label="Mission title"
        value={props.value.brief.title}
        onChange={(title) => brief({ title })}
        onSubmit={props.onSave}
      />
      <Field
        label="Mission objective"
        value={props.value.brief.objective}
        onChange={(objective) => brief({ objective })}
        multiline
      />
      <Lines
        label="constraint"
        items={props.value.brief.constraints}
        onChange={(v) => setLines("constraints", v)}
        multiline
      />
      <Lines
        label="criterion"
        items={props.value.brief.acceptance_criteria}
        onChange={(v) => setLines("acceptance_criteria", v)}
        multiline
      />
      <Lines
        label="evidence ID"
        items={props.value.brief.exploration_ids}
        onChange={(v) => setLines("exploration_ids", v)}
      />
      <Each of={props.value.projects.map((_, i) => i)} key={(i) => i}>
        {(i) => (
          <View class="gap-1">
            <Field
              label={"Project ID " + (i() + 1)}
              value={props.value.projects[i()].project_id}
              onChange={(v) => ref(i(), { project_id: v })}
            />
            <Field
              label={"Full branch ref " + (i() + 1)}
              value={props.value.projects[i()].base_branch}
              onChange={(v) => ref(i(), { base_branch: v })}
            />
            <ActionButton
              label={"Remove repository " + (i() + 1)}
              disabled={props.value.projects.length <= 1}
              onPress={() => projects(props.value.projects.filter((_, j) => j !== i()))}
            />
          </View>
        )}
      </Each>
      <ActionButton
        label="Add repository"
        disabled={props.value.projects.length >= 8}
        onPress={() => projects([...props.value.projects, { project_id: "", base_branch: "" }])}
      />
    </View>
  );
}
