ALTER TABLE blood_delivery_results ADD COLUMN merge_candidate TEXT CHECK(length(merge_candidate) IN (40,64));
ALTER TABLE blood_delivery_results ADD COLUMN reverify INTEGER NOT NULL DEFAULT 0 CHECK(reverify IN (0,1));
ALTER TABLE blood_merge_operations ADD COLUMN source_mission_commit TEXT CHECK(length(source_mission_commit) IN (40,64));
