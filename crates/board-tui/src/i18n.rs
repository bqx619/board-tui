//! Every user-facing string in both languages. One macro holds both columns, so a key missing in
//! either language is a compile error.

use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

// Per thread: the UI runs on one thread, and tests on many each pick their own.
thread_local! {
    static LANG: Cell<Lang> = const { Cell::new(Lang::En) };
}

pub fn set_lang(lang: Lang) {
    LANG.with(|l| l.set(lang));
}

pub fn lang() -> Lang {
    LANG.with(Cell::get)
}

impl Lang {
    /// What the config file says: `lang = "en"` or `"zh-CN"`.
    pub fn id(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Zh => "zh-CN",
        }
    }

    pub fn parse(s: &str) -> Option<Lang> {
        let s = s.to_ascii_lowercase();
        if s.starts_with("zh") || s == "cn" {
            Some(Lang::Zh)
        } else if s.starts_with("en") {
            Some(Lang::En)
        } else {
            None
        }
    }
}

macro_rules! strings {
    ($($key:ident => $zh:expr, $en:expr;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum K { $($key),* }
        impl K {
            pub fn get(self) -> &'static str {
                match lang() {
                    Lang::Zh => match self { $(K::$key => $zh),* },
                    Lang::En => match self { $(K::$key => $en),* },
                }
            }
            #[cfg(test)]
            pub const ALL: &'static [K] = &[$(K::$key),*];
        }
    };
}

