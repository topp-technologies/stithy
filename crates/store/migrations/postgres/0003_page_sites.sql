-- Confluence sites become the sites any tracker plugin reads pages of
-- (`[tracker.pages]`): each remembers the tracker that serves it. The ones
-- there were Jira's.
ALTER TABLE confluence_sites RENAME TO page_sites;
ALTER TABLE page_sites ADD COLUMN tracker TEXT NOT NULL DEFAULT 'jira';
DROP INDEX confluence_sites_url;
CREATE UNIQUE INDEX page_sites_url ON page_sites(project_id, url);
