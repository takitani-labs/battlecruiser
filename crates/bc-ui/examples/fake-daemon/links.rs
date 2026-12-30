use bc_proto::{
    CallError, ErrorCode, LinkId, LinkSource, LinkSyncConfig, LinkSyncStatus, Millis, ProjectId,
    Reply, SavedLink, ThreadId, link_mark,
};

pub struct Links {
    pub list: Vec<SavedLink>,
    pub config: LinkSyncConfig,
    pub status: LinkSyncStatus,
    next_id: i64,
}

impl Default for Links {
    fn default() -> Self {
        Self {
            list: vec![],
            config: LinkSyncConfig::default(),
            status: LinkSyncStatus::default(),
            next_id: 1,
        }
    }
}

impl Links {
    pub fn sample(now: Millis) -> Self {
        let list = vec![
            SavedLink {
                id: LinkId(1),
                url: "https://x.com/karpathy/status/1900000000000000001".into(),
                canonical: "x:status:1900000000000000001".into(),
                source: LinkSource::Phone,
                title: "@karpathy: Minimal Rust tokenizer 10x faster than Python".into(),
                author: "Andrej Karpathy (@karpathy)".into(),
                body: "Just benchmarked a zero-allocation BPE tokenizer written in Rust with SIMD pre-tokenization. Drops preprocessing latency under 1ms on laptop CPU.\n\nCheck the repo and benchmarks below.".into(),
                expanded_urls: vec!["https://github.com/karpathy/rustbpe".into()],
                note: "investigate for battlecruiser search ranking".into(),
                project: Some(ProjectId(1)),
                summary: "Tokenizer BPE minimalista em Rust com SIMD que derruba a latencia de pre-processamento abaixo de 1ms.".into(),
                noise: false,
                noise_reason: String::new(),
                content_saved: true,
                triaged: true,
                archived: false,
                enriched: true,
                created_at: now - 25 * 60_000,
                updated_at: now - 25 * 60_000,
                used_in: vec![],
            },
            SavedLink {
                id: LinkId(2),
                url: "https://x.com/zeddotdev/status/1900000000000000002".into(),
                canonical: "x:status:1900000000000000002".into(),
                source: LinkSource::Bookmarks,
                title: "@zeddotdev: GPUI uniform_list variable row caching patterns".into(),
                author: "Zed (@zeddotdev)".into(),
                body: "Notes on keeping GPUI frame times under 4ms with 10k rows: avoid per-frame allocations inside uniform_list closures and cache folded strings.".into(),
                expanded_urls: vec!["https://zed.dev/blog/gpui-performance".into()],
                note: String::new(),
                project: Some(ProjectId(1)),
                summary: "Padroes de cache no uniform_list do GPUI para manter frames abaixo de 4ms com 10k linhas.".into(),
                noise: false,
                noise_reason: String::new(),
                content_saved: true,
                triaged: true,
                archived: false,
                enriched: true,
                created_at: now - 3 * 3_600_000,
                updated_at: now - 3 * 3_600_000,
                used_in: vec![ThreadId(1)],
            },
            SavedLink {
                id: LinkId(3),
                url: "https://github.com/anthropics/claude-code".into(),
                canonical: "https://github.com/anthropics/claude-code".into(),
                source: LinkSource::Phone,
                title: "anthropics/claude-code: Agentic coding CLI".into(),
                author: String::new(),
                body: "New stream-json flags for structured tool outputs and subagent metadata.".into(),
                expanded_urls: vec![],
                note: "compare with bc-engine-claude".into(),
                project: None,
                summary: String::new(),
                noise: false,
                noise_reason: String::new(),
                content_saved: false,
                triaged: false,
                archived: false,
                enriched: true,
                created_at: now - 12 * 3_600_000,
                updated_at: now - 12 * 3_600_000,
                used_in: vec![],
            },
            SavedLink {
                id: LinkId(4),
                url: "https://x.com/tailscale/status/1900000000000000004".into(),
                canonical: "x:status:1900000000000000004".into(),
                source: LinkSource::Bookmarks,
                title: "@tailscale: Automatic HTTPS certs for local tailnet services".into(),
                author: "Tailscale (@tailscale)".into(),
                body: "Using tailscale cert with local daemons so mobile PWAs work cleanly over HTTPS.".into(),
                expanded_urls: vec!["https://tailscale.com/kb/1153/enabling-https".into()],
                note: "already shipped in milestone 6".into(),
                project: None,
                summary: String::new(),
                noise: false,
                noise_reason: String::new(),
                content_saved: false,
                triaged: false,
                archived: true,
                enriched: true,
                created_at: now - 4 * 86_400_000,
                updated_at: now - 4 * 86_400_000,
                used_in: vec![],
            },
        ];
        Self {
            next_id: 5,
            list,
            config: LinkSyncConfig::default(),
            status: LinkSyncStatus {
                syncing: false,
                last_at: Some(now - 10 * 60_000),
                last_added: 2,
                last_error: None,
                triaging: 0,
            },
        }
    }

