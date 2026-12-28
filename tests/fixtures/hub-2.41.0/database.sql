-- A machine database written by dtech-aidlc 2.41.0. {HUB} stands for the path of the hub.
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE imported_roots(path TEXT PRIMARY KEY, at TEXT NOT NULL);
CREATE TABLE roots(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL UNIQUE, hub INTEGER NOT NULL);
CREATE TABLE app(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE audit(id INTEGER PRIMARY KEY, scope TEXT NOT NULL, log TEXT NOT NULL,
  json TEXT NOT NULL);
CREATE TABLE tasks(hub TEXT NOT NULL, id TEXT NOT NULL, n INTEGER, json TEXT NOT NULL,
  PRIMARY KEY(hub, id));
CREATE TABLE runner(hub TEXT NOT NULL, intent TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, intent));
CREATE TABLE ai_tests(hub TEXT NOT NULL, profile TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, profile));
CREATE TABLE events(id INTEGER PRIMARY KEY, root TEXT NOT NULL, ts TEXT, event TEXT,
  trace_id TEXT, span_id TEXT, session_id TEXT, stage TEXT, agent TEXT, model TEXT, via TEXT,
  origin TEXT, outcome TEXT, ms INTEGER, json TEXT NOT NULL);
CREATE INDEX events_root ON events(root);
CREATE INDEX events_trace ON events(root, trace_id);
CREATE INDEX events_session ON events(root, session_id);
CREATE TABLE usage_turns(root TEXT NOT NULL, session_id TEXT NOT NULL,
  source TEXT NOT NULL, turn INTEGER NOT NULL, owner TEXT NOT NULL, ts TEXT, input_tokens INTEGER,
  output_tokens INTEGER, cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER,
  status TEXT, reason TEXT, PRIMARY KEY(root, session_id, source, turn));
CREATE TABLE session_live(hub TEXT NOT NULL, intent TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, intent));
CREATE TABLE assistant_chats(hub TEXT NOT NULL, id TEXT NOT NULL, title TEXT NOT NULL,
  created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL,
  PRIMARY KEY(hub, id));
CREATE TABLE assistant_messages(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT NOT NULL, role TEXT NOT NULL, state TEXT NOT NULL, text TEXT NOT NULL,
  at_ms INTEGER NOT NULL);
CREATE INDEX assistant_messages_chat ON assistant_messages(hub, chat);
CREATE TABLE assistant_actions(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT NOT NULL, state TEXT NOT NULL, at_ms INTEGER NOT NULL, json TEXT NOT NULL);
CREATE INDEX assistant_actions_chat ON assistant_actions(hub, chat);
CREATE TABLE assistant_memory(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT, state TEXT NOT NULL, text TEXT NOT NULL, at_ms INTEGER NOT NULL);
INSERT INTO "audit" VALUES(1,'{HUB}','settings','{"group":"ai","key":"corp","old":null,"new":"endpoint","actor":"local","via":"cli","at":"2026-12-28T11:40:39.154Z"}');
INSERT INTO "audit" VALUES(2,'{HUB}','settings','{"group":"ai","key":"active","old":"machine","new":"corp","actor":"local","via":"cli","at":"2026-12-28T11:40:39.170Z"}');
INSERT INTO "imported_roots" VALUES('{HUB}','2026-12-28T11:40:39.143Z');
INSERT INTO "meta" VALUES('machine_imported','2026-12-28T11:40:39.117Z');
INSERT INTO "roots" VALUES(1,'{HUB}','hub',1);
INSERT INTO "runner" VALUES('{HUB}','old-intent','{"state":"queued","stage":"plan","queued_at":1798458039208,"started_at":null,"pid":null,"spawns":0,"retries":0,"reason":null,"log":null,"exit":null,"timeout_ms":null,"ident":null,"ai":{},"session":null}');
INSERT INTO "tasks" VALUES('{HUB}','t-0001',1,'{"id":"t-0001","title":"Old task","description":"Text","type":"feature","status":"Active","repo_hints":[],"intents":["old-intent"]}');
PRAGMA user_version = 2;
