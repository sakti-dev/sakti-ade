// A newer Host may add values. Unknown values are not UI claims.
export function deliveryLabel(value?: string | null) {
  switch (value) {
    case "native":
      return "Native instruction channel";
    case "fallback_initial":
      return "Initial instruction envelope";
    case "fallback_refresh":
      return "Refreshed instruction envelope";
    case "retained":
      return "Instructions retained (not resent)";
  }
  return undefined;
}

export function reasonLabel(delivery?: string | null, reason?: string | null) {
  if (delivery !== "fallback_refresh") return undefined;
  switch (reason) {
    case "instructions_changed":
      return "Standing instructions changed";
    case "compaction_event":
      return "Provider reported compaction";
    case "context_drop":
      return "Reported context occupancy dropped";
  }
  return undefined;
}

export function transitionLabel(value?: string | null) {
  switch (value) {
    case "started":
      return "Started";
    case "continued":
      return "Continued";
    case "replacement":
      return "Replacement";
  }
  return undefined;
}
