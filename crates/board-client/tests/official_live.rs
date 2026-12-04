//! Against Vercel's real API, with your Vercel login: run with
//! `BOARD_TUI_LIVE=1 cargo test -p board-client --test official_live -- --ignored --nocapture`.
//! Reads only. Prints what it read; never a token.

use board_client::backend::{TasksQuery, ThreadsQuery};
use board_client::official::{OfficialBackend, OfficialConfig};

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}

#[test]
#[ignore]
fn reads_the_teams_board() {
    if std::env::var("BOARD_TUI_LIVE").is_err() {
        return;
    }
    rt().block_on(async {
        let b = OfficialBackend::connect(OfficialConfig::default()).await.expect("connect");
        println!("info: {:?} (token from {})", b.info(), b.token_source());
        let me = b.me().await.expect("me");
        println!("me: {} {:?} @{} can={:?}", me.actor, me.kind, me.handle, me.can);
        let channels = b.channels().await.expect("channels");
        println!("channels: {:?}", channels.iter().map(|c| &c.path).collect::<Vec<_>>());
        for c in &channels {
            let page = b.threads(ThreadsQuery { channel: c.path.clone(), limit: 20, ..Default::default() }).await.expect("threads");
            println!("#{}: {} threads, older={:?}", c.path, page.threads.len(), page.older);
            for t in page.threads.iter().take(5) {
                let a = t.message.author.as_ref().map(|a| a.handle.clone()).unwrap_or_default();
                println!("  {} by @{a} [{} replies] {:?} task={:?}", t.message.id, t.replies, t.message.text.chars().take(40).collect::<String>(), t.message.task.as_ref().map(|t| t.state));
            }
            if let Some(t) = page.threads.first() {
                let th = b.thread(t.message.id.clone()).await.expect("thread");
                println!("  thread {}: root in #{} + {} replies", th.message.id, th.message.channel, th.replies.len());
            }
        }
        let open = b.tasks(TasksQuery { state: Some("open".into()), limit: 50, ..Default::default() }).await.expect("tasks");
        println!("open tasks: {} cursor={}", open.tasks.len(), open.cursor);
        let done = b.tasks(TasksQuery { state: Some("completed".into()), limit: 20, latest: true, ..Default::default() }).await.expect("tasks latest");
        println!("completed (latest): {}", done.tasks.len());
        let recent = b.recent(20).await.expect("recent");
        println!("recent: {} events, cursor={}", recent.events.len(), recent.cursor);
        for e in recent.events.iter().take(5) {
            println!("  {} {} {:?}", e.created_at, e.kind, e.message.as_ref().map(|m| &m.id));
        }
        let mut rx = b.live(Some(recent.cursor.clone()));
        let t0 = std::time::Instant::now();
        while let Ok(Some(item)) = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv()).await {
            println!("live +{}ms: {:?}", t0.elapsed().as_millis(), item);
        }
    });
}

