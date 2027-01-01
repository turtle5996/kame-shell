use crate::AppState;
use std::{future::Future, time::Duration};
use tokio::{
    task::JoinSet,
    time::{interval_at, Instant, MissedTickBehavior},
};

/// Does `work` now and then once per `period`, until the returned set is dropped.
/// Never twice at the same time.
pub(crate) fn spawn<F>(
    core: AppState,
    period: Duration,
    work: impl FnMut(AppState) -> F + Send + 'static,
) -> JoinSet<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    spawn_after(core, Duration::ZERO, period, work)
}

/// Like [`spawn`], but waits for `delay` before the first time.
pub(crate) fn spawn_after<F>(
    core: AppState,
    delay: Duration,
    period: Duration,
    mut work: impl FnMut(AppState) -> F + Send + 'static,
) -> JoinSet<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let mut tasks = JoinSet::new();
    tasks.spawn(async move {
        let mut ticks = interval_at(Instant::now() + delay, period);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            ticks.tick().await;
            work(core.clone()).await;
        }
    });
    tasks
}
