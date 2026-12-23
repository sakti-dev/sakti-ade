UPDATE project_onboarding_notifications
SET delivered_ms = max(created_ms, :delivered_ms::integer)
WHERE notification_id = :notification_id AND delivered_ms IS NULL