    pub fn inbox_count(&self) -> u64 {
        self.list.iter().filter(|l| !l.archived).count() as u64
    }

    pub fn save(
        &mut self,
        url: String,
        title: Option<String>,
        note: Option<String>,
        source: LinkSource,
        project: Option<ProjectId>,
        now: Millis,
    ) -> SavedLink {
        let id = LinkId(self.next_id);
        self.next_id += 1;
        let saved = SavedLink {
            id,
            canonical: url.clone(),
            url,
            source,
            title: title.unwrap_or_default(),
            author: String::new(),
            body: String::new(),
            expanded_urls: vec![],
            note: note.unwrap_or_default(),
            project,
            summary: String::new(),
            noise: false,
            noise_reason: String::new(),
            content_saved: self.config.save_content,
            triaged: false,
            archived: false,
            enriched: true,
            created_at: now,
            updated_at: now,
            used_in: vec![],
        };
        self.list.insert(0, saved.clone());
        saved
    }

    pub fn update(
        &mut self,
        id: LinkId,
        note: Option<String>,
        archived: Option<bool>,
        project: Option<ProjectId>,
        clear_project: bool,
        noise: Option<bool>,
    ) -> Result<SavedLink, CallError> {
        let Some(item) = self.list.iter_mut().find(|l| l.id == id) else {
            return Err(CallError {
                code: ErrorCode::NotFound,
                message: "No such link.".into(),
            });
        };
        if let Some(note) = note {
            item.note = note;
        }
        if let Some(archived) = archived {
            item.archived = archived;
        }
        if clear_project {
            item.project = None;
        } else if project.is_some() {
            item.project = project;
        }
        if let Some(noise) = noise {
            item.noise = noise;
            if !noise {
                item.noise_reason.clear();
            }
        }
        Ok(item.clone())
    }

    pub fn delete(&mut self, id: LinkId) -> Result<(), CallError> {
        let before = self.list.len();
        self.list.retain(|l| l.id != id);
        if self.list.len() == before {
            return Err(CallError {
                code: ErrorCode::NotFound,
                message: "No such link.".into(),
            });
        }
        Ok(())
    }

    pub fn attach(&mut self, id: LinkId, thread: Option<ThreadId>) -> Result<Reply, CallError> {
        let Some(item) = self.list.iter_mut().find(|l| l.id == id) else {
            return Err(CallError {
                code: ErrorCode::NotFound,
                message: "No such link.".into(),
            });
        };
        if let Some(t) = thread
            && !item.used_in.contains(&t)
        {
            item.used_in.insert(0, t);
        }
        let mark = link_mark(item.id.0 as u64, &item.display_title(), &item.url);
        Ok(Reply::LinkMark(mark))
    }

    pub fn triage(&mut self, id: Option<LinkId>) -> Vec<SavedLink> {
        let mut updated = Vec::new();
        for item in &mut self.list {
            if item.archived {
                continue;
            }
            if id.is_some() && Some(item.id) != id {
                continue;
            }
            if id.is_none() && item.triaged {
                continue;
            }
            if item.summary.is_empty() {
                item.summary = format!("Resumo automatico de {}.", item.display_title());
            }
            item.triaged = true;
            if self.config.save_content {
                item.content_saved = true;
            }
            updated.push(item.clone());
        }
        updated
    }

    pub fn sync_sample(&mut self, now: Millis) -> SavedLink {
        let id = LinkId(self.next_id);
        self.next_id += 1;
        let saved = SavedLink {
            id,
            url: format!("https://x.com/rustlang/status/19000000000000000{}", id.0),
            canonical: format!("x:status:19000000000000000{}", id.0),
            source: LinkSource::Bookmarks,
            title: format!("@rustlang: Synced bookmark #{} from Chrome", id.0),
            author: "Rust (@rustlang)".into(),
            body: "Freshly synced X bookmark ready to attach to any project investigation.".into(),
            expanded_urls: vec!["https://blog.rust-lang.org/".into()],
            note: String::new(),
            project: None,
            summary: String::new(),
            noise: false,
            noise_reason: String::new(),
            content_saved: self.config.save_content,
            triaged: false,
            archived: false,
            enriched: true,
            created_at: now,
            updated_at: now,
            used_in: vec![],
        };
        self.list.insert(0, saved.clone());
        self.status = LinkSyncStatus {
            syncing: false,
            last_at: Some(now),
            last_added: 1,
            last_error: None,
            triaging: 0,
        };
        saved
    }
}