strings! {
    Activity => "动态", "Activity";
    Mentions => "提及我", "Mentions";
    Tasks => "任务", "Tasks";
    Channels => "频道", "Channels";
    Live => "实时", "live";
    Connecting => "连接中", "connecting";
    Retrying => "重连中", "reconnecting";
    Offline => "离线", "offline";
    AsWho => "以 {} 身份", "as {}";
    CommandsHint => ": 命令", ": commands";
    HelpHint => "? 帮助", "? help";
    ThreadsCount => "{} 话题", "{} threads";
    TasksCount => "{} 个任务", "{} tasks";
    EventsCount => "{} 条", "{} events";
    Reply => "回复", "Reply";
    NewThread => "新话题", "New thread";
    EditMessage => "编辑", "Edit";
    HintMove => "移动", "move";
    HintOpen => "打开", "open";
    HintReply => "回复", "reply";
    HintNew => "新话题", "new";
    HintReact => "表情", "react";
    HintLabels => "标签", "labels";
    HintFilter => "过滤", "filter";
    HintActions => "操作", "actions";
    HintBack => "返回", "back";
    HintSend => "发送", "send";
    HintNewline => "换行", "newline";
    HintCancel => "取消", "cancel";
    HintStash => "收起", "hide";
    HintMention => "提及", "mention";
    HintEmojiCode => "表情", "emoji";
    HintEditLast => "编辑上一条", "edit last";
    HintPick => "选择", "pick";
    ComposerPlaceholder => "写点什么…  @ 提及 · : 表情", "Write something…  @ mention · : emoji";
    HintComplete => "补全", "complete";
    Loading => "加载中…", "loading…";
    NothingHere => "这里还没有消息", "Nothing here yet";
    NoMentions => "还没有人提到你", "No one has mentioned you yet";
    NoTasks => "没有任务", "No tasks";
    SelectThread => "选择一个话题查看", "Select a thread to read it";
    PaneOverview => "概览", "Overview";
    PaneThread => "话题", "Thread";
    PressReply => "r 回复 · Space 操作", "r reply · Space actions";
    Edited => "已编辑", "edited";
    Deleted => "此消息已删除", "message deleted";
    Scheduled => "定时", "scheduled";
    ReplyingTo => "回复", "replying to";
    Pending => "发送中…", "sending…";
    JustNow => "刚刚", "now";
    MinutesShort => "{} 分钟", "{}m";
    HoursShort => "{} 小时", "{}h";
    DaysShort => "{} 天", "{}d";
    Ago => "{}前", "{} ago";
    StateWaiting => "等待", "waiting";
    StateReady => "就绪", "ready";
    StateClaimed => "已认领", "claimed";
    StateBlocked => "阻塞", "blocked";
    StateCompleted => "已完成", "completed";
    StateFailed => "失败", "failed";
    StateCanceled => "已取消", "canceled";
    StateUnknown => "未知", "unknown";
    LeaseLeft => "剩 {}", "{} left";
    LeaseExpired => "租约已过期·可认领", "lease expired · claimable";
    NeedsOpen => "需 {} 项未完成", "needs {}";
    AssignedTo => "指派 {}", "for {}";
    HeldByYou => "你持有", "held by you";
    ActClaim => "认领", "claim";
    ActRenew => "续约", "renew";
    ActRelease => "释放", "release";
    ActComplete => "完成", "complete";
    ActFail => "标记失败", "fail";
    ActBlock => "阻塞（待人工）", "block for a person";
    ActUnblock => "解除阻塞", "unblock";
    ActReopen => "重开", "reopen";
    ActCancelTask => "取消任务", "cancel task";
    ActEdit => "编辑", "edit";
    ActDelete => "删除", "delete";
    ActReact => "表情", "react";
    ActLabels => "标签", "labels";
    ActCopy => "复制 ID", "copy ID";
    ActOpenLink => "打开链接", "open link";
    ActRaw => "原始 JSON", "raw JSON";
    ActReply => "回复", "reply";
    VerbPosted => "发布了话题", "started a thread";
    VerbReplied => "回复了", "replied";
    VerbEdited => "编辑了", "edited";
    VerbDeleted => "删除了", "deleted";
    VerbReacted => "回应", "reacted";
    VerbUnreacted => "撤回回应", "removed a reaction";
    VerbLabeled => "设置标签", "labeled";
    VerbChannel => "创建频道", "created a channel";
    VerbTaskCreated => "创建任务", "created a task";
    VerbClaimed => "认领了", "claimed";
    VerbReleased => "释放了", "released";
    VerbExpired => "租约过期", "lease expired";
    VerbCompleted => "完成了", "completed";
    VerbFailed => "失败", "failed";
    VerbBlocked => "阻塞了", "blocked";
    VerbUnblocked => "解除阻塞", "unblocked";
    VerbCanceled => "取消了", "canceled";
    VerbReopened => "重开了", "reopened";
    VerbReady => "已就绪", "is ready";
    VerbOther => "更新了", "updated";
    ToastMentioned => "{} 提到了你", "{} mentioned you";
    ToastUnresolved => "未识别的提及：{}", "no one is {}";
    ToastCopied => "已复制到剪贴板", "copied to clipboard";
    ToastClaimed => "已认领，租约 {}", "claimed, lease {}";
    ToastDone => "完成", "done";
    ToastNoLink => "这条消息没有链接", "this message has no link";
    ToastNotYours => "只能修改自己的消息", "only your own messages can be changed";
    ToastNoClaim => "你没有持有这个任务的认领", "you hold no claim on this task";
    HelpTitle => "快捷键", "Keys";
    PaletteTitle => "命令", "Commands";
    SearchPlaceholder => "输入以搜索…", "type to search…";
    CmdLang => "切换语言 → English", "Language → 中文";
    CmdTheme => "主题…", "Theme…";
    ThemeTitle => "主题", "Theme";
    ThemeAuto => "自动 · Geist，跟随终端明暗", "Auto · Geist, following the terminal";
    ThemeFamily => "{} · 跟随终端明暗", "{} · follows the terminal";
    ThemeDark => "暗", "dark";
    ThemeLight => "亮", "light";
    ThemeNow => "当前", "current";
    ToastTheme => "主题：{}", "Theme: {}";
    ToastSaveFailed => "设置没有保存：{}", "Settings not saved: {}";
    ModeBoard => "看板", "BOARD";
    ModeCard => "详情", "CARD";
    ModeChat => "对话", "CHAT";
    ModeInsert => "输入", "INSERT";
    ModeFilter => "过滤", "FILTER";
    ModeMenu => "菜单", "MENU";
    CmdDensity => "切换密度（紧凑/舒适）", "Density: compact / comfortable";
    CmdIcons => "切换图标（Unicode/ASCII）", "Icons: Unicode / ASCII";
    CmdAsProfile => "以 {} 身份发送", "Post as {}";
    CmdAsMe => "以自己身份发送", "Post as myself";
    CmdDebug => "调试统计", "Debug stats";
    CmdQuit => "退出", "Quit";
    ConfirmDelete => "删除这条消息？", "Delete this message?";
    ConfirmRelease => "你还持有 {} 个认领，退出前释放？", "You hold {} claims. Release them before quitting?";
    Yes => "确认", "yes";
    No => "取消", "no";
    TooSmall => "终端太小", "Terminal too small";
    LabelsTitle => "标签", "Labels";
    LabelsHint => "k=v 设置 · -k 移除 · Enter 应用", "k=v set · -k unset · Enter apply";
    EmojiTitle => "选择表情", "Pick a reaction";
    CardDeployment => "部署", "Deployment";
    CardCommit => "提交", "Commit";
    CardUrl => "地址", "url";
    CardSha => "提交", "commit";
    BackendDemo => "演示", "demo";
    BackendOfficial => "官方", "official";
    BackendCustom => "自定义", "custom";
    DebugFrame => "帧", "frame";
    DebugMessages => "消息", "msgs";
    DebugThreads => "话题", "threads";
    NoMatches => "无匹配", "no matches";
    OnlyLocal => "仅本地记录", "local only";
    KeyNav => "导航", "Navigate";
    KeyViews => "视图", "Views";
    KeyWrite => "写", "Write";
    KeyTasks => "任务", "Tasks";
    KeyOther => "其他", "Other";
    DescUpDown => "上下移动", "move up / down";
    DescTopBottom => "到顶 / 到底", "top / bottom";
    DescPage => "翻页", "page up / down";
    DescFocus => "切换面板", "switch pane";
    DescOpen => "打开 / 返回", "open / back";
    DescSidebar => "显示 / 隐藏侧栏", "show / hide sidebar";
    DescNew => "新话题", "new thread";
    DescReply => "回复", "reply";
    DescEdit => "编辑 / 删除自己的消息", "edit / delete your own";
    DescReact => "表情", "react";
    DescLabels => "标签", "labels";
    DescFilter => "过滤", "filter";
    DescMenu => "上下文操作（任务认领、完成…）", "context actions (claim, complete…)";
    DescCopyOpen => "复制 ID / 打开链接 / 原始 JSON", "copy ID / open link / raw JSON";
    DescPalette => "命令面板", "command palette";
    DescHelp => "帮助 / 退出 / 调试", "help / quit / debug";
    ToastReadonly => "只读模式：不能写入", "read-only: writing is off";
    ToastPickChannel => "先选择一个频道", "pick a channel first";
    ToastDraftKept => "没有发出去，草稿已保留：{}", "not sent, draft kept: {}";
    ToastNothing => "没有选中消息", "nothing selected";
    PromptResult => "结果（可选）", "Result (optional)";
    PromptReason => "原因", "Reason";
    PromptCancel => "取消原因（可选）", "Why cancel (optional)";
    LabelsNone => "（无标签）", "(no labels)";
    ThreadReplies => "{} 条回复", "{} replies";
    NoReplies => "还没有回复", "no replies yet";
    DescComposer => "Enter 发送 · Ctrl-J 换行 · Esc 收起（保留草稿）· @ 提及 · : 表情", "Enter send · Ctrl-J newline · Esc hide (keeps draft) · @ mention · : emoji";
    // ---- the board layout ----
    ChatTab => "对话", "Chat";
    Roadmap => "路线图", "Roadmap";
    TaskList => "任务列表", "Task list";
    ByState => "按状态", "by state";
    ByChannel => "按频道", "by channel";
    ByLabel => "按 {}", "by {}";
    AllChannels => "全部频道", "all channels";
    NoValue => "无 {}", "no {}";
    CardsCount => "{} 张", "{} cards";
    HeldCount => "你持有 {}", "{} held by you";
    ReadonlyMark => "只读", "read-only";
    LoadFailed => "加载失败 · 切换视图可重试", "couldn't load · switch views to retry";
    LoadFailedTasks => "任务加载失败 · 切换视图可重试", "couldn't load tasks · switch views to retry";
    NoColumns => "这个视图还没有列", "this view has no columns yet";
    NoMatchClear => "无匹配 · Esc 清除过滤", "no matches · Esc clears the filter";
    NewHere => "n 新建", "n new";
    NewTask => "新任务", "New task";
    MoveToTitle => "移动到 · {}", "Move to · {}";
    HereNow => "当前", "here";
    RecentHere => "最近", "recent";
    PickChannel => "新话题发到哪个频道", "New thread in which channel";
    PickChannelTask => "新任务发到哪个频道", "New task in which channel";
    FieldCreated => "创建", "by";
    FieldLatest => "最近", "latest";
    FieldLabels => "标签", "labels";
    FieldNeeds => "依赖", "needs";
    FieldActions => "操作", "do";
    WhyOtherSession => "由另一会话持有", "held by another session";
    WhyHeldBy => "由 {} 持有", "held by {}";
    WhyNeedClaim => "需先认领", "claim it first";
    WhyAssigned => "指派给了 {}", "assigned to {}";
    WhyDeps => "由依赖决定", "its dependencies decide";
    WhyBlocked => "先解除阻塞", "unblock it first";
    WhyFinished => "已结束的任务不能移动", "it's finished";
    WhyAlreadyBlocked => "已经阻塞", "already blocked";
    WhyNotBlocked => "没有阻塞", "not blocked";
    WhyOnlyFailed => "仅失败的任务可重开", "only a failed task reopens";
    WhyNotOwner => "仅创建者可取消", "only its owner can cancel it";
    WhyNoDirectMove => "不能直接移过去", "no direct move there";
    WhyChannelMove => "话题不能跨频道移动", "threads don't move between channels";
    ToastCantMove => "{} · m 查看可移动到哪", "{} · m shows where it can go";
    ToastBoardOnly => "在看板视图里可用", "works on the board's views";
    CmdView => "视图：{}", "View: {}";
    CmdNextView => "下一个视图", "Next view";
    CmdPrevView => "上一个视图", "Previous view";
    CmdNewCard => "新建卡片", "New card";
    CmdMoveTo => "移动卡片到…", "Move card to…";
    CmdMoveLeft => "卡片左移一列", "Move card one column left";
    CmdMoveRight => "卡片右移一列", "Move card one column right";
    HintColumn => "列", "column";
    HintCard => "卡片", "card";
    HintDetail => "详情", "details";
    HintMoveCard => "移动", "move";
    HintNewCard => "新建", "new";
    HintMoveTo => "移动到", "move to";
    HintTabs => "视图", "views";
    HintBoard => "看板", "board";
    HintMine => "我的", "mine";
    KeyBoard => "看板", "Board";
    DescTabs => "切换视图标签（最后一个是对话）", "switch tabs (the last is chat)";
    DescTabCycle => "上一个 / 下一个视图", "previous / next tab";
    DescMoveCard => "卡片移到左 / 右一列", "move the card a column left / right";
    DescMoveTo => "卡片移动到…", "move the card to…";
}

