# Durable Code Mode execution

Baseline `bda50a24`. Follow AGENTS.md and the [worker guide](../README.md).
Parent owns production runtime composition, startup recovery ordering,
artifact transactions, and headless Iroh acceptance with fake ACP.

- [Run receipts](run-receipts.md)
- [Conversation store](conversation-store.md)
- [Helper store protocol](helper-store.md)
- [Deadlines and cancellation](deadlines.md)

A successful script settles its running receipt and store delta in the same
SQLite transaction. An interrupted or failed script cannot publish a delta.
Restart closes prior running receipts and approval leases before accepting
new provider calls. Data and tool scope come from the Host-issued turn.
Verify with two scripts in one turn, a failed script mutation, and restart
over a copied migrated database.
