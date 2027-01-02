//! The live calls of this server, and what of them outlives a connection.

use super::dialect::Dialect;
use crate::AppState;
use axum::extract::ws::WebSocket as ClientSocket;
use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};

/// How long Gemini takes a resumption handle.
const RESUMPTION_TTL: Duration = Duration::from_secs(2 * 3600);

/// What a resumption handle belongs to.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fingerprint {
    /// Of the API key, which is not to be kept here itself.
    pub(super) key_hash: u64,
    pub(super) model: String,
    pub(super) voice: Option<String>,
    pub(super) language: String,
    pub(super) through_tts: bool,
    pub(super) spectator: bool,
    pub(super) base_url: Option<String>,
}

struct CachedHandle {
    handle: String,
    fingerprint: Fingerprint,
    updated_at: Instant,
}

/// A call that its client can get back into.
struct ActiveCall {
    serial: u64,
    call_id: String,
    reattach_tx: mpsc::Sender<ClientSocket>,
    parked: bool,
    cancel_tx: watch::Sender<bool>,
    done_rx: watch::Receiver<bool>,
}

#[derive(Default)]
struct LiveSessions {
    handle: Option<CachedHandle>,
    calls: Vec<ActiveCall>,
    serial: u64,
}

/// The live calls of this server, and what the next one can go on with.
#[derive(Default)]
pub(crate) struct LiveSessionStore(Mutex<LiveSessions>);

impl LiveSessionStore {
    fn lock(&self) -> MutexGuard<'_, LiveSessions> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn handle(&self, fingerprint: &Fingerprint) -> Option<String> {
        let sessions = self.lock();
        let cached = sessions.handle.as_ref()?;
        (cached.fingerprint == *fingerprint && cached.updated_at.elapsed() < RESUMPTION_TTL)
            .then(|| cached.handle.clone())
    }

    pub(super) fn remember(&self, fingerprint: Option<&Fingerprint>, dialect: &dyn Dialect) {
        let (Some(fingerprint), Some(handle)) = (fingerprint, dialect.resumption_handle()) else {
            return;
        };
        self.lock().handle = Some(CachedHandle {
            handle: handle.to_owned(),
            fingerprint: fingerprint.clone(),
            updated_at: Instant::now(),
        });
    }

    /// Drops the cached handle if it is this one.
    pub(super) fn forget(&self, handle: Option<&str>) {
        let mut sessions = self.lock();
        if sessions.handle.as_ref().is_some_and(|cached| Some(cached.handle.as_str()) == handle) {
            sessions.handle = None;
        }
    }

    pub(super) fn set_parked(&self, serial: u64, parked: bool) {
        if let Some(call) = self.lock().calls.iter_mut().find(|call| call.serial == serial) {
            call.parked = parked;
        }
    }

    /// Tells the parked calls to end, and gives out how to wait for that.
    pub(super) fn cancel_parked(&self) -> Vec<watch::Receiver<bool>> {
        let sessions = self.lock();
        let parked = sessions.calls.iter().filter(|call| call.parked);
        parked
            .map(|call| {
                let _ = call.cancel_tx.send(true);
                call.done_rx.clone()
            })
            .collect()
    }
}

/// The place of a call among the others, given up when dropped.
pub(super) struct Seat {
    pub(super) core: AppState,
    pub(super) serial: u64,
    /// Whether the client can come back, as it named the call.
    pub(super) named: bool,
    pub(super) reattach_rx: mpsc::Receiver<ClientSocket>,
    pub(super) cancel_rx: watch::Receiver<bool>,
    done_tx: watch::Sender<bool>,
}

impl Seat {
    /// A new place, or else the way to the call that already has this id.
    pub(super) fn claim(
        core: &AppState,
        call_id: Option<&str>,
    ) -> Result<Self, mpsc::Sender<ClientSocket>> {
        let (reattach_tx, reattach_rx) = mpsc::channel(1);
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (done_tx, done_rx) = watch::channel(false);
        let mut sessions = core.live_sessions.lock();
        sessions.serial += 1;
        let serial = sessions.serial;
        if let Some(call_id) = call_id {
            sessions.calls.retain(|call| !call.reattach_tx.is_closed());
            if let Some(call) = sessions.calls.iter().find(|call| call.call_id == call_id) {
                return Err(call.reattach_tx.clone());
            }
            sessions.calls.push(ActiveCall {
                serial,
                call_id: call_id.to_owned(),
                reattach_tx,
                parked: false,
                cancel_tx,
                done_rx,
            });
        }
        let named = call_id.is_some();
        Ok(Self { core: core.clone(), serial, named, reattach_rx, cancel_rx, done_tx })
    }

    /// No client can get back in from here on.
    pub(super) fn retire(&self) {
        self.core.live_sessions.lock().calls.retain(|call| call.serial != self.serial);
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.retire();
        let _ = self.done_tx.send(true);
    }
}
