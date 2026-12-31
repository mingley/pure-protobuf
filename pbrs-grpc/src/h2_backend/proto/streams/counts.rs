use super::*;

use crate::h2_backend::frame::StreamId;
use crate::h2_backend::tracing;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Waker};

#[derive(Debug)]
struct Budget {
    available: usize,
    max: usize,
}

#[derive(Debug)]
pub(super) struct BudgetExhausted;

impl Budget {
    fn new(max: usize) -> Self {
        Budget {
            available: max,
            max,
        }
    }

    fn consume(&mut self, amount: usize) -> Result<(), BudgetExhausted> {
        self.available = self.available.checked_sub(amount).ok_or(BudgetExhausted)?;
        Ok(())
    }

    fn replenish(&mut self, amount: usize) {
        self.available = self.available.saturating_add(amount).min(self.max);
    }
}

/// A replacement must release the old task without scheduling it. Dropping
/// the last handle can run application code just as waking it can.
#[derive(Debug)]
enum Callback {
    Wake(Waker),
    Release(Waker),
}

/// One stream can have a reader, sender, drain waiter and push waiter.
/// Keep those and the driver inline. Only transitions affecting multiple
/// streams or admission waiters can spill into the vector.
#[derive(Debug, Default)]
pub(super) struct WakeBatch {
    inline: [Option<Callback>; 5],
    len: usize,
    extra: Vec<Callback>,
}

impl WakeBatch {
    pub(super) fn register(&mut self, slot: &mut Option<Waker>, cx: &Context<'_>) {
        let current = cx.waker();
        if slot.as_ref().is_some_and(|old| old.will_wake(current)) {
            return;
        }
        if let Some(old) = slot.replace(current.clone()) {
            self.enqueue(Callback::Release(old));
        }
    }

    pub(super) fn push(&mut self, task: Option<Waker>) {
        if let Some(task) = task {
            self.enqueue(Callback::Wake(task));
        }
    }

