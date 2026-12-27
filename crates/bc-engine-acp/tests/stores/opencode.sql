CREATE TABLE `session_v2` (
    `id` text PRIMARY KEY,
    `project_id` text NOT NULL,
    `workspace_id` text,
    `parent_id` text,
    `fork_session_id` text,
    `fork_boundary` text,
    `slug` text NOT NULL,
    `directory` text NOT NULL,
    `path` text,
    `title` text,
    `version` text NOT NULL,
    `share_url` text,
    `summary_additions` integer,
    `summary_deletions` integer,
    `summary_files` integer,
    `summary_diffs` text,
    `metadata` text,
    `cost` real DEFAULT 0 NOT NULL,
    `tokens_input` integer DEFAULT 0 NOT NULL,
    `tokens_output` integer DEFAULT 0 NOT NULL,
    `tokens_reasoning` integer DEFAULT 0 NOT NULL,
    `tokens_cache_read` integer DEFAULT 0 NOT NULL,
    `tokens_cache_write` integer DEFAULT 0 NOT NULL,
    `revert` text,
    `permission` text,
    `agent` text,
    `model` text,
    `time_created` integer NOT NULL,
    `time_updated` integer NOT NULL,
    `time_busy` integer,
    `time_idle` integer,
    `time_viewed` integer,
    `idle_outcome` text,
    `time_compacting` integer,
    `time_archived` integer,
    `time_suspended` integer,
    `resume_attempts` integer DEFAULT 0 NOT NULL,
    `doorbell` integer DEFAULT false NOT NULL
    );
CREATE TABLE `session_message` (
    `id` text PRIMARY KEY,
    `session_id` text NOT NULL,
    `type` text NOT NULL,
    `seq` integer NOT NULL,
    `time_created` integer NOT NULL,
    `time_updated` integer NOT NULL,
    `data` text NOT NULL
    );
CREATE TABLE `session_part` (
    `message_id` text NOT NULL,
    `session_id` text NOT NULL,
    `ordinal` integer NOT NULL,
    `type` text NOT NULL,
    `call_id` text,
    `time_created` integer NOT NULL,
    `time_updated` integer NOT NULL,
    `data` text NOT NULL,
    CONSTRAINT `session_part_pk` PRIMARY KEY(`message_id`, `ordinal`)
    );
