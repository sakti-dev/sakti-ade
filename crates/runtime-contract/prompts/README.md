# Sakti prompt sources

This directory is the review point for Sakti-authored model instructions. The runtime contract crate embeds these Markdown files at build time and exposes named functions and constants to the Host.

| Directory | What to edit here |
| --- | --- |
| [Shared instructions](common.md) | Rules that apply across Sakti roles |
| [roles/](roles/) | Captain, Onboarding, Specify, Build, Worker, Verify, delivery and assessment |
| [subagents/](subagents/) | Explore and General presets |
| [handoffs/](handoffs/) | Kickoff, follow-up, resume and recovery instructions |
| [tools/](tools/) | Code Mode playbooks, discovery guidance, descriptions and examples exposed through `api()` |
| [adapters/](adapters/) | Adapter-specific guidance for provider-owned tool paths |

Files loaded as `ToolCopy` in [tools.rs](../src/prompts/tools.rs) contain three blocks separated by one blank line. Those blocks provide the description, usage guidance, and example. Other files contain one prompt fragment. Treat leading and trailing whitespace as part of the fragment. The [adapter exports](../src/prompts/adapters.rs) and [handoff exports](../src/prompts/handoffs.rs) name the remaining fixed instructions.

The Host supplies tool schemas, permissions, ordering, runtime envelopes, and live facts. The crate's named builders show how those inputs are inserted into prompt templates. Project instructions, skill bodies, user input, and tool results are loaded at runtime.

Use the Context Inspector to compare effective instructions with captured adapter input. See the [runtime payload audit](../../../docs/research/current-runtime-prompt-payloads.md) for the transport paths.

## Review the output by stage

Start with the named builders in [prompts.rs](../src/prompts.rs). They show the order in which role instructions, shared rules, evidence, workflow skills, and the tool catalog are assembled. Specify, Build, and delivery use the same Leader conversation. Their builders describe what that Leader does at the current stage.

Open the filled-in [Specify](../tests/prompt-fixtures/leader-specify.md), [Build](../tests/prompt-fixtures/leader-build.md), [Onboarding](../tests/prompt-fixtures/onboarding.md), [Worker resume](../tests/prompt-fixtures/worker-resume.md), or [Verify follow-up](../tests/prompt-fixtures/verify-follow-up.md) examples to see the result. The separators in the examples indicate distinct payload sections. The Host supplies the actual user input, context, and live tools. Tests compare the examples with the builder output. After an intentional prompt edit, regenerate and review the fixtures with `SAKTI_UPDATE_PROMPT_FIXTURES=1 forge test --fast --locked -p sakti-runtime-contract --test prompt_builders`.

The older `roles/build-graph.md` and `roles/build-leader.md` drafts are retained as references. The active Build graph request comes from `leader_build_graph_request`, and the live Build conversation uses `leader_build_turn` or a more specific builder for adjustment and preparation diagnosis.
