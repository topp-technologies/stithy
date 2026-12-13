-- An ACP agent's variables are set on each runner (runner.toml), not on the server.
ALTER TABLE acp_agents DROP COLUMN env_names;
ALTER TABLE acp_agents DROP COLUMN env_sealed;
