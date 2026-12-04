---
name: ripwire
description: "Use ripwire for codebase navigation and pre-change analysis in this repo. Use before opening or searching files when: (1) getting oriented or finding which parts of the code matter, (2) answering 'how does X work' / 'where is X', (3) planning a feature or behaviour change, (4) checking what a change breaks (callers, impact, edit-check), (5) writing a new function/helper/test and wanting an in-repo exemplar, (6) doing a final quality pass (--quality-delta). Trigger words: 'ripwire', 'how does X work', 'who calls X', 'what breaks if I change X', 'navigate the codebase'."
---

# Ripwire

`ripwire` is installed for this repo: it parses the codebase, ranks symbols, and answers code questions in one command — before you read files. Read only the file ranges it names (for `path:L-E`, Read with offset=L, limit=E-L+1). If the answer already holds what you need, stop there; search on your own only for what it says is missing.

## Command map

Before you open or search any file, run the one command that fits the question:

- new here, or which parts of the code matter → `ripwire .`
- how does X work, where is the code for X → `ripwire . --for='<the question, word for word>'`
- add a feature or change behaviour → `ripwire . --for="<the change>"` first, then follow the symbols it names
- where is X defined → `ripwire . --defs=X`
- who calls X → `ripwire . --callers=X`
- what breaks if I change X → `ripwire . --impact=X`
- is X risky to change → `ripwire . --callers=X`
- exact string or literal → `ripwire . --grep="the text"`
- unused or dead code → `ripwire . --dead-code`
- about to write a new function, helper or test → `ripwire . --exemplar="<what it does>"`, and reuse or imitate what it names
- after changing a function's signature or behaviour → `ripwire . --edit-check=X` (the callers it now breaks)
- before saying done → `ripwire . --quality-delta`, and fix anything it says got worse (or use its report to improve the code you touched)

## Notes

- Run from the repo root; targets a directory (`ripwire .` or `ripwire <dir>`).
- Pass these instructions to subagents and tell them to work the same way.
- Output is compact XML with line ranges; trust its line hints and read narrow, not whole files.
- Full reference: `ripwire --help`, or https://github.com/redhat-et/ripwire
