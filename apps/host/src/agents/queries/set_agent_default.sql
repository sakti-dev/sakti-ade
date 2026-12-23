UPDATE agents_preferences
SET default_selection = :default_selection
WHERE singleton = 1
