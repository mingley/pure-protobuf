//! Connection lifetime starts when the pool installs the handshake.
//! One task per timed connection watches both idle and age limits.

use super::{ChannelInner, ConnSlot, retire_slot, socket_id_of};
use crate::ChannelConfig;
use crate::keepalive::Busy;
use crate::short_lock::Mutex;
use std::future::pending;
use std::sync::Weak;
use std::time::Duration;
use tokio::sync::{oneshot, watch};
use tokio::time::{Instant, sleep, sleep_until};

/// A timer owns neither the channel nor a retired address.
pub(super) enum Owner {
    Direct(Weak<ChannelInner>, usize),
    Entry(Weak<Mutex<ConnSlot>>),
}

pub(super) fn arm(slot: &mut ConnSlot, config: ChannelConfig, owner: impl FnOnce() -> Owner) {
    let idle = config.connection_idle();
    let age = config.connection_age();
    if idle.is_none() && age.is_none() {
        return;
    }
    // Lazy slots have no driver until the first successful dial.
    let (Some(stop), Some(busy)) = (&slot.stop, &slot.busy) else {
        return;
    };
    let seed = socket_id_of(slot).map_or(slot.r#gen, |id| id.get());
    // A connection that moves to another slot keeps its age.
    let expires = slot.expires.or_else(|| {
        age.and_then(|age| Instant::now().checked_add(crate::config::jitter_age(age, seed)))
    });
    let grace = config.age_grace();
    let owner = owner();
    let stop = stop.clone();
    let busy = busy.clone();
    let (cancel, mut detached) = oneshot::channel();
    slot.cancel_timer = Some(cancel);
    slot.expires = expires;

    drop(tokio::spawn(async move {
        loop {
            let aged = tokio::select! {
                biased;
                reason = &mut detached => {
                    // Explicit retirement hands the drain to its caller.
                    // Dropping the last channel leaves only active streams.
                    if reason.is_err() {
                        finish_detached(&busy, &stop, expires, grace).await;
                    }
                    return;
                }
                () = age_limit(expires) => true,
                () = idle_limit(&busy, idle) => false,
            };
            let old = {
                // Upgrade only to retire the observed driver. No pool
                // reference survives a wait for activity or grace.
                let (channel, entry);
                let slot = match &owner {
                    Owner::Direct(inner, index) => {
                        channel = inner.upgrade();
                        channel.as_ref().and_then(|inner| inner.slots.get(*index))
                    }
                    Owner::Entry(weak) => {
                        entry = weak.upgrade();
                        entry.as_deref()
                    }
                };
                let Some(slot) = slot else {
                    finish_detached(&busy, &stop, expires, grace).await;
                    return;
                };
                let mut slot = slot.lock().await;
                if !slot
                    .stop
                    .as_ref()
                    .is_some_and(|driver| driver.same_channel(&stop))
                {
                    return;
                }
                if !aged && busy.count() != 0 {
                    continue;
                }
                retire_slot(&mut slot)
            };
            if let Some(old) = old {
                super::drain(old, grace).await;
            }
            return;
        }
    }));
}

async fn age_limit(expires: Option<Instant>) {
    match expires {
        Some(at) => sleep_until(at).await,
        None => pending().await,
    }
}

async fn idle_limit(busy: &Busy, idle: Option<Duration>) {
    let Some(idle) = idle else {
        return pending().await;
    };
    loop {
        busy.wait_idle().await;
        // Even a whole RPC between polls restarts the idle interval.
        tokio::select! {
            biased;
            () = busy.notified() => {}
            () = sleep(idle) => return,
        }
    }
}

/// A response stream may outlive its last channel. Let it finish, but
/// preserve the original age deadline rather than starting a new one.
async fn finish_detached(
    busy: &Busy,
    stop: &watch::Sender<bool>,
    expires: Option<Instant>,
    grace: Duration,
) {
    if let Some(deadline) = expires.and_then(|at| at.checked_add(grace)) {
        tokio::select! {
            () = busy.wait_idle() => {}
            () = sleep_until(deadline) => { stop.send(true).ok(); }
        }
    }
}
