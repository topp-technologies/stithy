-- A connection's filters are the ones its tracker declares
-- (`[[tracker.filters]]`), kept under `filters` in its options: the forges'
-- assignee, labels and state move there; other trackers had none.
UPDATE import_sources
SET options = json_set(
    json_remove(options, '$.assignee', '$.labels', '$.state'),
    '$.filters',
    json(json_patch('{}', json_object(
        'assignee', json_extract(options, '$.assignee'),
        'labels', json_extract(options, '$.labels'),
        'state', json_extract(options, '$.state')
    )))
)
WHERE provider IN ('github', 'gitlab');
UPDATE import_sources
SET options = json_set(json_remove(options, '$.assignee', '$.labels', '$.state'), '$.filters', json('{}'))
WHERE provider NOT IN ('github', 'gitlab');
