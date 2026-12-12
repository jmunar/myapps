-- The notification log now records whose notification it was, and goes with
-- the user. Rows logged before this have no user (NULL).
ALTER TABLE push_notifications
    ADD COLUMN user_id INTEGER REFERENCES users(id) ON DELETE CASCADE;
CREATE INDEX idx_push_notifications_user ON push_notifications(user_id, created_at);
