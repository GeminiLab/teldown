CREATE TABLE tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    added_by_user_id INTEGER NOT NULL,
    added_by_username TEXT,
    added_by_display_name TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    message_id INTEGER NOT NULL,
    media_group_id TEXT,
    forward_origin_type TEXT,
    forward_origin_id INTEGER,
    forward_origin_name TEXT,
    telegram_file_id TEXT NOT NULL,
    telegram_file_unique_id TEXT NOT NULL,
    media_kind TEXT NOT NULL,
    mime_type TEXT,
    original_file_name TEXT,
    file_size INTEGER,
    status TEXT NOT NULL DEFAULT 'queued',
    output_dir TEXT,
    output_file_name TEXT,
    output_path TEXT,
    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
    retry_count INTEGER NOT NULL DEFAULT 0,
    next_retry_at INTEGER,
    created_at INTEGER NOT NULL,
    started_at INTEGER,
    completed_at INTEGER,
    updated_at INTEGER NOT NULL
);

CREATE INDEX idx_tasks_owner_created ON tasks(added_by_user_id, created_at DESC);
CREATE INDEX idx_tasks_status_retry ON tasks(status, next_retry_at);

CREATE TABLE task_errors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL,
    error_kind TEXT NOT NULL,
    error_message TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_task_errors_task_created ON task_errors(task_id, created_at DESC);
