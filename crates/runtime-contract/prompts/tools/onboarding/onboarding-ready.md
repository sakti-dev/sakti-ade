Freeze one review of the isolated draft.

Inspect the repo first and confirm the instructions and script setup with the user. The draft must contain a root AGENTS.md and a valid .agents/sakti.json. Each entry in its scripts array needs name, command, mode ("task" or "service"), and cwd (a repository-relative directory). If the user chose no scripts, use {"scripts":[]}. Missing files fail even with allow_no_changes. Fix any precondition_failed and retry within this script. Only Complete integrates.

await onboarding.ready({summary:'Set up workflows',captain_handoff:'Run the smoke task before release.'})
