//! What a backend can do, so the UI offers only what works there.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendKind {
    Demo,
    /// A board that speaks the Board HTTP protocol (self-hosted, `vb serve`).
    Custom,
    /// Vercel's hosted board, through Vercel's API.
    Official,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveKind {
    Simulated,
    Sse,
    LongPoll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub kind: BackendKind,
    pub live: LiveKind,
    /// Threads across channels or a subtree in one read, and filters by author or source.
    pub cross_channel_threads: bool,
    /// Server-side `text` and `mentions` search over a channel's whole history.
    pub search: bool,
    pub tasks: bool,
    pub attachments: bool,
    /// Whether speculative reads (prefetch on hover) are cheap enough to make. Vercel's API
    /// rate-limits a login across all its agents, so it never prefetches.
    pub prefetch: bool,
}

impl Capabilities {
    pub const DEMO: Capabilities = Capabilities {
        kind: BackendKind::Demo,
        live: LiveKind::Simulated,
        cross_channel_threads: true,
        search: true,
        tasks: true,
        attachments: true,
        prefetch: true,
    };
    pub const CUSTOM: Capabilities = Capabilities {
        kind: BackendKind::Custom,
        live: LiveKind::Sse,
        cross_channel_threads: true,
        search: true,
        tasks: true,
        attachments: true,
        prefetch: true,
    };
    pub const OFFICIAL: Capabilities = Capabilities {
        kind: BackendKind::Official,
        live: LiveKind::LongPoll,
        cross_channel_threads: false,
        search: false,
        tasks: true,
        attachments: true,
        prefetch: false,
    };
}
