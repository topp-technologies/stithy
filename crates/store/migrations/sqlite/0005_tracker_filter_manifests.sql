-- Installed trackers' manifests: `filters = true` was the forges' three
-- filters (assignee, labels, state), now declared (`[[tracker.filters]]`);
-- `false` is none.
UPDATE plugins
SET manifest = json_set(manifest, '$.tracker.filters', json(CASE json_type(manifest, '$.tracker.filters')
    WHEN 'true' THEN '[{"key":"assignee","label":"Assignee","hint":"","placeholder":"user name","default":"","choices":[]},{"key":"labels","label":"Labels","hint":"","placeholder":"bug,backend","default":"","choices":[]},{"key":"state","label":"State","hint":"","placeholder":"","default":"open","choices":[{"value":"open","label":"Open"},{"value":"closed","label":"Closed"},{"value":"all","label":"All"}]}]'
    ELSE '[]' END))
WHERE json_type(manifest, '$.tracker.filters') IN ('true', 'false');
