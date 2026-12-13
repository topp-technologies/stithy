-- What each person was told (push, email, a channel, or none of them):
-- the list behind the bell in the app. One row per need and person; the
-- same need told again replaces its row.
CREATE TABLE notifications (
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    need_key   TEXT NOT NULL,
    project_id TEXT REFERENCES projects(id) ON DELETE CASCADE,
    title      TEXT NOT NULL,
    body       TEXT NOT NULL,
    url        TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    read_at    BIGINT,
    PRIMARY KEY (user_id, need_key)
);
CREATE INDEX notifications_user_created ON notifications(user_id, created_at);