    fn enqueue(&mut self, task: Callback) {
        if let Some(slot) = self.inline.get_mut(self.len) {
            *slot = Some(task);
            self.len += 1;
        } else {
            self.extra.push(task);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn run(self) {
        for task in self.inline.into_iter().flatten().chain(self.extra) {
            match task {
                Callback::Wake(waker) => waker.wake(),
                Callback::Release(old) => drop(old),
            }
        }
    }
}

/// End of an intrusive list, or an admission that no longer owns an entry.
const NIL: usize = usize::MAX;

/// Where a queued request stands.
#[derive(Debug)]
enum Turn {
    /// Linked in `waiting`, oldest first.
    Waiting(Waker),
    /// Linked in `granted`. One free stream slot is held for this request.
    /// The number is the grace tick at which the slot was granted.
    Granted(u64),
    /// Unlinked. The request was woken but never came back for its slot.
    Expired,
}

#[derive(Debug)]
struct Entry {
    turn: Turn,
    /// Whether this request may commit to the connection before a slot frees.
    ahead: bool,
    prev: usize,
    next: usize,
}

#[derive(Debug)]
struct List {
    head: usize,
    tail: usize,
}

impl Default for List {
    fn default() -> Self {
        List {
            head: NIL,
            tail: NIL,
        }
    }
}

impl List {
    fn push_back(&mut self, slots: &mut slab::Slab<Entry>, index: usize) {
        slots[index].prev = self.tail;
        slots[index].next = NIL;
        match self.tail {
            NIL => self.head = index,
            tail => slots[tail].next = index,
        }
        self.tail = index;
    }

    fn push_front(&mut self, slots: &mut slab::Slab<Entry>, index: usize) {
        slots[index].prev = NIL;
        slots[index].next = self.head;
        match self.head {
            NIL => self.tail = index,
            head => slots[head].prev = index,
        }
        self.head = index;
    }

    fn unlink(&mut self, slots: &mut slab::Slab<Entry>, index: usize) {
        let Entry { prev, next, .. } = slots[index];
        match prev {
            NIL => self.head = next,
            prev => slots[prev].next = next,
        }
        match next {
            NIL => self.tail = prev,
            next => slots[next].prev = prev,
        }
    }
}

/// Requests waiting for a stream slot, served in arrival order.
///
/// A freed slot is granted to the oldest waiter and later requests cannot
/// take it. A grant that is not claimed within the grace period passes to the
/// next waiter, so a request that is never polled cannot block the others.
///
/// Only the connection inserts, grants or drains. A canceled request can
/// release its entry and pass its grant on without the connection lock.
#[derive(Debug, Default)]
struct Waiters {
    round: u64,
    slots: slab::Slab<Entry>,
    waiting: List,
    granted: List,
    grants: usize,
    tick: u64,
}

impl Waiters {
    /// Hold a slot for the oldest waiter. Returns its task to wake.
    fn grant_next(&mut self) -> Option<Waker> {
        let index = self.waiting.head;
        if index == NIL {
            return None;
        }
        self.waiting.unlink(&mut self.slots, index);
        let turn = std::mem::replace(&mut self.slots[index].turn, Turn::Granted(self.tick));
        self.granted.push_back(&mut self.slots, index);
        self.grants += 1;
        match turn {
            Turn::Waiting(task) => Some(task),
            Turn::Granted(_) | Turn::Expired => unreachable!("only waiting entries are linked"),
        }
    }

    fn revoke(&mut self, index: usize) {
        self.granted.unlink(&mut self.slots, index);
        self.grants -= 1;
    }

    fn remove(&mut self, index: usize) -> Turn {
        match self.slots[index].turn {
            Turn::Waiting(_) => self.waiting.unlink(&mut self.slots, index),
            Turn::Granted(_) => self.revoke(index),
            Turn::Expired => {}
        }
        self.slots.remove(index).turn
    }
}

type Admissions = std::sync::Mutex<Waiters>;

#[derive(Debug)]
pub(crate) struct Admission {
    queue: Arc<Admissions>,
    round: u64,
    index: usize,
}

impl Admission {
    pub(super) fn will_wake(&self, task: &Waker) -> bool {
        let queue = self.queue.lock().unwrap();
        self.round == queue.round
            && queue.slots.get(self.index).is_some_and(
                |entry| matches!(&entry.turn, Turn::Waiting(old) if old.will_wake(task)),
            )
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        if self.index == NIL {
            return;
        }
        // A drain retires the entire round. A reused index belongs to
        // another request. Release the lock before running or dropping a task.
        let (turn, next) = {
            let mut queue = self.queue.lock().unwrap();
            // A queue retired at the last round number keeps it but is empty.
            if self.round != queue.round || !queue.slots.contains(self.index) {
                return;
            }
            let turn = queue.remove(self.index);
            let next = match turn {
                Turn::Granted(_) => queue.grant_next(),
                Turn::Waiting(_) | Turn::Expired => None,
            };
            (turn, next)
        };
        drop(turn);
        if let Some(task) = next {
            task.wake();
        }
    }
}

#[derive(Debug)]
pub(super) struct Counts {
    pub(super) wakes: WakeBatch,
    send_capacity_waiters: Option<Arc<Admissions>>,
    has_admissions: bool,
    /// Requests that may queue on the connection ahead of a free slot. The
    /// driver can then open the next stream in the poll that closes one,
    /// with no task wakeup in between. Follows recent turnover, so requests
    /// never commit behind streams that are not finishing.
    deck: usize,
    /// Local streams closed since the last grace tick.
    closes: usize,
    /// Set while a slot is held for a woken request or `deck` is in use. The
    /// client driver then runs the grace timer.
    grants_live: Arc<AtomicBool>,
    /// The first grant may come from a caller. Wake the driver to arm its timer.
    pub(super) arm_grace: bool,
    /// Acting as a client or server. This allows us to track which values to
    /// inc / dec.
    peer: peer::Dyn,

    /// Maximum number of locally initiated streams
    max_send_streams: usize,

    /// Current number of remote initiated streams
    num_send_streams: usize,

    /// Locally initiated streams in the authoritative pending_open queue.
    num_pending_send_streams: usize,

    /// Maximum number of remote initiated streams
    max_recv_streams: usize,

    /// Current number of locally initiated streams
    num_recv_streams: usize,

    /// Maximum number of pending locally reset streams
    max_local_reset_streams: usize,

    /// Current number of pending locally reset streams
    num_local_reset_streams: usize,

    /// Max number of "pending accept" streams that were remotely reset
    max_remote_reset_streams: usize,

    /// Current number of "pending accept" streams that were remotely reset
    num_remote_reset_streams: usize,

    /// Maximum number of locally reset streams due to protocol error across
    /// the lifetime of the connection.
    ///
    /// When this gets exceeded, we issue GOAWAYs.
    max_local_error_reset_streams: Option<usize>,

    /// Total number of locally reset streams due to protocol error across the
    /// lifetime of the connection.
    num_local_error_reset_streams: usize,

    /// connection-level budget for DATA framing overhead.
    data_frame_budget: Budget,
    /// Zero on servers and clients with an explicit framing limit.
    reader_threshold: usize,
    /// Conservative discarded debt, bounded by the spent portion of the budget.
    discarded_data_frame_debt: usize,
    /// Slots for one queued small response frame on each eligible stream.
    small_data_reserve_remaining: u16,

    /// Number of empty, non-final DATA frames received over the lifetime of
    /// the connection.
    num_recv_empty_data_frames: usize,

    /// Mirrors `has_streams` so the connection driver can skip the stream lock
    /// while any stream is counted. Also stays set while `owners > 1`, which
    /// is the same answer as the locked `refs > 1` check between calls.
    streams_open: Arc<AtomicBool>,

    /// `Streams` values alive for this connection, including the connection
    /// itself. Stream handles are not counted. `1` means the connection is the
    /// only owner, so an idle connection may clear `streams_open`.
    pub(super) owners: usize,

    /// Mirrored on `Streams`. A freed stream slot may have a queued open
    /// waiting, so the connection must not skip its send lock.
    buffer_idle: Arc<AtomicBool>,
}

impl Counts {
    /// A cleanup wake consumes the stored connection waker even when it
    /// queues no frame. Force the next poll to register that waker again.
    pub(super) fn mark_connection_work_pending(&self) {
        super::clear_buffer_idle(&self.buffer_idle);
    }

    /// Create a new `Counts` using the provided configuration values.
    pub fn new(peer: peer::Dyn, config: &Config, buffer_idle: Arc<AtomicBool>) -> Self {
        Counts {
            wakes: WakeBatch::default(),
            send_capacity_waiters: None,
            has_admissions: false,
            deck: 0,
            closes: 0,
            grants_live: Arc::new(AtomicBool::new(false)),
            arm_grace: false,
            peer,
            max_send_streams: config.initial_max_send_streams,
            num_send_streams: 0,
            num_pending_send_streams: 0,
            max_recv_streams: config.remote_max_initiated.unwrap_or(usize::MAX),
            num_recv_streams: 0,
            max_local_reset_streams: config.local_reset_max,
            num_local_reset_streams: 0,
            max_remote_reset_streams: config.remote_reset_max,
            num_remote_reset_streams: 0,
            max_local_error_reset_streams: config.local_max_error_reset_streams,
            num_local_error_reset_streams: 0,
            data_frame_budget: Budget::new(config.data_frame_budget),
            // Leave about a quarter of the default budget for frames that
            // were already in flight when the driver gives readers a turn.
            reader_threshold: if config.default_small_data_reserve {
                config.data_frame_budget / 4
            } else {
                0
            },
            discarded_data_frame_debt: 0,
            small_data_reserve_remaining: if config.default_small_data_reserve {
                1024
            } else {
                0
            },
            num_recv_empty_data_frames: 0,
            streams_open: Arc::new(AtomicBool::new(false)),
            owners: 1,
            buffer_idle,
        }
    }

    /// Clear the fast-path flag once the connection is the only owner and no
    /// stream is counted. A later poll then takes the lock and can GOAWAY.
    pub(super) fn clear_open_if_idle(&self) {
        if !self.has_streams() {
            self.streams_open.store(false, Ordering::Release);
        }
    }

    /// Clone of the flag mirrored by `has_streams`.
    pub(crate) fn streams_open_flag(&self) -> Arc<AtomicBool> {
        self.streams_open.clone()
    }

    /// Check without reborrowing the stream on server and explicit-budget paths.
    #[inline]
    pub(super) fn has_small_response_reserve(&self) -> bool {
        self.small_data_reserve_remaining != 0
    }

    /// Reserve one bounded response slot while this stream has no reserved frame queued.
    pub(super) fn reserve_small_response(&mut self, stream: &mut Stream) -> bool {
        if self.small_data_reserve_remaining == 0
            || stream.has_reserved_small_data
            || !stream.is_recv
            || stream.state.is_local_error()
        {
            return false;
        }
        self.small_data_reserve_remaining -= 1;
        stream.has_reserved_small_data = true;
        true
    }

    /// Release the stream's reserved slot after dequeue, drop, or rejected admission.
    pub(super) fn release_small_response(&mut self, stream: &mut Stream) {
        debug_assert!(stream.has_reserved_small_data);
        stream.has_reserved_small_data = false;
        self.small_data_reserve_remaining += 1;
        debug_assert!(self.small_data_reserve_remaining <= 1024);
    }

    /// Records the framing overhead of a DATA frame.
    pub fn record_data_frame(&mut self, payload_len: usize) -> Result<(), BudgetExhausted> {
        if payload_len == 0 {
            self.num_recv_empty_data_frames = self
                .num_recv_empty_data_frames
                .checked_add(1)
                .ok_or(BudgetExhausted)?;
            if self.num_recv_empty_data_frames > MAX_RECV_EMPTY_DATA_FRAMES {
                return Err(BudgetExhausted);
            }
            Ok(())
        } else if payload_len < DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD {
            self.data_frame_budget
                .consume(DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD - payload_len)
        } else {
            self.replenish_data_frame_budget(payload_len - DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD);
            Ok(())
        }
    }

    /// A queued frame may need the shared budget even on its first reply
    /// if all reserved slots are in use. Charge first, then consider yielding.
    /// Without reads, continued input still hits the same hard limit.
    pub(super) fn record_queued_data_frame(
        &mut self,
        payload_len: usize,
    ) -> Result<bool, BudgetExhausted> {
        let before = self.data_frame_budget.available;
        self.record_data_frame(payload_len)?;
        let remaining = self.data_frame_budget.available;
        // If the previous turn did not let enough readers run, try again at
        // each lower power of two. No extra turns without a further charge.
        Ok(remaining < self.reader_threshold
            && (before >= self.reader_threshold
                || before.leading_zeros() < remaining.leading_zeros()))
    }

    /// Charge a frame that produced no event using the same aggregate budget.
    pub fn record_discarded_data_frame(
        &mut self,
        payload_len: usize,
    ) -> Result<(), BudgetExhausted> {
        self.record_data_frame(payload_len)?;
        if payload_len != 0 && payload_len < DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD {
            let charge = DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD - payload_len;
            // The invariant debt <= max - available held before consumption,
            // so this successful charge cannot make the addition overflow.
            self.discarded_data_frame_debt += charge;
            debug_assert!(
                self.discarded_data_frame_debt
                    <= self.data_frame_budget.max - self.data_frame_budget.available
            );
        }
        Ok(())
    }

    /// Return a queued frame's charge without crediting discarded work.
    pub fn release_data_frame(&mut self, payload_len: usize) {
        if payload_len != 0 && payload_len < DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD {
            self.replenish_data_frame_budget(DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD - payload_len);
        }
    }

    /// Keep debt within the units still spent after any ordinary credit.
    fn replenish_data_frame_budget(&mut self, amount: usize) {
        self.data_frame_budget.replenish(amount);
        if self.discarded_data_frame_debt != 0 {
            self.discarded_data_frame_debt = self
                .discarded_data_frame_debt
                .min(self.data_frame_budget.max - self.data_frame_budget.available);
        }
    }

    /// Real reads repay at most the discarded small-frame charge they represent.
    /// Credit is in overhead units, not a frame or byte rate. Clearing a queue
    /// does not call this method.
    pub fn credit_discarded_for_consumed_data(&mut self, payload_len: usize) {
        if self.discarded_data_frame_debt == 0
            || payload_len == 0
            || payload_len >= DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD
        {
            return;
        }
        let credit = self
            .discarded_data_frame_debt
            .min(DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD - payload_len);
        // Credit cannot saturate: debt is at most the spent budget.
        self.data_frame_budget.replenish(credit);
        self.discarded_data_frame_debt -= credit;
    }

    /// Returns true when the next opened stream will reach capacity of outbound streams
    ///
    /// The number of client send streams is incremented in prioritize; send_request has to guess if
    /// it should wait before allowing another request to be sent.
    pub fn next_send_stream_will_reach_capacity(&self) -> bool {
        self.max_send_streams <= (self.num_send_streams + 1)
    }

    /// Returns the current peer
    pub fn peer(&self) -> peer::Dyn {
        self.peer
    }

    pub(super) fn num_recv_streams(&self) -> usize {
        self.num_recv_streams
    }

    pub fn has_streams(&self) -> bool {
        self.num_send_streams != 0 || self.num_recv_streams != 0
    }

    /// Returns true if we can issue another local reset due to protocol error.
    pub fn can_inc_num_local_error_resets(&self) -> bool {
        if let Some(max) = self.max_local_error_reset_streams {
            max > self.num_local_error_reset_streams
        } else {
            true
        }
    }

    pub fn inc_num_local_error_resets(&mut self) {
        assert!(self.can_inc_num_local_error_resets());

        // Increment the number of remote initiated streams
        self.num_local_error_reset_streams += 1;
    }

    pub(crate) fn max_local_error_resets(&self) -> Option<usize> {
        self.max_local_error_reset_streams
    }

    /// Returns true if the receive stream concurrency can be incremented
    pub fn can_inc_num_recv_streams(&self) -> bool {
        self.max_recv_streams > self.num_recv_streams
    }

    /// Increments the number of concurrent receive streams.
    ///
    /// # Panics
    ///
    /// Panics on failure as this should have been validated before hand.
    #[allow(
        unsafe_code,
        reason = "the counted flag is on the stream slot the caller already resolved"
    )]
    pub fn inc_num_recv_streams(&mut self, slot: *mut Stream) {
        assert!(self.can_inc_num_recv_streams());
        // SAFETY: `slot` is the stream being opened and is not removed here.
        unsafe {
            assert!(!(*slot).is_counted);
            (*slot).is_counted = true;
        }

        // Increment the number of remote initiated streams
        self.num_recv_streams += 1;
        self.streams_open.store(true, Ordering::Release);
    }

