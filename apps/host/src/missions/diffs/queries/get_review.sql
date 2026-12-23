SELECT r.input_json FROM lifecycle_state s
 JOIN lifecycle_reviews r USING(build_id,review_id)
WHERE s.build_id=:build_id AND s.review_id=:review_id AND s.phase='in_review'
