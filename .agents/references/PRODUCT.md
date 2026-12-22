# Product

Sakti Code is a native coding workspace for developers who want to plan, supervise, and review work across repositories. Linux desktop is the first target. Android is a companion Client for following work and reviewing changes on the same Host.

## The scaffold

The native Linux Client opens a connection status screen. It checks the health of an independently launched local Host and lets the user check again. The Client uses NSH TSX for the UI and can share that entry point with Android. The standalone Host is written in Rust.

## The planned workflow

- Start in global **Plan** with a goal, even before registering a repository. Plan can help set up a Project, explore relevant Projects, and propose work for approval.
- Approve a **Mission** with its Projects and base branches. Define the technical approach with its Leader during **Specify**. A Mission can cover several repositories when they share an acceptance check.
- Follow **Build** as agents execute Work Slices. Inspect verification results and repository diffs, then decide what merges. Sakti records each merge and shows where intervention is needed.
- Reopen the Client to continue a conversation or monitor active work. The Host owns history and execution and can run locally or coordinate with a Runner on another machine.

Keep the active conversation and the user's next decision in view. Project navigation should make it easy to return to work. Permission requests and restart recovery should stay visible while the user continues in another workspace.

See the [product model](../../docs/architecture/product-model.md), [design](DESIGN.md), and [glossary](GLOSSARY.md).
