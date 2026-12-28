# Build Leader approval card delivery

Trace how a headless Rust client discovers a pending Code Mode approval
and obtains the approval ID before calling the decision route. Start
with the Rust `codemode_pending_approvals` readers, conversation views
and approval event publishers. Compare the same public Headless Host
entry points in Blood. The shared approval store and decision handler
already exist. The parent owns write admission, decision route
integration and E2E.

Return an exact route and response/event mapping, the source and target
locations, and which fields are unavailable today. Identify whether the
existing Blood API could supply an approval ID to a disposable Iroh
acceptance client. Do a read-only audit, with no builds or code changes.