CREATE UNIQUE INDEX `session_message_session_seq_idx` ON `session_message` (`session_id`,`seq`);
CREATE INDEX `session_message_session_type_seq_idx` ON `session_message` (`session_id`,`type`,`seq`);
CREATE INDEX `session_message_session_time_created_id_idx` ON `session_message` (`session_id`,`time_created`,`id`);
CREATE INDEX `session_message_time_created_idx` ON `session_message` (`time_created`);
CREATE INDEX `session_part_session_message_idx` ON `session_part` (`session_id`,`message_id`,`ordinal`);
CREATE INDEX `session_v2_parent_time_updated_idx` ON `session_v2` (`parent_id`,`time_updated`);
INSERT INTO session_v2(id,project_id,slug,directory,path,title,version,cost,tokens_input,tokens_output,tokens_reasoning,tokens_cache_read,tokens_cache_write,time_created,time_updated,time_busy,time_idle,idle_outcome,resume_attempts,doorbell) VALUES('ses_d47f01661ffeSWRKIWXWBlyuPx','5878887f337ed831c4e7c7a783e1f9c349e3f205','shiny-engine','/home/me/project','','Title','2.6.7',0.0,230,115,0,0,0,1798384380321,1798384395961,1798384395941,1798384395965,'succeeded',0,0);
INSERT INTO session_v2(id,project_id,parent_id,slug,directory,path,title,version,cost,tokens_input,tokens_output,tokens_reasoning,tokens_cache_read,tokens_cache_write,agent,time_created,time_updated,time_busy,time_idle,idle_outcome,resume_attempts,doorbell) VALUES('ses_d47f009a3ffeiauCrI02zSiMQZ','5878887f337ed831c4e7c7a783e1f9c349e3f205','ses_d47f01661ffeSWRKIWXWBlyuPx','quiet-meadow','/home/me/project','','Count the lines','2.6.7',0.0,20,10,0,0,0,'general',1798384383581,1798384383665,1798384383585,1798384383668,'succeeded',0,0);
INSERT INTO session_v2(id,project_id,fork_session_id,fork_boundary,slug,directory,path,title,version,cost,tokens_input,tokens_output,tokens_reasoning,tokens_cache_read,tokens_cache_write,time_created,time_updated,time_busy,time_idle,idle_outcome,resume_attempts,doorbell) VALUES('ses_d47efcf22ffeeV87g3zH62UMx0','5878887f337ed831c4e7c7a783e1f9c349e3f205','ses_d47f01661ffeSWRKIWXWBlyuPx','{"type":"through","messageID":"msg_2b81026bd001DpNQcQwCKx1SSo"}','crisp-eagle','/home/me/project','','Title (fork #1)','2.6.7',0.0,20,10,0,0,0,1798384398606,1798384399029,1798384398881,1798384399033,'succeeded',0,0);
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80fe9a500120olns8zuTysdk','ses_d47f01661ffeSWRKIWXWBlyuPx','user',4,1798384380350,1798384380351,'{"time":{"created":1798384380350},"text":"SCENE RUN please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80fe9d0001EjUJad92Bt6vij','ses_d47f01661ffeSWRKIWXWBlyuPx','assistant',7,1798384380372,1798384380641,'{"text": "\u2026"}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80fed600011U4pNVmkQxb3C1','ses_d47f01661ffeSWRKIWXWBlyuPx','user',28,1798384381289,1798384381289,'{"time":{"created":1798384381289},"text":"SCENE EDIT please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80ff05c001SeYoJOmyqxM3Hs','ses_d47f01661ffeSWRKIWXWBlyuPx','user',54,1798384382053,1798384382054,'{"time":{"created":1798384382053},"text":"SCENE FAIL please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80ff313001YhdxpLAxVUGk5v','ses_d47f01661ffeSWRKIWXWBlyuPx','user',72,1798384382746,1798384382746,'{"time":{"created":1798384382746},"text":"SCENE PLAN please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80ff63f0013kFKFobpQDVPAK','ses_d47f01661ffeSWRKIWXWBlyuPx','user',106,1798384383566,1798384383566,'{"time":{"created":1798384383566},"text":"SCENE SUB please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80ff65e002oNBSyJimiyuEKv','ses_d47f009a3ffeiauCrI02zSiMQZ','user',4,1798384383588,1798384383589,'{"time":{"created":1798384383588},"text":"You are a subagent spawned by another session.\nSCENE RUN please"}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80ff667001fzPzazecIoCAJ7','ses_d47f009a3ffeiauCrI02zSiMQZ','assistant',5,1798384383592,1798384383651,'{"text": "\u2026"}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80ff8dc001Xix0WB7KAoMppq','ses_d47f01661ffeSWRKIWXWBlyuPx','user',134,1798384384257,1798384384258,'{"time":{"created":1798384384257},"text":"SCENE PICTURE what is it","files":[{"data":"iVBORw0KGgoAAAANSUhEUgAAACgAAAAoCAIAAAADnC86AAAAL0lEQVR4nO3NMQ0AAAgDsGmafwHIwgQJT5P+zbQvIhaLxWKxWCwWi8VisVgsFt9ZZ2RTand3OIAAAAAASUVORK5CYII=","mime":"image/png","source":{"type":"inline"},"name":"image"}]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b80ffaa8001LozbHp4ghIexys','ses_d47f01661ffeSWRKIWXWBlyuPx','user',144,1798384384688,1798384384688,'{"time":{"created":1798384384688},"text":"SCENE BACK please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810166e00126Vu8O4iCc7Zb8','ses_d47f01661ffeSWRKIWXWBlyuPx','user',190,1798384391805,1798384391806,'{"time":{"created":1798384391805},"text":"SCENE SLOW please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b8102366001u4rq4zR2105YCQ','ses_d47f01661ffeSWRKIWXWBlyuPx','user',204,1798384395118,1798384395118,'{"time":{"created":1798384395118},"text":"SCENE BROKEN please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b81026a1001ztGlFLTR0tV1Ar','ses_d47f01661ffeSWRKIWXWBlyuPx','user',210,1798384395945,1798384395945,'{"time":{"created":1798384395945},"text":"SCENE HELLO again","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_4','ses_d47efcf22ffeeV87g3zH62UMx0','user',4,1798384380350,1798384380351,'{"time":{"created":1798384380350},"text":"SCENE RUN please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_7','ses_d47efcf22ffeeV87g3zH62UMx0','assistant',7,1798384380372,1798384380641,'{"text": "\u2026"}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_28','ses_d47efcf22ffeeV87g3zH62UMx0','user',28,1798384381289,1798384381289,'{"time":{"created":1798384381289},"text":"SCENE EDIT please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_54','ses_d47efcf22ffeeV87g3zH62UMx0','user',54,1798384382053,1798384382054,'{"time":{"created":1798384382053},"text":"SCENE FAIL please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_72','ses_d47efcf22ffeeV87g3zH62UMx0','user',72,1798384382746,1798384382746,'{"time":{"created":1798384382746},"text":"SCENE PLAN please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_106','ses_d47efcf22ffeeV87g3zH62UMx0','user',106,1798384383566,1798384383566,'{"time":{"created":1798384383566},"text":"SCENE SUB please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_134','ses_d47efcf22ffeeV87g3zH62UMx0','user',134,1798384384257,1798384384258,'{"time":{"created":1798384384257},"text":"SCENE PICTURE what is it","files":[{"data":"iVBORw0KGgoAAAANSUhEUgAAACgAAAAoCAIAAAADnC86AAAAL0lEQVR4nO3NMQ0AAAgDsGmafwHIwgQJT5P+zbQvIhaLxWKxWCwWi8VisVgsFt9ZZ2RTand3OIAAAAAASUVORK5CYII=","mime":"image/png","source":{"type":"inline"},"name":"image"}]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_144','ses_d47efcf22ffeeV87g3zH62UMx0','user',144,1798384384688,1798384384688,'{"time":{"created":1798384384688},"text":"SCENE BACK please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_190','ses_d47efcf22ffeeV87g3zH62UMx0','user',190,1798384391805,1798384391806,'{"time":{"created":1798384391805},"text":"SCENE SLOW please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_204','ses_d47efcf22ffeeV87g3zH62UMx0','user',204,1798384395118,1798384395118,'{"time":{"created":1798384395118},"text":"SCENE BROKEN please","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810310d001VQEbITVh4izsoy_210','ses_d47efcf22ffeeV87g3zH62UMx0','user',210,1798384395945,1798384395945,'{"time":{"created":1798384395945},"text":"SCENE HELLO again","files":[]}');
INSERT INTO session_message(id,session_id,type,seq,time_created,time_updated,data) VALUES('msg_2b810320d0018ZgNSw5loGlteD','ses_d47efcf22ffeeV87g3zH62UMx0','user',222,1798384398894,1798384398894,'{"time":{"created":1798384398894},"text":"SCENE RUN again","files":[]}');
INSERT INTO session_part(message_id,session_id,ordinal,type,time_created,time_updated,data) VALUES('msg_2b80fe9d0001EjUJad92Bt6vij','ses_d47f01661ffeSWRKIWXWBlyuPx',0,'reasoning',1798384380427,1798384380432,'{"type":"reasoning","text":"I should count the lines.","native":{"reasoningField":"reasoning_content"},"time":{"created":1798384380427,"completed":1798384380432}}');
INSERT INTO session_part(message_id,session_id,ordinal,type,time_created,time_updated,data) VALUES('msg_2b80fe9d0001EjUJad92Bt6vij','ses_d47f01661ffeSWRKIWXWBlyuPx',1,'text',1798384380429,1798384380435,'{"type":"text","text":"I count the lines first."}');
INSERT INTO session_part(message_id,session_id,ordinal,type,call_id,time_created,time_updated,data) VALUES('msg_2b80fe9d0001EjUJad92Bt6vij','ses_d47f01661ffeSWRKIWXWBlyuPx',2,'tool','call_1798384380378043536',1798384380430,1798384380634,'{"type":"tool","id":"call_1798384380378043536","name":"shell","executed":false,"state":{"status":"completed","input":{"command":"wc -l notes.txt"},"content":[{"type":"text","text":"3 notes.txt\n"}],"metadata":{"status":"completed","truncated":false,"exit":0}},"time":{"created":1798384380430,"ran":1798384380434,"completed":1798384380634}}');
INSERT INTO session_part(message_id,session_id,ordinal,type,time_created,time_updated,data) VALUES('msg_2b80feae900171Wt61gdWPCusE','ses_d47f01661ffeSWRKIWXWBlyuPx',0,'text',1798384380660,1798384380662,'{"type":"text","text":"It has 3 lines."}');
INSERT INTO session_part(message_id,session_id,ordinal,type,call_id,time_created,time_updated,data) VALUES('msg_2b80fed6b001xMARpEriBMNHEq','ses_d47f01661ffeSWRKIWXWBlyuPx',0,'tool','call_1798384381295673405',1798384381299,1798384381304,'{"type":"tool","id":"call_1798384381295673405","name":"read","executed":false,"state":{"status":"completed","input":{"path":"/home/me/project/notes.txt"},"content":[{"type":"text","text":"Read file /home/me/project/notes.txt, lines 1-3\n1: alpha\n2: beta\n3: gamma"}],"metadata":{"truncated":false}},"time":{"created":1798384381299,"ran":1798384381301,"completed":1798384381304}}');
INSERT INTO session_part(message_id,session_id,ordinal,type,call_id,time_created,time_updated,data) VALUES('msg_2b80fed800016OBnKeF1YO7P8F','ses_d47f01661ffeSWRKIWXWBlyuPx',0,'tool','call_1798384381316502555',1798384381360,1798384381367,'{"text": "\u2026"}');
