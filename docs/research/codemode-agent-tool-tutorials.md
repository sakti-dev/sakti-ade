# Sakti Code Mode tutorials for agents

This report describes Sakti’s target Code Mode catalog and the tutorials the model would see in a named lookup. Sakti already has `sakti_codemode`, `api()`, `read`, and `edit`. The anchored read output, `hashline_edit`, `apply_patch`, and `web_fetch` are proposed. Example result shapes for proposed tools are illustrative.

## What the model receives

The outer tool registration has a **name, description, and input schema**. This is the entry point the runtime exposes to the model. YAML frontmatter is unnecessary. Sakti also puts role-specific guidance and commonly used tool signatures into the turn prompt. Keyword search through `api({ query })` returns short descriptions and signatures. An exact lookup such as `api("hashline_edit")` adds the usage guidance and example. In a concrete turn, the catalog contains only the tools the Host grants. [Outer declaration](../../apps/host/src/toolkits/codemode/declarations.rs#L8) · [Discovery and rendering](../../apps/host/src/toolkits/codemode/declarations.rs#L279)

### Outer tool name

`sakti_codemode`. Use the registered name shown by the runtime if it exposes the tool under a namespace.

### Outer tool description

> Run a sandboxed async JavaScript body to use Sakti Host tools. Call `api()` to browse, `api({ query: "..." })` to search, or `api("tool_name")` for its input, output, and tutorial. Call workspace tools directly, such as `await read({...})`. Call grouped tools by their qualified names, such as `await codedb.explain({...})`. Show results with `text(...)` or return a value. Use `label` for a short description of your work in chat. JavaScript has no direct filesystem, network, or process access. Use the Host tools granted for this turn.

Append a compact catalog generated from the turn’s actual grant. List the common bare calls and the available groups. For example, a Build Leader turn could see:

> - **Workspace:** `read`, `hashline_edit`, `edit`, `apply_patch`, `write`, `ls`, `find`, `grep`
> - **Commands and web:** `bash`, `web_fetch`
> - **Repository navigation:** `codedb` for symbols and call paths
> - **Build coordination:** `orchestration`, `worker`, `work_slice`, `script`
>
> Call `api("codedb")` to browse the group or `api("codedb.explain")` for one tool’s signature and tutorial.

```ts
{
  code: string
  label?: string
  timeout_ms?: number
  max_output_tokens?: number
}
```

Example outer call as a JSON argument object:

```json
{
  "label": "Find file editing tools",
  "code": "text(await api({ query: 'edit file', limit: 5 }));"
}
```

Once the model has candidates, it can look up their full tutorials:

```json
{
  "label": "Read editing tool instructions",
  "code": "text(await api('read', 'hashline_edit', 'edit', 'apply_patch'));"
}
```

Each JavaScript example below is the `code` body of a separate outer call. When a tool signature asks for `project`, supply the selected Project ID. A single-Project grant can omit that parameter.

## Proposed names inside Code Mode

The model calls these JavaScript functions inside `sakti_codemode`. These names are proposed. Today the helper uses `tools.*` with flat binding names. The target discovery output uses the same name as the callable function, so search can return `codedb.explain(...)` and a named lookup can take `api("codedb.explain")`. Arguments stay the same for existing bindings. [Current helper](../../crates/codemode-helper/src/prelude.js#L50)

| Group | Proposed calls |
| --- | --- |
| Bare calls | `read`, `edit`, `hashline_edit`, `apply_patch`, `write`, `move`, `rm`, `ls`, `find`, `grep`, `bash`, `web_fetch` |
| `codedb` | `codedb.context`, `codedb.explain`, `codedb.callpath`, `codedb.symbol`, `codedb.callers`, `codedb.outline` |
| `project` | `project.list`, `project.open`, `project.register`, `project.init`, `project.clone` |
| `mission` | `mission.list`, `mission.get`, `mission.propose` |
| `skill` | `skill.read` |
| `subagent` | `subagent.run` |
| `onboarding` | `onboarding.commit_existing_changes`, `onboarding.ready` |
| `specify` | `specify.propose_references`, `specify.propose` |
| `build` | `build.request_approval`, `build.retry_preparation` |
| `orchestration` | `orchestration.launch`, `orchestration.status` |
| `worker` | `worker.message`, `worker.update_todos`, `worker.message_leader`, `worker.complete` |
| `work_slice` | `work_slice.manage`, `work_slice.propose_rework`, `work_slice.report_scope_hold`, `work_slice.propose_adjustment` |
| `script` | `script.manage` |
| `verify` | `verify.submit_verdict` |
| `assessment` | `assessment.submit_merge_candidate`, `assessment.submit_worker_recovery_advice` |

The target does not have a `git` group. Use ordinary Git commands through `bash` when the private Git view is available, or the evidence supplied to the role. The current dedicated Git names and syntax are recorded below for the transition.

## Shared editing guidance

Include this short instruction in each of the three editing tutorials:

> Try `hashline_edit` first when `read` returns anchors. If the snapshot is stale, reread the relevant lines and retry once. If anchors are unavailable or you are still struggling with the format, prefer `apply_patch` if you are an OpenAI model. Otherwise, prefer `edit` for exact text replacement.

This hint is the same for all models. The Host does not need to detect the model family. When a preferred fallback is unavailable, use an editing tool listed by `api()` that fits the change.

## `read`

**Summary.** Read a page of a workspace file.

**Tutorial.** Use `offset` to start at a specific 1-based line and `limit` to bound the output. For an editable file, the default display includes a snapshot tag and numbered lines you can copy into `hashline_edit`. Use the plain `content` value for exact replacements and patch context. If the read is truncated, request the remaining lines before editing them.

```ts
read(args: {
  project?: string
  path: string
  offset?: number
  limit?: number
})
```

```js
const file = await read({ path: "src/config.ts", offset: 40, limit: 3 });
text(file.anchored_content ?? file.content ?? file);
```

Example display for an editable file:

```text
[src/config.ts#1A2B]
40:export const defaults = {
41:  retries: 2,
42:};
```

`anchored_content` is a proposed result field. The current text result already includes `content`, `start_line`, `end_line`, `total_lines`, and `truncated`. The anchored display adds a tag for the whole snapshot and a number per displayed line. Return the existing result for read-only targets, binary files, and immutable snapshots. [Sakti workspace reader](../../apps/host/src/toolkits/workspace/scan.rs#L54) · [Oh My Pi URL and file reader](https://github.com/can1357/oh-my-pi/blob/d2bc257862/docs/tools/read.md#L117)

## `hashline_edit`

**Summary.** Edit an existing file using line numbers from a tagged read.

**Tutorial.** Copy the `[path#TAG]` header from `read`. Use `PUT N.=M:` to replace inclusive lines, `PUT <N:` or `PUT >N:` to insert before or after a line, and `CUT N.=M` to delete a range. Prefix each new content line with `+`. All line numbers refer to the tagged snapshot. Use the fresh anchors from the result for follow-up edits. If the snapshot is stale, reread the target before retrying.

```ts
hashline_edit(args: { project?: string, input: string })
```

```js
text(await hashline_edit({
  input: `[src/config.ts#1A2B]
PUT 41.=41:
+  retries: 3,`
}));
```

Example success display:

```text
[src/config.ts#3F9C]
40:export const defaults = {
41:  retries: 3,
42:};
```

The proposed first version supports single-file explicit ranges and insertions. If a tag is stale, return a diagnostic and require a fresh read. Oh My Pi also supports syntax blocks, registers, multi-file input, and automatic relocation. Those features are outside this proposed first version. [Oh My Pi hashline syntax](https://github.com/can1357/oh-my-pi/blob/d2bc257862/docs/tools/edit.md#L51)

## `edit`

**Summary.** Replace exact text in one file.

**Tutorial.** Copy `old_text` from the current file. Each snippet must match exactly once, and replacements must be disjoint. If a snippet is missing, reread the file. If it appears twice, include surrounding context. If you are an OpenAI model and hashline is giving you trouble, consider `apply_patch` for a change spanning multiple sections or files.

```ts
edit(args: {
  project?: string
  path: string
  edits: Array<{ old_text: string, new_text: string }>
}): Promise<{
  path: string
  diff: string
  first_changed_line: number
  edits_applied: number
}>
```

```js
text(await edit({
  path: "src/config.ts",
  edits: [{
    old_text: "  uploads: {\n    retries: 2,",
    new_text: "  uploads: {\n    retries: 3,"
  }]
}));
```

The `uploads` line disambiguates the setting when several configurations have the same retry count. [Current Sakti edit semantics](../../apps/host/src/toolkits/workspace/fs.rs#L148)

## `apply_patch`

**Summary.** Apply a line-based patch to one or more files in a Project.

**Tutorial.** Read the target files first. Use Project-relative paths. In each update, put `-` before removed lines, `+` before new lines, and a space before unchanged context. If a hunk fails, reread the named file and rebuild that hunk. If you are not an OpenAI model and hashline is giving you trouble, prefer `edit` for routine exact replacements.

```ts
apply_patch(args: { project?: string, patch: string })
```

```js
text(await apply_patch({
  patch: `*** Begin Patch
*** Update File: src/config.ts
@@
 export const defaults = {
-  retries: 2,
+  retries: 3,
 };
*** Update File: docs/config.md
@@
-The default retry count is 2.
+The default retry count is 3.
*** End Patch`
}));
```

The proposed tool returns the affected paths and a diff or change summary for each. Its matching rules and behavior on a partial write failure still need to be specified. [Codex patch tool source](https://github.com/openai/codex/tree/main/codex-rs/apply-patch)

## `web_fetch`

**Summary.** Fetch readable content from a known public URL.

**Tutorial.** Pass an absolute HTTP(S) URL. Use the returned page text to answer the question and cite the final URL if the page redirects. If you only have a query, use a web search tool when your runtime provides one. If a page is blocked, requires login, or renders its content only in a browser, report the limitation or use another public source.

```ts
web_fetch(args: { url: string }): Promise<{
  final_url: string
  content_type: string
  content: string
  truncated: boolean
}>
```

Example outer call:

```json
{
  "label": "Read the HTTP semantics specification",
  "code": "text(await web_fetch({ url: 'https://www.rfc-editor.org/rfc/rfc9110.html' }));"
}
```

Sakti Host makes the request and extracts readable text or Markdown locally, preserving useful structure such as headings, code blocks, and links. It needs no Firecrawl key or provider search endpoint. Web fetching and workspace reads have separate permissions. The final result schema, size limits, and content-type coverage remain open. [Agreed fetch direction](native-runtime-tool-filtering.md#agreed-direction-for-sakti-web-fetching)

## Current workspace and shell tools

The detailed tutorials for `read` and `edit` appear above. Use exact paths from discovery. Scope and permission are checked by the Host on each call. Every call below is a Code Mode JavaScript body. [Workspace catalog](../../apps/host/src/toolkits/codemode/catalog.rs#L74) · [Role capabilities](../../apps/host/src/toolkits/codemode/roles.rs#L30)

| Tool | Tutorial | Model call |
| --- | --- | --- |
| `ls` | List immediate entries in a directory. Omit `path` for the Project root. Use `find` for recursive discovery. | `text(await ls({path:"src",limit:40}));` |
| `find` | Find paths by glob. Narrow the starting folder or pattern if results are truncated. This searches filenames and paths. | `text(await find({path:"src",pattern:"**/*.rs",limit:30}));` |
| `grep` | Find exact text or regex matches in file contents. Use `literal:true` for symbols or strings containing regex punctuation. Use `context` to see nearby lines. | `text(await grep({pattern:"timeout_ms",glob:"*.rs",literal:true,context:2}));` |
| `write` | Create a file or replace its entire contents. Supply the complete desired file. For a localized change in an existing file, use one of the editing tools. | `text(await write({path:"notes.md",content:"# Release notes\n"}));` |
| `move` | Move an entry within the selected worktree. Set `overwrite:true` only when replacement of the destination is intended and authorized. | `text(await move({from:"notes.md",to:"docs/notes.md"}));` |
| `rm` | Remove a worktree entry at its exact path. Use `recursive:true` only for an intended, authorized removal of a nonempty directory. | `text(await rm({path:"src/obsolete.rs"}));` |
| `bash` | Run a command in the selected sandboxed worktree. Use a Project-relative `cwd` if needed. Check `exit_code` before claiming success. The tool returns nonzero exits as data and runs without network or access to the Host home. | `text(await bash({command:"cargo test -p sakti-protocol",timeout_ms:120000}));` |

## Git bindings planned for removal

**Agreed direction.** Remove the five dedicated Git bindings from agent discovery and dispatch once their replacements are verified. Give authorized Leader and Worker shells a checkout-specific read-only Git view that exposes the snapshot of the index, HEAD, approved refs, and objects needed for Git inspection. Cover Specify and Project Onboarding as part of their Bash grants. Keep the underlying shared index and refs outside the shell’s write scope. The Host still owns checkpoints, integration, and merges.

Verify receives explicit pinned diff and commit evidence. Captain receives valid base branches from Project metadata. Test each role’s granted surface, including a real changed file and staged changes in a linked Worker worktree, a Specify worktree, and an isolated Onboarding worktree. Verify that shell Git inspection works and any changes to the private view cannot mutate shared Git state. Confirm Verify can assess the pinned change and Captain can select a valid base branch after the removals.

The five entries below describe the current implementation. Bash masks Git metadata today. [Bash sandbox](../../apps/host/src/toolkits/workspace/bash.rs#L184) · [Git catalog](../../apps/host/src/toolkits/codemode/catalog.rs#L136) · [Git bindings](../../apps/host/src/toolkits/workspace/git.rs)

**Baseline and prototype evidence.** The production Supervisor’s Worker shell sandbox test passed on the local user systemd manager. A disposable Bubblewrap probe reproduced Git’s failure with the current linked-worktree metadata mask while source reads still worked. In the same probe, a separate read-only Git directory let Git show staged and unstaged changes, the commit log, and committed contents. A ref update failed on the read-only mount, and the original repository refs stayed unchanged. This proves the mount arrangement in isolation. Sakti has yet to wire the private Git view into its production adapters. Today, Build Leader and Worker are the Bash-capable roles. Specify, Project Onboarding, Captain, Verify, Done, and subagents do not receive Bash. [Role capabilities](../../apps/host/src/toolkits/codemode/roles.rs#L30) · [Worker sandbox test](../../apps/host/tests/codemode_bash_and_approvals.rs#L521)

| Tool | Tutorial | Model call |
| --- | --- | --- |
| `git_status` | Check staged, unstaged, and untracked files before reporting the worktree state. A pinned review has no mutable index. | `text(await tools.git_status({}));` |
| `git_diff` | Start with `stat_only:true` to identify affected files. Use `paths` for a focused patch, or explicit `base` and `head` for an authorized comparison. | `text(await tools.git_diff({paths:["src/config.ts"]}));` |
| `git_log` | Find recent commit IDs and subjects. Use a small `limit` and supply `path` for file history. | `text(await tools.git_log({limit:5,path:"src/config.ts"}));` |
| `git_show` | Inspect one commit from a known revision. Use `path` to focus on a file. Supply the revision as data without command flags. | `text(await tools.git_show({rev:"HEAD",path:"src/config.ts"}));` |
| `git_branches` | Resolve local branch names before referring to them in a proposal. A frozen review does not enumerate mutable refs. | `text(await tools.git_branches({}));` |

## CodeDB tools

Start with `codedb.context` for a task, `codedb.explain` for a known symbol, or `codedb.callpath` for a relationship. Use Sakti `read` for the exact source and for any edit anchors. CodeDB is a local worktree index. An unresolved result limits what the index can establish, so check the source when the decision depends on it. The target catalog keeps six CodeDB tools for structural navigation. [CodeDB tool definitions](../../apps/host/src/toolkits/codedb/schema.rs#L16) · [Initial prompt filtering](../../apps/host/src/toolkits/codemode/port.rs#L42) · [Script discovery](../../apps/host/src/toolkits/codemode/supervisor.rs#L409)

| Tool | Tutorial | Model call |
| --- | --- | --- |
| `codedb.context` | Orient on a task using nearby definitions, snippets, and relationships. Describe the question and name identifiers you already know. Use the result to decide what to read next. | `text(await codedb.context({task:"Trace how Captain submits a Mission proposal",max_tokens:1500}));` |
| `codedb.explain` | Find the definition and call sites of an exact symbol. If multiple definitions match, use their paths to pick the one relevant to the task. | `text(await codedb.explain({name:"captain_port"}));` |
| `codedb.callpath` | Find a resolved call chain between two named symbols. Add `from_path` or `to_path` to disambiguate, and keep `max_hops` small. | `text(await codedb.callpath({from:"captain_port",to:"captain_config",max_hops:4}));` |
| `codedb.symbol` | List named definitions. Set `body:true` only when you need the definition text as well as its location. | `text(await codedb.symbol({name:"CodemodeRegistry",max_results:5}));` |
| `codedb.callers` | Find known call sites for an exact symbol. Read important callers to verify the actual condition under which they call it. | `text(await codedb.callers({name:"prepare_patch_request",max_results:10}));` |
| `codedb.outline` | Get a symbol map before reading a large file. Use `compact:true` for a quick scan and `skeleton:true` when structure is enough. | `text(await codedb.outline({path:"apps/host/src/plan/codemode.rs",compact:true}));` |

### CodeDB removals agreed for the next implementation

Remove `codedb_list_dir`, `codedb_read`, `codedb_search`, and `codedb_status` from the callable agent catalog, including `api()` discovery and direct Code Mode dispatch. Use Sakti `ls`, `read`, and `grep` for the overlapping operations. The Host owns index readiness and diagnostics. The current implementation hides the four names from initial prompt guidance and still registers them for discovery and dispatch. [Initial prompt filter](../../apps/host/src/toolkits/codemode/port.rs#L42) · [Script discovery](../../apps/host/src/toolkits/codemode/supervisor.rs#L409)

## Projects, Missions, skills, and subagents

The Captain tools operate on Projects and Missions visible to the turn. Use real IDs and approved targets from the conversation or tool results. Capitalized JS variables in examples represent values supplied by the Host or discovered in an earlier call. Replace them with those actual values in a live script. [Captain dispatcher](../../apps/host/src/plan/codemode.rs#L36) · [Mission proposal schema](../../apps/host/src/toolkits/schema.rs#L6) · [Subagent dispatcher](../../apps/host/src/toolkits/subagents.rs)

| Tool | Tutorial | Model call |
| --- | --- | --- |
| `project.list` | Find the registered Projects visible to this Captain turn. Use their IDs for the next scoped call. | `text(await project.list({}));` |
| `project.open` | Retrieve one registered Project by ID or unique name. If a name is ambiguous, use the ID returned by `project.list`. | `text(await project.open({project:PROJECT_ID}));` |
| `project.register` | Register an existing checkout from an unscoped Captain turn. Supply its exact authorized absolute root. Use the returned Project ID after success. | `text(await project.register({path:CHECKOUT_ROOT}));` |
| `project.init` | Request initialization in a new or empty authorized directory. Pass the intended name and optional branch. The receipt is pending human confirmation. | `text(await project.init({destination:TARGET_DIR,name:"Release notes",default_branch:"main"}));` |
| `project.clone` | Request cloning a user-approved Git URL into a new or empty authorized directory. The receipt is pending human confirmation. | `text(await project.clone({destination:TARGET_DIR,url:REPOSITORY_URL}));` |
| `mission.list` | Check for existing Missions before proposing duplicate work or answering a status question. | `text(await mission.list({}));` |
| `mission.get` | Fetch one visible Mission by its real ID to confirm its outcome and current state. | `text(await mission.get({mission_id:MISSION_ID}));` |
| `skill.read` | Load an enabled skill by its exact advertised name. Follow it within the current role’s permissions and workflow. If unavailable, continue with the evidence and skills the turn provides. | `text(await skill.read({name:SKILL_NAME}));` |
| `subagent.run` | Delegate a focused question with the smallest scope available. Use `explore` for read-only repository evidence and `general` for reasoning when granted. Onboarding offers Explore only and uses its own Project scope. Give the child a clear question and use the result to support your answer. | `text(await subagent.run({preset:"explore",title:"Trace retry defaults",task:"Find where the upload retry default is defined and cite the relevant tests"}));` |
| `mission.propose` | Stage the agreed objective, constraints, acceptance criteria, and explicit Projects. Use confirmed full `refs/heads/` branch names. Pass `leader_selection:null` to let the Host use its default. Report the proposal as staged and waiting for human approval. | `text(await mission.propose({brief:{title:"Configure upload retries",objective:"Make the retry limit configurable",constraints:["Keep the default at two"],acceptance_criteria:["Configured limit is covered by a test"],exploration_ids:[]},projects:[{project_id:PROJECT_ID,base_branch:"refs/heads/main"}],leader_selection:null}));` |

## Project Onboarding

Research and discuss the setup with the user first. Use the isolated Onboarding worktree for agreed edits. [Onboarding catalog and dispatcher](../../apps/host/src/projects/onboarding/codemode.rs#L306)

| Tool | Tutorial | Model call |
| --- | --- | --- |
| `onboarding.commit_existing_changes` | Propose a separate commit for pre-existing changes only after discussing what the user wants. Wait for explicit confirmation and report the actual result. | `text(await onboarding.commit_existing_changes({message:"Save existing project documentation changes"}));` |
| `onboarding.ready` | Freeze the reviewed setup after the user has agreed to the summary and the files are prepared. Optional `workflow_skills` contains four name lists in Captain, Specify, Build, Verify order. Use `allow_no_changes:true` only when the user explicitly chooses to keep the existing setup. The human completes integration. | `text(await onboarding.ready({summary:"Updated AGENTS.md and registered the smoke command",captain_handoff:"Run the smoke command before release.",workflow_skills:[[],[],[],[]]}));` |

## Mission Leader

These tools depend on the Mission phase, the source of the turn, and its live grant. Treat a staged response, queued action, or approval request according to its receipt. When a transition binding returns a stale revision or grant, refresh the Mission context before proposing another action. [Leader grants](../../apps/host/src/missions/specify/bindings.rs#L94) · [Leader dispatch](../../apps/host/src/missions/specify/bindings.rs#L677)

| Tool | Tutorial | Model call |
| --- | --- | --- |
| `specify.propose_references` | Stage the complete replacement reference list after agreeing which documents matter. Use real paths and pins, and retain references that should remain. | `text(await specify.propose_references({references:[{id:"retry-spec",source:{kind:"project",project_id:PROJECT_ID,path:"docs/config.md"},purpose:"acceptance_criteria",audience_project_ids:[],input:{kind:"git",commit:COMMIT_OID}}]}));` |
| `specify.propose` | Stage the agreed shared Markdown spec and any Project-specific sections. Use only approved Project IDs. Include a verification check only when one has been agreed and is valid. | `text(await specify.propose({markdown:"# Upload retries\nMake the retry limit configurable.",projects:[{project_id:PROJECT_ID,markdown:"Preserve the default and add a regression test."}]}));` |
| `build.request_approval` | Request human approval of the exact saved specification revision. The tool does not start Build. | `text(await build.request_approval({revision:SPEC_REVISION}));` |
| `orchestration.launch` | Submit the Work Slice graph only on an authorized planning turn. Declare IDs, objectives, Projects, and dependencies. Use `seq` for sequential work, `dag` for dependencies, or `max` only with frozen contracts. A staged graph launches after a successful turn. | `text(await orchestration.launch({mode:"dag",slices:[{id:"retry-config",project_id:PROJECT_ID,title:"Configure retries",objective:"Make the upload retry count configurable and test it",depends_on:[]}]}));` |
| `orchestration.status` | Check the authorized Build and its current slices before steering or changing work. Use the returned slice IDs and states. | `text(await orchestration.status({}));` |
| `worker.message` | Queue context or a direction for the active attempt of one slice. Use orchestration status to confirm the target first. | `text(await worker.message({slice_id:SLICE_ID,text:"Preserve two retries as the default."}));` |
| `work_slice.manage` | Retry, cancel, or split an authorized slice. State the reason. For a split, supply the replacement subtasks using the live schema and preserve dependencies. Check the receipt before reporting the state. | `text(await work_slice.manage({slice_id:SLICE_ID,action:"retry",reason:"The interrupted worktree is ready again."}));` |
| `work_slice.propose_rework` | On a rework grant, submit repair slices for the frozen Verify findings. Keep them within approved scope and tie each objective to the evidence. | `text(await work_slice.propose_rework({slices:[{id:"retry-regression",project_id:PROJECT_ID,title:"Fix retry regression",objective:"Restore the retry limit after reconnect and cover the failing case",depends_on:[]}]}));` |
| `work_slice.report_scope_hold` | Report that the frozen finding needs a human decision about approved scope. Explain the open decision in chat after the receipt. | `text(await work_slice.report_scope_hold({}));` |
| `work_slice.propose_adjustment` | Respond to the accepted human correction with the affected slice IDs and a grounded explanation. Use a supplemental outcome for permitted repairs or the approval-required outcome when scope needs review. | `text(await work_slice.propose_adjustment({affected_slice_ids:[SLICE_ID],explanation:"Handle reconnect without losing the configured retry limit.",outcome:{kind:"supplemental",slices:[{id:"reconnect-retry",project_id:PROJECT_ID,title:"Preserve retry limit on reconnect",objective:"Keep the configured value and regression-test reconnect",depends_on:[]}]}}));` |
| `build.retry_preparation` | Retry preparation only when the current failed or interrupted Build and human turn authorize it. Diagnose the cause first and read the receipt to see what was queued. | `text(await build.retry_preparation({}));` |

### Agreed Leader execution and Worker takeover policy

Give Specify editing tools and sandboxed Bash in the Mission worktree for investigation and specification artifacts. The human still approves the specification before implementation starts. Give Project Onboarding sandboxed Bash in its isolated worktree so it can inspect and validate the proposed setup before the human completes integration.

During Build, the Leader delegates implementation through orchestration first. If a Worker stops because of an upstream error, exhausted credits, or another runtime failure, the Leader inspects the latest checkpoint, changes, and remaining work. Restart or reassign substantial work. If the remaining work is small enough to finish directly, the Leader may take ownership of that Work Slice and continue with its own editing and shell tools.

Orchestration must record the takeover and resolve the old Worker attempt before the Leader starts editing. Preserve usable Worker changes and prevent the old attempt from resuming against the same slice. Record the Leader's result against that slice and route it through the normal Verify gate.

This is the agreed target behavior. The current production prompt and Bash grants still need to be updated, and orchestration needs an explicit takeover operation. [Current Specify instructions](../../crates/runtime-contract/src/prompts.rs#L37) · [Current role capabilities](../../apps/host/src/toolkits/codemode/roles.rs#L30)

## Build Workers and managed scripts

The Worker operates on its assigned slice. `script.manage` is shared with eligible Leader turns. Treat the script ID returned by status as the target, including any Project prefix. [Worker catalog](../../apps/host/src/workers/codemode.rs#L268) · [Script dispatch](../../apps/host/src/toolkits/scripts/mod.rs#L124)

| Tool | Tutorial | Model call |
| --- | --- | --- |
| `worker.update_todos` | Replace the current attempt’s checklist with at most 32 items. Preserve completed items if they should remain visible. | `text(await worker.update_todos({todos:[{text:"Inspect retry configuration",done:true},{text:"Run regression test",done:false}]}));` |
| `worker.message_leader` | Queue a concise progress report, blocker, or question. Include the evidence or decision the Leader needs. | `text(await worker.message_leader({kind:"blocker",text:"The reconnect test cannot reach its fixture service. Is the test service expected for this slice?"}));` |
| `script.manage` | Call `status` without an ID to see the configured scripts and states in scope. Use `run`, `restart`, or `stop` with an exact script ID. A running task’s result is available from a later status call. | `text(await script.manage({action:"status"}));` then `text(await script.manage({action:"run",script_id:SCRIPT_ID}));` |
| `worker.complete` | Submit one final report once the slice is ready. Include substantive changes, test results, and known gaps. The Host checks checkpoint and worktree preconditions and owns integration. | `text(await worker.complete({report:"Made retries configurable, preserved the default, and passed the reconnect regression test."}));` |

## Verify and internal assessments

Verify inspects pinned evidence and submits a verdict. An internal assessment receives exactly its own submission tool. It records evidence-based advice for the Host to evaluate. [Verify tool catalog](../../apps/host/src/missions/verify/codemode.rs#L62) · [Assessment dispatcher](../../apps/host/src/toolkits/codemode/assessment.rs#L75)

| Tool | Tutorial | Model call |
| --- | --- | --- |
| `verify.submit_verdict` | After inspecting the frozen change, submit `passed` with a summary, or `findings` with Project IDs, summaries, and concrete evidence. Report findings when the pinned evidence shows unmet criteria. | `text(await verify.submit_verdict({verdict:"findings",findings:[{project_id:PROJECT_ID,summary:"Reconnect resets the retry limit",evidence:"src/config.ts:41 still uses the hardcoded default on reconnect."}]}));` |
| `assessment.submit_merge_candidate` | In merge assessment, submit only an existing equivalent commit supported by the supplied conflict evidence. The Host independently verifies it. | `text(await assessment.submit_merge_candidate({candidate_commit:COMMIT_OID}));` |
| `assessment.submit_worker_recovery_advice` | In Worker recovery assessment, recommend `retry` or `ask_user` with a reason and optional direction represented as a string or `null`. The tool records advice. | `text(await assessment.submit_worker_recovery_advice({action:"retry",reason:"The previous test process was interrupted before making changes.",suggested_direction:"Rerun the focused regression test."}));` |

## Inventory scope

This report covers 45 retained static Sakti bindings and three proposed tools, including role-scoped submissions. The outer runner is covered separately from the bindings it exposes. Provider-native tools and install-dependent extensions have their own catalogs. Use the granted `api()` output to determine which Sakti tools are callable for a specific turn.