    /// Returns true if the send stream concurrency can be incremented
    pub(crate) fn num_send_streams(&self) -> usize {
        self.num_send_streams
    }

    pub fn can_inc_num_send_streams(&self) -> bool {
        self.max_send_streams > self.num_send_streams
    }

    #[cfg(test)]
    pub fn can_reserve_send_stream(&self) -> bool {
        self.free_send_streams(true) != 0
    }

    pub fn inc_pending_send_streams(&mut self) {
        self.num_pending_send_streams += 1;
    }

    pub fn dec_pending_send_streams(&mut self) {
        assert!(self.num_pending_send_streams > 0);
        self.num_pending_send_streams -= 1;
    }

    /// Openings left, counting places ahead of a free slot if `ahead`.
    fn free_send_streams(&self, ahead: bool) -> usize {
        let deck = if ahead { self.deck } else { 0 };
        self.max_send_streams.saturating_add(deck).saturating_sub(
            self.num_send_streams
                .saturating_add(self.num_pending_send_streams),
        )
    }

    /// Whether this request may open a stream now. Requests that arrive while
    /// others wait must queue behind them. Success retires the registration.
    pub(super) fn try_admit(&mut self, waiter: &mut Option<Admission>, ahead: bool) -> bool {
        if self.free_send_streams(ahead) == 0 {
            return false;
        }
        if !self.has_admissions {
            return true;
        }
        self.offer_send_capacity();
        let free = self.free_send_streams(ahead);
        let Some(queue) = self.send_capacity_waiters.as_ref() else {
            return true;
        };
        let mut entries = queue.lock().unwrap();
        let own = waiter
            .as_mut()
            .filter(|slot| Arc::ptr_eq(queue, &slot.queue) && slot.round == entries.round);
        let admitted = match &own {
            Some(slot) => match entries.slots[slot.index].turn {
                Turn::Granted(_) => true,
                // Older than every linked waiter, but its slot was passed on.
                Turn::Expired => free > entries.grants,
                Turn::Waiting(_) => false,
            },
            None => free > entries.grants && entries.waiting.head == NIL,
        };
        if admitted {
            if let Some(slot) = own {
                entries.remove(slot.index);
                slot.index = NIL;
            }
            self.has_admissions = !entries.slots.is_empty();
        }
        admitted
    }

