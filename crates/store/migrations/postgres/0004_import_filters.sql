-- A connection's filters are the ones its tracker declares
-- (`[[tracker.filters]]`), kept under `filters` in its options: the forges'
-- assignee, labels and state move there; other trackers had none.
UPDATE import_sources
SET options = ((options::jsonb - 'assignee' - 'labels' - 'state') || jsonb_build_object(
    'filters',
    jsonb_strip_nulls(jsonb_build_object(
        'assignee', options::jsonb -> 'assignee',
        'labels', options::jsonb -> 'labels',
        'state', options::jsonb -> 'state'
    ))
))::text
WHERE provider IN ('github', 'gitlab');
UPDATE import_sources
SET options = ((options::jsonb - 'assignee' - 'labels' - 'state') || '{"filters": {}}'::jsonb)::text
WHERE provider NOT IN ('github', 'gitlab');
