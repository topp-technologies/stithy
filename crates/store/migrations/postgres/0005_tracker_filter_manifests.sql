-- Installed trackers' manifests: `filters = true` was the forges' three
-- filters (assignee, labels, state), now declared (`[[tracker.filters]]`);
-- `false` is none.
UPDATE plugins
SET manifest = jsonb_set(manifest::jsonb, '{tracker,filters}', CASE manifest::jsonb #> '{tracker,filters}'
    WHEN 'true'::jsonb THEN '[{"key":"assignee","label":"Assignee","hint":"","placeholder":"user name","default":"","choices":[]},{"key":"labels","label":"Labels","hint":"","placeholder":"bug,backend","default":"","choices":[]},{"key":"state","label":"State","hint":"","placeholder":"","default":"open","choices":[{"value":"open","label":"Open"},{"value":"closed","label":"Closed"},{"value":"all","label":"All"}]}]'::jsonb
    ELSE '[]'::jsonb END)::text
WHERE jsonb_typeof(manifest::jsonb #> '{tracker,filters}') = 'boolean';