    // A future only registers on one connection. Canceling a sibling
    // cannot move our slot. A drain invalidates every index in one step.
    // Return the previous task so the caller can drop it after unlocking.
    #[must_use]
    pub(super) fn wait_send_capacity(
        &mut self,
        task: Waker,
        waiter: &mut Option<Admission>,
        ahead: bool,
    ) -> Option<Waker> {
        let queue = self.send_capacity_waiters.get_or_insert_with(Arc::default);
        let mut guard = queue.lock().unwrap();
        let entries = &mut *guard;
        self.has_admissions = true;
        let registered = waiter
            .as_ref()
            .filter(|slot| Arc::ptr_eq(queue, &slot.queue) && slot.round == entries.round);
        if let Some(slot) = registered {
            let index = slot.index;
            let old = std::mem::replace(&mut entries.slots[index].turn, Turn::Waiting(task));
            return match old {
                Turn::Waiting(old) => Some(old),
                // The peer lowered its limit after the grant.
                Turn::Granted(_) => {
                    entries.revoke(index);
                    entries.waiting.push_front(&mut entries.slots, index);
                    None
                }
                Turn::Expired => {
                    entries.waiting.push_front(&mut entries.slots, index);
                    None
                }
            };
        }
        let index = entries.slots.insert(Entry {
            turn: Turn::Waiting(task),
            ahead,
            prev: NIL,
            next: NIL,
        });
        entries.waiting.push_back(&mut entries.slots, index);
        let round = entries.round;
        drop(guard);
        // Any previous registration is from a retired round.
        *waiter = Some(Admission {
            queue: queue.clone(),
            round,
            index,
        });
        None
    }

    /// Hold each free slot for the oldest request without one.
    pub(super) fn offer_send_capacity(&mut self) {
        if !self.has_admissions {
            return;
        }
        let (free, free_ahead) = (self.free_send_streams(false), self.free_send_streams(true));
        let Some(queue) = self.send_capacity_waiters.as_ref() else {
            return;
        };
        let mut entries = queue.lock().unwrap();
        // A request that needs a real slot holds back the ones behind it.
        while let Some(next) = entries.slots.get(entries.waiting.head) {
            let free = if next.ahead { free_ahead } else { free };
            if free <= entries.grants {
                break;
            }
            let task = entries.grant_next();
            self.wakes.push(task);
        }
        if entries.grants != 0 && !self.grants_live.swap(true, Ordering::AcqRel) {
            self.arm_grace = true;
            self.closes = 0;
            super::clear_buffer_idle(&self.buffer_idle);
        }
    }

    pub(super) fn grants_live_flag(&self) -> Arc<AtomicBool> {
        self.grants_live.clone()
    }

    /// Advance the grace clock. A request that has left its slot unused for a
    /// full period loses it to the next waiter. Returns true while the clock
    /// is still needed.
    pub(super) fn expire_grants(&mut self) -> bool {
        if let Some(queue) = self.send_capacity_waiters.as_ref() {
            let mut guard = queue.lock().unwrap();
            let entries = &mut *guard;
            entries.tick = entries.tick.wrapping_add(1);
            // Grants are linked in tick order, so stop at the first live one.
            while let Some(entry) = entries.slots.get(entries.granted.head) {
                let index = entries.granted.head;
                match entry.turn {
                    Turn::Granted(tick) if entries.tick.wrapping_sub(tick) > 1 => {}
                    _ => break,
                }
                entries.revoke(index);
                entries.slots[index].turn = Turn::Expired;
            }
        }
        // About a tenth of a period's closes, so a queued request expects to
        // open within a millisecond.
        self.deck = (self.closes / 10).min(self.max_send_streams / 8);
        self.closes = 0;
        self.offer_send_capacity();
        let held = self
            .send_capacity_waiters
            .as_ref()
            .is_some_and(|queue| queue.lock().unwrap().grants != 0);
        let live = held || self.deck != 0;
        self.grants_live.store(live, Ordering::Release);
        live
    }

    /// Wake every waiter. For connection errors and stream ID exhaustion,
    /// which each request must observe for itself.
    pub fn mark_send_capacity_change(&mut self) {
        if !self.has_admissions {
            return;
        }
        self.has_admissions = false;
        let mut entries = self.send_capacity_waiters.as_ref().unwrap().lock().unwrap();
        entries.waiting = List::default();
        entries.granted = List::default();
        entries.grants = 0;
        for entry in entries.slots.drain() {
            if let Turn::Waiting(task) = entry.turn {
                self.wakes.push(Some(task));
            }
        }
        if let Some(next) = entries.round.checked_add(1) {
            entries.round = next;
        } else {
            // Keep stale keys distinct even if the round number runs out.
            entries.slots = slab::Slab::new();
            drop(entries);
            self.send_capacity_waiters = None;
        }
    }

