-- A machine database written by dtech-aidlc 2.43.0 (f72d230). {HUB} stands for the path of the hub.
CREATE TABLE ai_tests(hub TEXT NOT NULL, profile TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, profile));
CREATE TABLE app(key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT INTO "app" VALUES('port','7431');
CREATE TABLE assistant_actions(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT NOT NULL, state TEXT NOT NULL, at_ms INTEGER NOT NULL, json TEXT NOT NULL);
INSERT INTO "assistant_actions" VALUES(1,'{HUB}','4f5578c2-28eb-4d9f-84bb-0d8f27835dab','done',1798810560976,'{"action":{"kind":"edit_task","task":"t-0001","description":"Better text"},"target":["Local task","Text","feature",[],"Active",["local-intent"]],"result":"t-0001"}');
INSERT INTO "assistant_actions" VALUES(2,'{HUB}','4f5578c2-28eb-4d9f-84bb-0d8f27835dab','open',1798810561030,'{"action":{"kind":"create_task","title":"Open sample","type":"feature","repo_hints":[],"description":"Open"},"target":null}');
INSERT INTO "assistant_actions" VALUES(3,'{HUB}','30fea81b-a588-4d7d-8f94-b53c1f60b5e3','done',1798810561071,'{"action":{"kind":"host_command","command":"echo sample","folder":"/home/person/dtech-aidlc-files","limit_s":60,"reason":"A sample."},"target":null}');
INSERT INTO "assistant_actions" VALUES(4,'{HUB}','30fea81b-a588-4d7d-8f94-b53c1f60b5e3','done',1798810561200,'{"action":{"kind":"host_command","command":"exit 3","folder":"/home/person/dtech-aidlc-files","limit_s":60,"reason":"A sample."},"target":null}');
INSERT INTO "assistant_actions" VALUES(5,'{HUB}','30fea81b-a588-4d7d-8f94-b53c1f60b5e3','open',1798810561321,'{"action":{"kind":"host_command","command":"echo later","folder":"/home/person/dtech-aidlc-files","limit_s":60,"reason":"A sample."},"target":null}');
CREATE TABLE assistant_chats(hub TEXT NOT NULL, id TEXT NOT NULL, title TEXT NOT NULL,
  created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL,
  PRIMARY KEY(hub, id));
INSERT INTO "assistant_chats" VALUES('{HUB}','4f5578c2-28eb-4d9f-84bb-0d8f27835dab','First sample chat',1798810560907,1798810560937);
INSERT INTO "assistant_chats" VALUES('{HUB}','30fea81b-a588-4d7d-8f94-b53c1f60b5e3','Second sample chat',1798810560917,1798810560958);
CREATE TABLE assistant_memory(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT, state TEXT NOT NULL, text TEXT NOT NULL, at_ms INTEGER NOT NULL);
INSERT INTO "assistant_memory" VALUES(1,'{HUB}','4f5578c2-28eb-4d9f-84bb-0d8f27835dab','saved','Saved sample entry',1798810561040);
INSERT INTO "assistant_memory" VALUES(2,'{HUB}','4f5578c2-28eb-4d9f-84bb-0d8f27835dab','proposed','Proposed sample entry',1798810561061);
CREATE TABLE assistant_messages(id INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT NOT NULL, role TEXT NOT NULL, state TEXT NOT NULL, text TEXT NOT NULL,
  at_ms INTEGER NOT NULL);
INSERT INTO "assistant_messages" VALUES(1,'{HUB}','4f5578c2-28eb-4d9f-84bb-0d8f27835dab','person','done','What runs now?',1798810560927);
INSERT INTO "assistant_messages" VALUES(2,'{HUB}','4f5578c2-28eb-4d9f-84bb-0d8f27835dab','assistant','done','One intent waits.',1798810560937);
INSERT INTO "assistant_messages" VALUES(3,'{HUB}','30fea81b-a588-4d7d-8f94-b53c1f60b5e3','person','done','List the files.',1798810560948);
INSERT INTO "assistant_messages" VALUES(4,'{HUB}','30fea81b-a588-4d7d-8f94-b53c1f60b5e3','assistant','done','I proposed a command.',1798810560958);
CREATE TABLE audit(id INTEGER PRIMARY KEY, scope TEXT NOT NULL, log TEXT NOT NULL,
  json TEXT NOT NULL);
INSERT INTO "audit" VALUES(1,'{HUB}','settings','{"group":"general","key":"description","old":"","new":"Sample hub","actor":"local","via":"cli","at":"2027-01-01T13:36:00.635Z"}');
INSERT INTO "audit" VALUES(2,'{HUB}','settings','{"group":"workflow","key":"max_parallel","old":1,"new":2,"actor":"local","via":"cli","at":"2027-01-01T13:36:00.649Z"}');
INSERT INTO "audit" VALUES(3,'{HUB}','settings','{"group":"ai","key":"corp","old":null,"new":"endpoint","actor":"local","via":"cli","at":"2027-01-01T13:36:00.661Z"}');
INSERT INTO "audit" VALUES(4,'machine','settings','{"group":"access","key":"port","old":null,"new":7431,"actor":"local","via":"cli","at":"2027-01-01T13:36:00.677Z"}');
INSERT INTO "audit" VALUES(5,'{HUB}','extensions','{"layer":"hub","kind":"agent","name":"dtech-aidlc-tester","revision":"fnv1a64:0935f99b3d1d72f9:13","actor":"local","via":"board","at":"2027-01-01T13:36:00.686Z"}');
INSERT INTO "audit" VALUES(6,'{HUB}','removals','{"intent":"sample-removed","repos":[],"by":"board","via":"board","at":"2027-01-01T10:00:00.000Z"}');
INSERT INTO "audit" VALUES(7,'{HUB}','settings','{"group":"host_control","key":"on","old":false,"new":true,"actor":"person","via":"board","at":"2027-01-01T13:36:00.893Z"}');
INSERT INTO "audit" VALUES(8,'{HUB}','assistant','{"action":"edit_task","target":"t-0001","proposal":1,"chat":"4f5578c2-28eb-4d9f-84bb-0d8f27835dab","by":"person","via":"assistant","at":"2027-01-01T13:36:00.987Z"}');
INSERT INTO "audit" VALUES(9,'{HUB}','host','{"event":"confirmed","proposal":3,"chat":"30fea81b-a588-4d7d-8f94-b53c1f60b5e3","command":"echo sample","folder":"/home/person/dtech-aidlc-files","limit_s":60,"by":"person","via":"assistant","at":"2027-01-01T13:36:01.117Z"}');
INSERT INTO "audit" VALUES(10,'{HUB}','host','{"event":"finished","proposal":3,"chat":"30fea81b-a588-4d7d-8f94-b53c1f60b5e3","command":"echo sample","folder":"/home/person/dtech-aidlc-files","limit_s":60,"by":"person","via":"assistant","at":"2027-01-01T13:36:01.185Z","outcome":"done","exit":0,"reason":null,"left":false,"ms":68}');
INSERT INTO "audit" VALUES(11,'{HUB}','host','{"event":"confirmed","proposal":4,"chat":"30fea81b-a588-4d7d-8f94-b53c1f60b5e3","command":"exit 3","folder":"/home/person/dtech-aidlc-files","limit_s":60,"by":"person","via":"assistant","at":"2027-01-01T13:36:01.247Z"}');
INSERT INTO "audit" VALUES(12,'{HUB}','host','{"event":"finished","proposal":4,"chat":"30fea81b-a588-4d7d-8f94-b53c1f60b5e3","command":"exit 3","folder":"/home/person/dtech-aidlc-files","limit_s":60,"by":"person","via":"assistant","at":"2027-01-01T13:36:01.305Z","outcome":"done","exit":3,"reason":null,"left":false,"ms":58}');
CREATE TABLE events(id INTEGER PRIMARY KEY, root TEXT NOT NULL, ts TEXT, event TEXT,
  trace_id TEXT, span_id TEXT, session_id TEXT, stage TEXT, agent TEXT, model TEXT, via TEXT,
  origin TEXT, outcome TEXT, ms INTEGER, json TEXT NOT NULL);
CREATE TABLE host_control(hub TEXT PRIMARY KEY, is_on INTEGER NOT NULL,
  folders TEXT NOT NULL, "by" TEXT NOT NULL, at_ms INTEGER NOT NULL);
INSERT INTO "host_control" VALUES('{HUB}',1,'[]','person',1798810560893);
CREATE TABLE host_runs(action INTEGER PRIMARY KEY, hub TEXT NOT NULL,
  chat TEXT NOT NULL, marker INTEGER NOT NULL, state TEXT NOT NULL, started_ms INTEGER NOT NULL,
  ended_ms INTEGER, exit INTEGER, output TEXT NOT NULL, cut INTEGER NOT NULL);
INSERT INTO "host_runs" VALUES(3,'{HUB}','30fea81b-a588-4d7d-8f94-b53c1f60b5e3',125280,'done',1798810561117,1798810561185,0,'sample
',0);
INSERT INTO "host_runs" VALUES(4,'{HUB}','30fea81b-a588-4d7d-8f94-b53c1f60b5e3',232524,'done',1798810561247,1798810561305,3,'',0);
CREATE TABLE image_sessions(hub TEXT NOT NULL, task TEXT NOT NULL,
  session TEXT NOT NULL, config TEXT NOT NULL, tmp TEXT NOT NULL,
  PRIMARY KEY(hub, task, session));
CREATE TABLE images(id TEXT PRIMARY KEY, hub TEXT NOT NULL, kind TEXT NOT NULL,
  owner TEXT NOT NULL, name TEXT NOT NULL, type TEXT NOT NULL, bytes INTEGER NOT NULL,
  width INTEGER NOT NULL, height INTEGER NOT NULL, at_ms INTEGER NOT NULL);
CREATE TABLE imported_roots(path TEXT PRIMARY KEY, at TEXT NOT NULL);
INSERT INTO "imported_roots" VALUES('{HUB}','2027-01-01T13:36:00.548Z');
CREATE TABLE message_images(message INTEGER NOT NULL, image TEXT NOT NULL,
  position INTEGER NOT NULL, PRIMARY KEY(message, position));
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
INSERT INTO "meta" VALUES('machine_imported','2027-01-01T13:35:58.693Z');
CREATE TABLE roots(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL UNIQUE, hub INTEGER NOT NULL);
INSERT INTO "roots" VALUES(1,'{HUB}','hub',1);
CREATE TABLE runner(hub TEXT NOT NULL, intent TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, intent));
INSERT INTO "runner" VALUES('{HUB}','local-intent','{"state":"queued","stage":"plan","queued_at":1798810560623,"started_at":null,"pid":null,"spawns":0,"retries":0,"reason":null,"log":null,"exit":null,"timeout_ms":null,"ident":null,"ai":{},"session":null}');
CREATE TABLE session_live(hub TEXT NOT NULL, intent TEXT NOT NULL, json TEXT NOT NULL,
  PRIMARY KEY(hub, intent));
CREATE TABLE tasks(hub TEXT NOT NULL, id TEXT NOT NULL, n INTEGER, json TEXT NOT NULL,
  PRIMARY KEY(hub, id));
INSERT INTO "tasks" VALUES('{HUB}','t-0001',1,'{"id":"t-0001","title":"Local task","description":"Better text","type":"feature","status":"Active","repo_hints":[],"intents":["local-intent"]}');
CREATE TABLE usage_turns(root TEXT NOT NULL, session_id TEXT NOT NULL,
  source TEXT NOT NULL, turn INTEGER NOT NULL, owner TEXT NOT NULL, ts TEXT, input_tokens INTEGER,
  output_tokens INTEGER, cache_read_input_tokens INTEGER, cache_creation_input_tokens INTEGER,
  status TEXT, reason TEXT, PRIMARY KEY(root, session_id, source, turn));
CREATE INDEX events_root ON events(root);
CREATE INDEX events_trace ON events(root, trace_id);
CREATE INDEX events_session ON events(root, session_id);
CREATE INDEX assistant_messages_chat ON assistant_messages(hub, chat);
CREATE INDEX assistant_actions_chat ON assistant_actions(hub, chat);
CREATE INDEX images_owner ON images(hub, kind, owner);
CREATE INDEX host_runs_hub ON host_runs(hub, chat);
PRAGMA user_version = 4;
