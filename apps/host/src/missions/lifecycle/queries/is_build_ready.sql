SELECT EXISTS(
    SELECT 1 FROM build_authorizations WHERE build_id = :build_id AND state = 'ready'
) AS ready