    /// Increments the number of concurrent send streams.
    ///
    /// # Panics
    ///
    /// Panics on failure as this should have been validated before hand.
    pub fn inc_num_send_streams(&mut self, stream: &mut store::Ptr) {
        let slot = stream.stream_ptr();
        self.inc_num_send_streams_at(slot);
    }

    /// [`Self::inc_num_send_streams`] through a slot the caller already resolved.
    #[allow(
        unsafe_code,
        reason = "the counted flag is set through the slot the caller already resolved"
    )]
    pub fn inc_num_send_streams_at(&mut self, slot: *mut Stream) {
        assert!(self.can_inc_num_send_streams());
        // SAFETY: `slot` is the stream being counted. The flag write does not
        // remove it.
        assert!(unsafe { !(*slot).is_counted });

        self.num_send_streams += 1;
        // SAFETY: the caller resolved this live slot under exclusive stream-store
        // access; no insertion or removal occurs before this field access.
        unsafe { (*slot).is_counted = true };
        self.streams_open.store(true, Ordering::Release);
    }

    /// Returns true if the number of pending reset streams can be incremented.
    pub fn can_inc_num_reset_streams(&self) -> bool {
        self.max_local_reset_streams > self.num_local_reset_streams
    }

    /// Increments the number of pending reset streams.
    ///
    /// # Panics
    ///
    /// Panics on failure as this should have been validated before hand.
    pub fn inc_num_reset_streams(&mut self) {
        assert!(self.can_inc_num_reset_streams());

        self.num_local_reset_streams += 1;
    }

    pub(crate) fn max_remote_reset_streams(&self) -> usize {
        self.max_remote_reset_streams
    }

    /// Returns true if the number of pending REMOTE reset streams can be
    /// incremented.
    pub(crate) fn can_inc_num_remote_reset_streams(&self) -> bool {
        self.max_remote_reset_streams > self.num_remote_reset_streams
    }

    /// Increments the number of pending REMOTE reset streams.
    ///
    /// # Panics
    ///
    /// Panics on failure as this should have been validated before hand.
    pub(crate) fn inc_num_remote_reset_streams(&mut self) {
        assert!(self.can_inc_num_remote_reset_streams());

        self.num_remote_reset_streams += 1;
    }

    pub(crate) fn dec_num_remote_reset_streams(&mut self) {
        assert!(self.num_remote_reset_streams > 0);

        self.num_remote_reset_streams -= 1;
    }

    pub fn apply_remote_settings(&mut self, settings: &frame::Settings, is_initial: bool) {
        match settings.max_concurrent_streams() {
            Some(val) => self.max_send_streams = val as usize,
            None if is_initial => self.max_send_streams = usize::MAX,
            None => {}
        }
        self.deck = self.deck.min(self.max_send_streams / 8);
        self.offer_send_capacity();
    }

    /// Run a block of code that could potentially transition a stream's state.
    ///
    /// If the stream state transitions to closed, this function will perform
    /// all necessary cleanup.
    ///
    /// TODO: Is this function still needed?
    #[inline]
    pub fn transition<F, U>(&mut self, mut stream: store::Ptr, f: F) -> U
    where
        F: FnOnce(&mut Self, &mut store::Ptr) -> U,
    {
        // TODO: Does this need to be computed before performing the action?
        let is_pending_reset = stream.is_pending_reset_expiration();

        // Run the action
        let ret = f(self, &mut stream);

        self.transition_after(stream, is_pending_reset);

        ret
    }

    /// [`Self::transition`] using a slot the caller already resolved.
    ///
    /// The reset flag and the closed check are the two lookups around the
    /// action. The action must not remove this stream. Its later lookups can
    /// reborrow the slot, so the close check resolves a fresh pointer.
    #[inline]
    #[allow(
        unsafe_code,
        reason = "the reset flag and the closed check use the slot the caller already resolved"
    )]
    pub fn transition_at<F, U>(&mut self, mut stream: store::Ptr, slot: *mut Stream, f: F) -> U
    where
        F: FnOnce(&mut Self, &mut store::Ptr) -> U,
    {
        // SAFETY: `slot` is this stream's slab entry. The action does not
        // remove it; close cleanup runs only after the check below.
        let is_pending_reset = unsafe { (*slot).is_pending_reset_expiration() };
        let ret = f(self, &mut stream);
        // The callback may reborrow the stream through Ptr. Resolve again:
        // physical slot stability does not preserve an older borrow's tag.
        let slot = stream.stream_ptr();
        let closing =
            // SAFETY: the caller resolved this live slot under exclusive stream-store
            // access; no insertion or removal occurs before this field access.
            unsafe { (*slot).is_closed() && !((*slot).protocol_unlinked && (*slot).ref_count > 0) };
        if closing {
            self.finish_closed(stream, slot, is_pending_reset);
        }
        ret
    }

    /// The open-stream case is a closed-state check. Cleanup runs once, on close.
    #[inline]
    #[allow(
        unsafe_code,
        reason = "the closed check and close cleanup share one slab slot"
    )]
    pub fn transition_after(&mut self, mut stream: store::Ptr, is_reset_counted: bool) {
        let slot = stream.stream_ptr();
        // SAFETY: `slot` is this stream. Close cleanup runs only after the
        // check and does not read the pointer after the stream is removed.
        let closing =
            unsafe { (*slot).is_closed() && !((*slot).protocol_unlinked && (*slot).ref_count > 0) };
        if closing {
            self.finish_closed(stream, slot, is_reset_counted);
        }
    }

    #[cold]
    #[inline(never)]
    #[allow(
        unsafe_code,
        reason = "close cleanup reads the stream through the slot the caller already resolved"
    )]
    fn finish_closed(&mut self, mut stream: store::Ptr, slot: *mut Stream, is_reset_counted: bool) {
        // SAFETY: `slot` is this stream. Unlink updates the id map, not the
        // slab entry. The entry is removed only after the last read below.
        let unlinked = if unsafe { !(*slot).is_pending_reset_expiration() } {
            stream.unlink();
            if is_reset_counted {
                self.dec_num_reset_streams();
            }
            true
        } else {
            false
        };

        // SAFETY: the caller resolved this live slot under exclusive stream-store
        // access; no insertion or removal occurs before this field access.
        let should_dec = unsafe {
            if unlinked {
                (*slot).protocol_unlinked = true;
            }
            !(*slot).state.is_scheduled_reset() && (*slot).is_counted
        };
        if should_dec {
            // SAFETY: the caller resolved this live slot under exclusive stream-store
            // access; no insertion or removal occurs before this field access.
            let id = unsafe { (*slot).id };
            tracing::trace!("dec_num_streams; stream={:?}", id);
            self.dec_num_streams(slot, id);
        }
        // SAFETY: the caller resolved this live slot under exclusive stream-store
        // access; no insertion or removal occurs before this field access.
        if unsafe { (*slot).release_ready() } {
            // A clean end can leave a reset or push registration behind.
            // No handle remains to poll it. Release the task after unlocking
            // without scheduling it or disturbing already queued wakes.
            for task in stream.take_tasks().into_iter().flatten() {
                self.wakes.enqueue(Callback::Release(task));
            }
            stream.remove();
        }
    }

    /// Returns the maximum number of streams that can be initiated by this
    /// peer.
    pub(crate) fn max_send_streams(&self) -> usize {
        self.max_send_streams
    }

    /// Returns the maximum number of streams that can be initiated by the
    /// remote peer.
    pub(crate) fn max_recv_streams(&self) -> usize {
        self.max_recv_streams
    }

    #[allow(
        unsafe_code,
        reason = "the counted flag is cleared through the slot close cleanup already holds"
    )]
    fn dec_num_streams(&mut self, slot: *mut Stream, id: StreamId) {
        // SAFETY: `slot` is the stream `finish_closed` is releasing. The
        // slab entry stays until `remove`.
        assert!(unsafe { (*slot).is_counted });

        if self.peer.is_local_init(id) {
            assert!(self.num_send_streams > 0);
            self.num_send_streams -= 1;
            self.closes += 1;
            // SAFETY: the caller resolved this live slot under exclusive stream-store
            // access; no insertion or removal occurs before this field access.
            unsafe { (*slot).is_counted = false };
            // A queued open can run now. Clear before the connection poll
            // decides to skip the send lock.
            super::clear_buffer_idle(&self.buffer_idle);
            self.offer_send_capacity();
        } else {
            assert!(self.num_recv_streams > 0);
            self.num_recv_streams -= 1;
            // SAFETY: the caller resolved this live slot under exclusive stream-store
            // access; no insertion or removal occurs before this field access.
            unsafe { (*slot).is_counted = false };
        }
        if self.num_send_streams == 0 && self.num_recv_streams == 0 && self.owners <= 1 {
            self.streams_open.store(false, Ordering::Release);
        }
    }

    fn dec_num_reset_streams(&mut self) {
        assert!(self.num_local_reset_streams > 0);
        self.num_local_reset_streams -= 1;
    }
}