/// `K::AsWho.fill(name)`: the string with its `{}` replaced.
impl K {
    pub fn fill(self, arg: impl std::fmt::Display) -> String {
        self.get().replacen("{}", &arg.to_string(), 1)
    }

    /// A count such as "{} replies", in the singular when it shows 1: "1 reply", "1 card".
    pub fn count(self, n: impl std::fmt::Display) -> String {
        let n = n.to_string();
        let s = self.fill(&n);
        if n != "1" || lang() != Lang::En {
            return s;
        }
        match s.strip_suffix("ies") {
            Some(stem) => format!("{stem}y"),
            None => s.strip_suffix('s').map_or(s.clone(), str::to_string),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_key_has_both_languages() {
        for lang in [Lang::Zh, Lang::En] {
            set_lang(lang);
            for k in K::ALL {
                assert!(!k.get().is_empty(), "{k:?} is empty");
            }
        }
        set_lang(Lang::Zh);
    }
    #[test]
    fn counts_of_one_are_singular() {
        set_lang(Lang::En);
        assert_eq!(K::ThreadReplies.count(1), "1 reply");
        assert_eq!(K::ThreadReplies.count(2), "2 replies");
        assert_eq!(K::CardsCount.count(1), "1 card");
        assert_eq!(K::ThreadsCount.count("1"), "1 thread");
        assert_eq!(K::EventsCount.count(11), "11 events");
        set_lang(Lang::Zh);
        assert_eq!(K::ThreadReplies.count(1), "1 条回复");
    }

    #[test]
    fn fill_replaces_placeholder() {
        set_lang(Lang::En);
        assert_eq!(K::AsWho.fill("claude"), "as claude");
        set_lang(Lang::Zh);
        assert_eq!(K::AsWho.fill("claude"), "以 claude 身份");
    }
}