/// Writes in the channel `board-tui-test` (made by its first post), then deletes every message it
/// wrote: `BOARD_TUI_LIVE_WRITE=1 cargo test -p board-client --test official_live writes -- --ignored --nocapture`.
#[test]
#[ignore]
fn writes_in_a_test_channel() {
    use board_client::backend::{CreateTaskReq, PostReq, PostTo, TaskOp};
    use board_client::ids::{claim_token, post_id};
    use board_client::live::LiveItem;
    use board_client::model::{Labels, TaskState};
    if std::env::var("BOARD_TUI_LIVE_WRITE").is_err() {
        return;
    }
    const CH: &str = "board-tui-test";
    rt().block_on(async {
        let b = OfficialBackend::connect(OfficialConfig::default()).await.expect("connect");
        let start = b.recent(1).await.expect("recent").cursor;
        let mut rx = b.live(Some(start));
        let mut made: Vec<String> = Vec::new();
        let labels = |k: &str, v: &str| Labels::from([(k.to_string(), v.to_string())]);

        let id = post_id();
        let req = PostReq { to: PostTo::Channel(CH.into()), text: "board-tui 写入测试：发帖（测完会删）".into(), labels: labels("status", "todo"), id: id.clone(), no_sync: false };
        let root = b.post(req.clone()).await.expect("post").message;
        println!("posted {} in #{} by {:?} labels={:?}", root.id, root.channel, root.author.as_ref().map(|a| &a.handle), root.labels);
        made.push(root.id.clone());
        let again = b.post(req).await.expect("post again").message;
        println!("same id again -> {} ({})", again.id, if again.id == root.id { "the same post" } else { "ANOTHER POST" });
        if again.id != root.id {
            made.push(again.id.clone());
        }

        let reply = b.post(PostReq { to: PostTo::Reply(root.id.clone()), text: "回复 1".into(), labels: Labels::new(), id: post_id(), no_sync: false }).await.expect("reply").message;
        println!("replied {} re={:?}", reply.id, reply.re);
        made.push(reply.id.clone());
        b.edit(reply.id.clone(), "回复 1（已编辑）".into(), Some(reply.revision)).await.expect("edit");
        b.react(root.id.clone(), "eyes".into(), false).await.expect("react");
        b.react(root.id.clone(), "rocket".into(), false).await.expect("react 2");
        b.react(root.id.clone(), "rocket".into(), true).await.expect("unreact");
        b.label(root.id.clone(), labels("status", "doing"), vec![]).await.expect("label");
        let th = b.thread(root.id.clone()).await.expect("thread");
        println!("thread: root labels={:?} reactions={:?} counts={:?}; replies={:?}", th.message.labels, th.message.reactions, th.message.reaction_counts, th.replies.iter().map(|r| (&r.id, &r.text, r.edited_at.is_some())).collect::<Vec<_>>());

        let task = b.create_task(CreateTaskReq { channel: CH.into(), text: "board-tui 写入测试：任务（测完会删）".into(), labels: labels("priority", "p2"), for_actor: None, needs: vec![], id: post_id() }).await.expect("create task").message;
        println!("task {} state={:?}", task.id, task.task.as_ref().map(|t| t.state));
        made.push(task.id.clone());
        let token = claim_token();
        let claimed = b.task(task.id.clone(), TaskOp::Claim { token: token.clone(), lease_s: Some(120) }).await.expect("claim");
        let claim = claimed.claim.clone().expect("a claim");
        println!("claimed: state={:?} epoch={} until={}", claimed.task.as_ref().and_then(|t| t.task.as_ref()).map(|t| t.state), claim.epoch, claim.until);
        let renewed = b.task(task.id.clone(), TaskOp::Renew { claim: claim.clone() }).await.expect("renew");
        let claim = renewed.claim.expect("renewed claim");
        println!("renewed until {}", claim.until);
        let done = b.task(task.id.clone(), TaskOp::Complete { claim, result: Some("ok from board-tui".into()) }).await.expect("complete");
        let t = done.task.and_then(|m| m.task).expect("task");
        assert_eq!(t.state, TaskState::Completed);
        println!("completed: result={:?}", t.result);

        let task2 = b.create_task(CreateTaskReq { channel: CH.into(), text: "board-tui 写入测试：任务 2".into(), labels: Labels::new(), for_actor: None, needs: vec![task.id.clone()], id: post_id() }).await.expect("create task 2").message;
        println!("task2 {} state={:?} needs={:?}", task2.id, task2.task.as_ref().map(|t| t.state), task2.task.as_ref().map(|t| &t.needs));
        made.push(task2.id.clone());
        let blocked = b.task(task2.id.clone(), TaskOp::Block { reason: "waiting on a human".into(), claim: None }).await.expect("block");
        println!("blocked: {:?}", blocked.task.and_then(|m| m.task).map(|t| (t.state, t.blocked)));
        let unblocked = b.task(task2.id.clone(), TaskOp::Unblock).await.expect("unblock");
        println!("unblocked: {:?}", unblocked.task.and_then(|m| m.task).map(|t| t.state));
        let canceled = b.task(task2.id.clone(), TaskOp::Cancel { reason: "test over".into() }).await.expect("cancel");
        println!("canceled: {:?}", canceled.task.and_then(|m| m.task).map(|t| t.state));
        let conflict = b.task(task2.id.clone(), TaskOp::Claim { token: claim_token(), lease_s: None }).await.unwrap_err();
        println!("claim a canceled task: {} {} {}", conflict.status, conflict.code, conflict.message);

        let mut kinds = Vec::new();
        let t0 = std::time::Instant::now();
        while t0.elapsed() < std::time::Duration::from_secs(8) {
            match tokio::time::timeout(std::time::Duration::from_secs(4), rx.recv()).await {
                Ok(Some(LiveItem::Event(e))) => kinds.push(format!("{}:{}", e.kind, e.message.as_ref().map(|m| m.channel.as_str()).unwrap_or(""))),
                Ok(Some(LiveItem::State(s))) => kinds.push(format!("state {s:?}")),
                Ok(Some(LiveItem::Cursor(_))) => {}
                _ => break,
            }
        }
        println!("live saw: {kinds:?}");

        // Clean up: replies first, then the roots (a task's root deleted cancels it).
        for id in made.iter().rev() {
            match b.delete(id.clone(), None).await {
                Ok(()) => println!("deleted {id}"),
                Err(e) => println!("delete {id}: {e}"),
            }
        }
    });
}