impl Drop for Counts {
    fn drop(&mut self) {
        use std::thread;

        if !thread::panicking() {
            debug_assert!(!self.has_streams());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h2_backend::frame::DEFAULT_INITIAL_WINDOW_SIZE;

    fn counts() -> Counts {
        framing_counts(peer::Dyn::Server, false)
    }

    fn framing_counts(peer: peer::Dyn, reserve: bool) -> Counts {
        Counts::new(
            peer,
            &Config {
                initial_max_send_streams: 0,
                local_max_buffer_size: 0,
                local_next_stream_id: if peer.is_server() { 2.into() } else { 1.into() },
                local_push_enabled: false,
                extended_connect_protocol_enabled: false,
                local_reset_duration: Duration::ZERO,
                local_reset_max: 0,
                remote_reset_max: 0,
                remote_init_window_sz: DEFAULT_INITIAL_WINDOW_SIZE,
                remote_max_initiated: None,
                local_max_error_reset_streams: None,
                data_frame_budget: DEFAULT_DATA_FRAME_BUDGET,
                default_small_data_reserve: reserve,
            },
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn reader_turn_only_on_a_queued_default_budget_crossing() {
        for (peer, enabled) in [
            (peer::Dyn::Server, false),
            (peer::Dyn::Client, false),
            (peer::Dyn::Client, true),
        ] {
            let mut c = framing_counts(peer, enabled);
            // Exhausting the separate reserve cannot disable this check.
            c.small_data_reserve_remaining = 0;
            let quarter = DEFAULT_DATA_FRAME_BUDGET / 4;
            c.data_frame_budget.available = quarter + 1;
            assert!(!c.record_queued_data_frame(255).unwrap());
            assert_eq!(c.record_queued_data_frame(255).unwrap(), enabled);
            assert!(!c.record_queued_data_frame(255).unwrap());
            assert!(!c.record_queued_data_frame(0).unwrap());
            assert!(!c.record_queued_data_frame(258).unwrap());
            assert_eq!(c.data_frame_budget.available, quarter);
            c.record_discarded_data_frame(255).unwrap();
            assert!(!c.record_queued_data_frame(255).unwrap());
            c.release_data_frame(254);
            assert_eq!(c.record_queued_data_frame(255).unwrap(), enabled);
            c.data_frame_budget.available = 1;
            assert!(c.record_queued_data_frame(254).is_err());
            assert_eq!(c.data_frame_budget.available, 1);
        }
    }

    #[test]
    fn reader_turn_retries_are_bounded_without_replenishment() {
        for enabled in [false, true] {
            let mut counts = framing_counts(peer::Dyn::Client, enabled);
            let mut turns = Vec::new();
            // One unit per DATA. Without replenishment the client yields at
            // most once for the initial threshold and once per lower bit.
            for _ in 0..DEFAULT_DATA_FRAME_BUDGET {
                if counts.record_queued_data_frame(255).unwrap() {
                    turns.push(counts.data_frame_budget.available);
                }
            }
            if enabled {
                assert_eq!(
                    turns,
                    [
                        6399, 4095, 2047, 1023, 511, 255, 127, 63, 31, 15, 7, 3, 1, 0
                    ]
                );
            } else {
                assert!(turns.is_empty());
            }
            assert!(counts.record_queued_data_frame(255).is_err());
        }
    }

    #[test]
    fn equivalent_registration_retains_one_handle_without_a_deferred_drop() {
        use std::sync::atomic::AtomicUsize;

        struct Task(AtomicUsize);
        impl std::task::Wake for Task {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let task = Arc::new(Task(AtomicUsize::new(0)));
        let waker = Waker::from(task.clone());
        let cx = Context::from_waker(&waker);
        let mut batch = WakeBatch::default();
        let mut slot = None;
        for _ in 0..3 {
            batch.register(&mut slot, &cx);
            assert_eq!(Arc::strong_count(&task), 3);
            assert!(batch.is_empty());
        }
        batch.push(slot.take());
        assert_eq!(task.0.load(Ordering::Relaxed), 0);
        batch.run();
        assert_eq!(task.0.load(Ordering::Relaxed), 1);
        assert_eq!(Arc::strong_count(&task), 2);
    }

    #[test]
    fn requests_queue_ahead_only_while_streams_keep_finishing() {
        let mut counts = counts();
        counts.max_send_streams = 256;
        counts.num_send_streams = 256;
        counts.closes = 200;
        assert!(counts.expire_grants());
        assert_eq!(counts.free_send_streams(true), 20);
        counts.closes = 1_000_000;
        assert!(counts.expire_grants());
        assert_eq!(counts.free_send_streams(true), 32);
        assert_eq!(counts.free_send_streams(false), 0);

        // A lower peer limit applies at once.
        let mut settings = frame::Settings::default();
        settings.set_max_concurrent_streams(Some(16));
        counts.apply_remote_settings(&settings, false);
        assert_eq!(counts.deck, 2);
        assert!(!counts.can_reserve_send_stream());

        // Nothing finished for a period, so nothing may queue ahead.
        assert!(!counts.expire_grants());
        assert_eq!(counts.deck, 0);
        counts.max_send_streams = 1;
        counts.closes = 1_000_000;
        assert!(!counts.expire_grants());
        counts.num_send_streams = 0;
    }

    #[test]
    fn admission_drain_reuses_slots_without_reusing_registrations() {
        // Debug builds can give `Waker::noop()` and its clone different
        // vtables, which `will_wake` compares.
        struct Task(AtomicBool);
        impl std::task::Wake for Task {
            fn wake(self: Arc<Self>) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let task = Waker::from(Arc::new(Task(AtomicBool::new(false))));
        let mut counts = counts();
        for round in [7, u64::MAX] {
            let queue = counts
                .send_capacity_waiters
                .get_or_insert_with(Arc::default)
                .clone();
            queue.lock().unwrap().round = round;
            let mut stale = None;
            drop(counts.wait_send_capacity(task.clone(), &mut stale, true));
            counts.mark_send_capacity_change();
            std::mem::take(&mut counts.wakes).run();

            let mut next = None;
            drop(counts.wait_send_capacity(task.clone(), &mut next, true));
            let current = next.as_ref().unwrap();
            assert_eq!(current.index, stale.as_ref().unwrap().index);
            assert_eq!(Arc::ptr_eq(&queue, &current.queue), round != u64::MAX);
            assert!(!stale.as_ref().unwrap().will_wake(&task));
            drop(stale);
            assert!(current.will_wake(&task));
            assert_eq!(current.queue.lock().unwrap().slots.len(), 1);
            counts.mark_send_capacity_change();
            assert_eq!(counts.wakes.len, 1);
            std::mem::take(&mut counts.wakes).run();
        }
    }

    #[test]
    fn admission_cancellation_releases_tasks_outside_the_queue_lock() {
        struct Probe(Arc<Admissions>, Arc<AtomicBool>);

        impl std::task::Wake for Probe {
            fn wake(self: Arc<Self>) {
                panic!("canceled waiter woke");
            }
        }

        impl Drop for Probe {
            fn drop(&mut self) {
                let queue = self.0.try_lock().unwrap();
                assert!(queue.slots.is_empty());
                self.1.store(true, Ordering::Release);
            }
        }

        let mut counts = counts();
        let queue = counts
            .send_capacity_waiters
            .get_or_insert_with(Arc::default)
            .clone();
        let released = Arc::new(AtomicBool::new(false));
        for _ in 0..257 {
            released.store(false, Ordering::Release);
            let mut slot = None;
            let task = Arc::new(Probe(queue.clone(), released.clone()));
            drop(counts.wait_send_capacity(Waker::from(task), &mut slot, true));
            assert_eq!(slot.as_ref().unwrap().index, 0);
            drop(slot);
            assert!(released.load(Ordering::Acquire));
        }
        counts.mark_send_capacity_change();
        assert!(counts.wakes.is_empty());
    }

    #[test]
    fn admission_cancel_racing_with_drain_delivers_at_most_once() {
        use std::sync::atomic::AtomicUsize;

        #[derive(Default)]
        struct Task(AtomicUsize);
        impl std::task::Wake for Task {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        let mut counts = counts();
        let tasks: [Arc<Task>; 257] = std::array::from_fn(|_| Arc::default());
        let mut cancelled = Vec::new();
        let mut live = Vec::new();
        for (i, task) in tasks.iter().enumerate() {
            let mut slot = None;
            drop(counts.wait_send_capacity(Waker::from(task.clone()), &mut slot, true));
            if i % 2 == 0 {
                cancelled.push(slot);
            } else {
                live.push(slot);
            }
        }
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                drop(cancelled);
            });
            start.wait();
            counts.mark_send_capacity_change();
            counts.mark_send_capacity_change();
            std::mem::take(&mut counts.wakes).run();
        });
        for (i, task) in tasks.iter().enumerate() {
            let wakes = task.0.load(Ordering::Relaxed);
            assert!(wakes <= 1);
            if i % 2 != 0 {
                assert_eq!(wakes, 1);
            }
            assert_eq!(Arc::strong_count(task), 1);
        }
        drop(live);
    }

    #[test]
    fn admission_waiters_repoll_cancel_and_requeue_once_per_round() {
        use std::sync::atomic::AtomicUsize;

        struct Task(AtomicUsize);
        impl std::task::Wake for Task {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let mut counts = counts();
        let task = Arc::new(Task(AtomicUsize::new(0)));
        let waker = Waker::from(task.clone());
        let mut slots: [_; 64] = std::array::from_fn(|_| None);
        let queued = |counts: &Counts| {
            counts
                .send_capacity_waiters
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .slots
                .len()
        };
        for round in 1..=3 {
            for _ in 0..3 {
                for slot in &mut slots {
                    drop(counts.wait_send_capacity(waker.clone(), slot, true));
                    std::mem::take(&mut counts.wakes).run();
                }
                assert_eq!(queued(&counts), slots.len());
            }
            for slot in &mut slots[1..] {
                *slot = None;
            }
            assert_eq!(Arc::strong_count(&task), 3);
            drop(counts.wait_send_capacity(waker.clone(), &mut slots[0], true));
            std::mem::take(&mut counts.wakes).run();
            drop(counts.wait_send_capacity(waker.clone(), &mut slots[1], true));
            assert_eq!(queued(&counts), 2);
            counts.mark_send_capacity_change();
            counts.mark_send_capacity_change();
            assert_eq!(queued(&counts), 0);
            assert_eq!(task.0.load(Ordering::Relaxed), (round - 1) * 2);
            std::mem::take(&mut counts.wakes).run();
            assert_eq!(task.0.load(Ordering::Relaxed), round * 2);
            assert_eq!(Arc::strong_count(&task), 2);
        }
    }

    #[test]
    fn all_stream_tasks_and_the_driver_fit_inline() {
        let mut counts = counts();
        let mut stream = Stream::new(1.into(), 0, 0);
        let cx = std::task::Context::from_waker(Waker::noop());
        stream.wait_send(&cx, &mut counts);
        stream.wait_drain(&cx, &mut counts);
        stream.recv_task = Some(cx.waker().clone());
        stream.push_task = Some(cx.waker().clone());
        counts.wakes.push(Some(cx.waker().clone()));
        stream.notify_all(&mut counts);
        stream.notify_all(&mut counts);
        assert_eq!(counts.wakes.len, 5);
        assert_eq!(counts.wakes.extra.capacity(), 0);
    }

    #[test]
    fn budget_is_bounded() {
        let mut budget = Budget::new(10);

        budget.consume(4).unwrap();
        budget.replenish(20);
        assert_eq!(budget.available, 10);
    }

    #[test]
    fn budget_reports_exhaustion_without_underflowing() {
        let mut budget = Budget::new(10);

        budget.consume(10).unwrap();
        assert!(budget.consume(1).is_err());
        assert_eq!(budget.available, 0);
    }

    #[test]
    fn good_sized_data_frames_do_not_exhaust_budget() {
        let mut counts = counts();

        for _ in 0..1_000_000 {
            counts
                .record_data_frame(DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD)
                .unwrap();
        }
    }

    #[test]
    fn consumed_small_data_frames_do_not_exhaust_budget() {
        let mut counts = counts();

        for _ in 0..1_000_000 {
            counts.record_data_frame(1).unwrap();
            counts.release_data_frame(1);
        }
    }

    #[test]
    fn empty_data_frames_do_not_consume_data_frame_budget() {
        let mut counts = counts();
        counts.data_frame_budget = Budget::new(0);

        for _ in 0..MAX_RECV_EMPTY_DATA_FRAMES {
            counts.record_data_frame(0).unwrap();
        }

        // Empty frames have their own limit, while a non-empty small frame
        // still consumes the independently configured DATA frame budget.
        assert!(counts.record_data_frame(0).is_err());
        assert!(counts.record_data_frame(1).is_err());
    }

    #[test]
    fn large_data_frames_do_not_replenish_empty_data_frame_limit() {
        let mut counts = counts();

        for _ in 0..MAX_RECV_EMPTY_DATA_FRAMES {
            counts.record_data_frame(0).unwrap();
            counts
                .record_data_frame(DEFAULT_DATA_FRAME_OVERHEAD_THRESHOLD * 2)
                .unwrap();
        }
        assert!(counts.record_data_frame(0).is_err());
    }
    #[test]
    fn discarded_debt_stays_in_the_one_aggregate_budget() {
        let mut c = counts();
        c.data_frame_budget = Budget::new(512);
        c.record_discarded_data_frame(9).unwrap(); // 247
        c.record_data_frame(9).unwrap(); // 247
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (18, 247)
        );
        assert!(c.record_discarded_data_frame(9).is_err());
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (18, 247)
        );

        c.record_data_frame(356).unwrap(); // 100 large-frame credit
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (118, 247)
        );
        c.release_data_frame(9); // queue refund, debt clamps to outstanding units
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (365, 147)
        );
        c.credit_discarded_for_consumed_data(9);
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (512, 0)
        );
    }

    #[test]
    fn large_credit_cannot_leave_debt_that_can_be_credited_twice() {
        let mut c = counts();
        c.data_frame_budget = Budget::new(512);
        c.record_discarded_data_frame(9).unwrap();
        c.record_data_frame(503).unwrap();
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (512, 0)
        );
        c.record_data_frame(9).unwrap();
        c.credit_discarded_for_consumed_data(9);
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (265, 0)
        );
    }

    #[test]
    fn consumed_small_frame_credit_is_bounded_by_both_debt_and_frame_cost() {
        let mut c = counts();
        c.data_frame_budget = Budget::new(512);
        c.record_discarded_data_frame(9).unwrap();
        c.record_discarded_data_frame(9).unwrap();
        c.credit_discarded_for_consumed_data(100); // credit 156, not all 494
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (174, 338)
        );
        c.credit_discarded_for_consumed_data(0);
        c.credit_discarded_for_consumed_data(256);
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (174, 338)
        );
        c.credit_discarded_for_consumed_data(9);
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (421, 91)
        );
        c.credit_discarded_for_consumed_data(9);
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (512, 0)
        );
    }

    #[test]
    fn discarded_debt_handles_maximum_configured_budget_without_overflow() {
        let mut c = counts();
        c.data_frame_budget = Budget::new(usize::MAX);
        c.record_discarded_data_frame(1).unwrap();
        assert_eq!(c.discarded_data_frame_debt, 255);
        c.record_data_frame(usize::MAX).unwrap();
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (usize::MAX, 0)
        );
    }

    #[test]
    fn each_queue_refund_clamps_previously_replenished_debt() {
        let mut c = counts();
        c.data_frame_budget = Budget::new(1024);
        c.record_discarded_data_frame(9).unwrap();
        c.record_data_frame(9).unwrap();
        c.record_data_frame(9).unwrap();
        c.record_data_frame(556).unwrap(); // 300 credit
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (583, 247)
        );
        c.release_data_frame(9);
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (830, 194)
        );
        c.release_data_frame(9);
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (1024, 0)
        );
        c.record_data_frame(9).unwrap();
        c.credit_discarded_for_consumed_data(9);
        assert_eq!(
            (c.data_frame_budget.available, c.discarded_data_frame_debt),
            (777, 0)
        );
    }
}
