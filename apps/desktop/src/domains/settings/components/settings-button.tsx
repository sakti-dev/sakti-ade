import { useNavigate } from "@solidjs/router";
import { FiSettings } from "solid-icons/fi";

import { Button } from "~/shared/ui/button";

/**
 * Top-right header gear. Replaces the cramped `240px` popover with navigation
 * to the dedicated `#/settings` page.
 */
export const SettingsButton = () => {
  const navigate = useNavigate();

  return (
    <Button
      aria-label="Settings"
      onClick={() => navigate("/settings")}
      size="icon"
      title="Settings"
      variant="ghost"
    >
      <FiSettings size={16} />
    </Button>
  );
};
