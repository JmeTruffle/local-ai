-- Stage 3: conversations and messages (docs/STAGE3_PLAN.md, sections 5 and 16).
--
-- Messages form a tree per conversation: editing a user message or
-- regenerating a reply adds a sibling, nothing is deleted. The active branch
-- is the descent from `conversations.active_root_id` along
-- `messages.active_child_id`, so switching a version keeps the sub-branch
-- chosen earlier below it. Triggers keep the tree consistent even if Rust has
-- a bug: links stay inside one conversation, roles alternate, the parent of a
-- message never changes (no cycles), and the selected child is a direct child.
-- The only delete is the whole conversation (cascade).

CREATE TABLE conversations (
    id             INTEGER PRIMARY KEY,
    title          TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
    title_source   TEXT NOT NULL CHECK (title_source IN ('auto', 'user')),
    active_root_id INTEGER REFERENCES messages(id) ON DELETE SET NULL,
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
CREATE INDEX conversations_updated ON conversations(updated_at DESC, id DESC);

CREATE TABLE messages (
    id                INTEGER PRIMARY KEY,
    conversation_id   INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    parent_id         INTEGER REFERENCES messages(id) ON DELETE CASCADE,
    active_child_id   INTEGER REFERENCES messages(id) ON DELETE SET NULL,
    role              TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content           TEXT NOT NULL,
    reasoning         TEXT,
    status            TEXT NOT NULL CHECK (status IN
                        ('complete', 'streaming', 'cancelled', 'error', 'interrupted')),
    finish_reason     TEXT,
    error_code        TEXT,
    model_label       TEXT,
    prompt_tokens     INTEGER,
    completion_tokens INTEGER,
    cached_tokens     INTEGER,
    ctx_size          INTEGER,
    decode_tps        REAL,
    reasoning_ms      INTEGER,
    created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
CREATE INDEX messages_parent ON messages(parent_id, id);
CREATE INDEX messages_conversation ON messages(conversation_id, parent_id, id);
CREATE INDEX messages_streaming ON messages(status) WHERE status = 'streaming';

-- Tree integrity ------------------------------------------------------------

CREATE TRIGGER messages_insert_check BEFORE INSERT ON messages
BEGIN
    SELECT RAISE(ABORT, 'chat: new message must not select a child')
    WHERE NEW.active_child_id IS NOT NULL;
    SELECT RAISE(ABORT, 'chat: a conversation starts with a user message')
    WHERE NEW.parent_id IS NULL AND NEW.role <> 'user';
    SELECT RAISE(ABORT, 'chat: parent must be in the same conversation and roles alternate')
    WHERE NEW.parent_id IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM messages
        WHERE id = NEW.parent_id
          AND conversation_id = NEW.conversation_id
          AND role <> NEW.role
    );
END;

CREATE TRIGGER messages_links_immutable BEFORE UPDATE OF parent_id, conversation_id, role ON messages
WHEN NEW.parent_id IS NOT OLD.parent_id
  OR NEW.conversation_id IS NOT OLD.conversation_id
  OR NEW.role IS NOT OLD.role
BEGIN
    SELECT RAISE(ABORT, 'chat: parent, conversation and role of a message never change');
END;

CREATE TRIGGER messages_active_child_check BEFORE UPDATE OF active_child_id ON messages
WHEN NEW.active_child_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'chat: active child must be a direct child')
    WHERE NOT EXISTS (
        SELECT 1 FROM messages WHERE id = NEW.active_child_id AND parent_id = NEW.id
    );
END;

CREATE TRIGGER conversations_root_insert_check BEFORE INSERT ON conversations
WHEN NEW.active_root_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'chat: a new conversation has no messages yet');
END;

CREATE TRIGGER conversations_root_check BEFORE UPDATE OF active_root_id ON conversations
WHEN NEW.active_root_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'chat: active root must be a root of the same conversation')
    WHERE NOT EXISTS (
        SELECT 1 FROM messages
        WHERE id = NEW.active_root_id AND conversation_id = NEW.id AND parent_id IS NULL
    );
END;

-- Full-text search (trigram: substring search, Cyrillic included) -----------
-- A reply is indexed once, when it leaves the 'streaming' status, so a
-- growing reply is not reindexed on every periodic save.

CREATE VIRTUAL TABLE messages_fts USING fts5(
    content, content = 'messages', content_rowid = 'id', tokenize = 'trigram'
);

CREATE TRIGGER messages_fts_insert AFTER INSERT ON messages
WHEN NEW.status <> 'streaming'
BEGIN
    INSERT INTO messages_fts (rowid, content) VALUES (NEW.id, NEW.content);
END;

CREATE TRIGGER messages_fts_unindex AFTER UPDATE OF content, status ON messages
WHEN OLD.status <> 'streaming'
BEGIN
    INSERT INTO messages_fts (messages_fts, rowid, content) VALUES ('delete', OLD.id, OLD.content);
END;

CREATE TRIGGER messages_fts_index AFTER UPDATE OF content, status ON messages
WHEN NEW.status <> 'streaming'
BEGIN
    INSERT INTO messages_fts (rowid, content) VALUES (NEW.id, NEW.content);
END;

CREATE TRIGGER messages_fts_delete AFTER DELETE ON messages
WHEN OLD.status <> 'streaming'
BEGIN
    INSERT INTO messages_fts (messages_fts, rowid, content) VALUES ('delete', OLD.id, OLD.content);
END;

CREATE VIRTUAL TABLE conversations_fts USING fts5(
    title, content = 'conversations', content_rowid = 'id', tokenize = 'trigram'
);

CREATE TRIGGER conversations_fts_insert AFTER INSERT ON conversations
BEGIN
    INSERT INTO conversations_fts (rowid, title) VALUES (NEW.id, NEW.title);
END;

CREATE TRIGGER conversations_fts_update AFTER UPDATE OF title ON conversations
BEGIN
    INSERT INTO conversations_fts (conversations_fts, rowid, title) VALUES ('delete', OLD.id, OLD.title);
    INSERT INTO conversations_fts (rowid, title) VALUES (NEW.id, NEW.title);
END;

CREATE TRIGGER conversations_fts_delete AFTER DELETE ON conversations
BEGIN
    INSERT INTO conversations_fts (conversations_fts, rowid, title) VALUES ('delete', OLD.id, OLD.title);
END;
