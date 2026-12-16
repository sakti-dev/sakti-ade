ALTER TABLE plan_answer_selections ADD COLUMN explicit INTEGER NOT NULL DEFAULT 0
    CHECK(explicit IN (0,1));
