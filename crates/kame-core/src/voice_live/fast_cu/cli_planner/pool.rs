use super::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{timeout, Instant};

const STARTUP: Duration = Duration::from_secs(15);
const TURN: Duration = Duration::from_secs(45);
const TTL: Duration = Duration::from_secs(600);
type Client = Box<dyn Transport>;
struct Idle {
    config: Config,
    since: Instant,
    client: Client,
}

// At most one idle process per provider. Checked-out processes belong exclusively
// to a task, so a cancelled future can never return a dirty process to the pool.
#[derive(Default, Clone)]
pub(crate) struct Pool(Arc<Mutex<Vec<Idle>>>);

impl Pool {
    pub(in crate::voice_live) async fn warm(&self, config: Config) -> anyhow::Result<()> {
        let client = match self.checkout(&config) {
            Some(client) => client,
            None => timeout(STARTUP, Lease::spawn(&config)).await??,
        };
        self.release(config, client);
        Ok(())
    }

    fn checkout(&self, config: &Config) -> Option<Client> {
        let mut idle = self.0.lock().unwrap();
        idle.retain(|i| {
            i.since.elapsed() < TTL && (i.config.provider != config.provider || i.config == *config)
        });
        let index = idle.iter().position(|i| i.config == *config)?;
        Some(idle.swap_remove(index).client)
    }

    fn release(&self, config: Config, client: Client) {
        let mut idle = self.0.lock().unwrap();
        idle.retain(|i| i.config.provider != config.provider);
        idle.push(Idle { config, client, since: Instant::now() });
        let weak = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            tokio::time::sleep(TTL).await;
            if let Some(pool) = weak.upgrade() {
                pool.lock().unwrap().retain(|i| i.since.elapsed() < TTL);
            }
        });
    }
}

pub(in super::super) struct Lease {
    config: Config,
    pool: Pool,
    client: Option<Client>,
}
impl Lease {
    pub(in super::super) fn new(pool: Pool, config: Config) -> Self {
        let client = pool.checkout(&config);
        Self { pool, config, client }
    }

    async fn spawn(config: &Config) -> anyhow::Result<Client> {
        match config.provider {
            Provider::CodexCli => codex_app::spawn(&config.program, config).await,
            Provider::ClaudeCli => claude_stream::spawn(config).await,
            Provider::AgyCli => agy_acp::spawn(&config.program, config).await,
            _ => anyhow::bail!("unsupported planner"),
        }
    }

    pub(in super::super) async fn turn(
        &mut self,
        text: &str,
        image: Option<Image<'_>>,
    ) -> anyhow::Result<String> {
        // Only replay planning, never an input to the desktop.
        let result = self.try_turn(text, image, STARTUP, TURN).await;
        if let Err(err) = &result {
            use std::io::ErrorKind::*;
            if err.downcast_ref::<std::io::Error>().is_some_and(|e| {
                matches!(e.kind(), UnexpectedEof | BrokenPipe | ConnectionReset | ConnectionAborted)
            }) {
                self.client = None;
                return self.try_turn(text, image, STARTUP, TURN).await;
            }
        }
        result
    }

    async fn try_turn(
        &mut self,
        text: &str,
        image: Option<Image<'_>>,
        startup: Duration,
        turn: Duration,
    ) -> anyhow::Result<String> {
        if self.client.is_none() {
            self.client = Some(
                timeout(startup, Self::spawn(&self.config))
                    .await
                    .map_err(|_| anyhow::anyhow!("CLI 시작 시간 초과"))??,
            );
        }
        let result = timeout(turn, self.client.as_mut().unwrap().turn(text, image))
            .await
            .map_err(|_| anyhow::anyhow!("CLI 응답 시간 초과"))
            .and_then(|r| r);
        if result.is_err() {
            self.client = None;
        }
        result
    }

    pub(in super::super) async fn cancel(&mut self) {
        if let Some(c) = self.client.as_mut() {
            if !matches!(timeout(Duration::from_secs(2), c.cancel()).await, Ok(Ok(()))) {
                self.client = None;
            }
        }
    }
    pub(in super::super) async fn finish(&mut self) {
        if let Some(mut c) = self.client.take() {
            if matches!(timeout(Duration::from_secs(3), c.reset()).await, Ok(Ok(()))) {
                self.pool.release(self.config.clone(), c);
            }
        }
    }
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn codex_recovers_from_eof_and_reuses_idle_process_until_expiry() -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let program = dir.path().join("codex");
    std::fs::write(
        &program,
        r#"#!/usr/bin/env python3
import sys,os,json
marker=sys.argv[0]+'.first'
for line in sys.stdin:
    msg=json.loads(line)
    if 'id' not in msg: continue
    result={}
    if msg['method']=='thread/start': result={'thread':{'id':'t'}}
    if msg['method']=='turn/start':
        if not os.path.exists(marker):
            open(marker,'w').close()
            sys.exit(0)
        result={'turn':{'id':str(msg['id'])}}
    print(json.dumps(dict(id=msg['id'],result=result)),flush=True)
    if 'turn' in result:
        print(json.dumps(dict(method='item/agentMessage/delta',params=dict(threadId='t',turnId=str(msg['id']),delta=str(os.getpid())))))
        print(json.dumps(dict(method='turn/completed',params=dict(threadId='t',turn=dict(id=str(msg['id']),status='completed')))),flush=True)
"#,
    )?;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))?;
    let config =
        Config { program, provider: Provider::CodexCli, model: None, effort: "low".into() };
    let pool = Pool::default();
    pool.warm(config.clone()).await?;
    let mut first = Lease::new(pool.clone(), config.clone());
    assert!(first.client.is_some());
    let pid = first.turn("goal", None).await?;
    first.finish().await;
    pool.warm(config.clone()).await?;
    let mut second = Lease::new(pool.clone(), config.clone());
    assert_eq!(second.turn("new goal", None).await?, pid);
    second.finish().await;
    for changed in [
        Config { model: Some("other".into()), ..config.clone() },
        Config { effort: "high".into(), ..config.clone() },
    ] {
        assert!(pool.checkout(&changed).is_none());
        assert!(pool.0.lock().unwrap().is_empty());
        let mut fresh = Lease::new(pool.clone(), config.clone());
        fresh.turn("fresh", None).await?;
        fresh.finish().await;
    }
    pool.0.lock().unwrap()[0].since -= TTL;
    assert!(pool.checkout(&config).is_none());
    Ok(())
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn hanging_startup_and_turn_discard_client() -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let program = dir.path().join("hung");
    std::fs::write(&program, "#!/bin/sh\nexec /bin/sleep 60\n")?;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))?;
    for (provider, stage) in [(Provider::CodexCli, "시작"), (Provider::ClaudeCli, "응답")] {
        let pool = Pool::default();
        let config =
            Config { program: program.clone(), provider, model: None, effort: "low".into() };
        let mut lease = Lease::new(pool.clone(), config.clone());
        let limit = Duration::from_millis(200);
        let err = lease.try_turn("test", None, limit, limit).await.unwrap_err();
        assert!(err.to_string().contains(stage), "{err}");
        assert!(lease.client.is_none());
        lease.finish().await;
        assert!(pool.checkout(&config).is_none());
    }
    Ok(())
}
