"""Attribute one deferred child wake in a private futures-util 0.3.34 copy."""


def instrument(futures_util, edit, append):
    src = futures_util / "src/stream/futures_unordered"
    task, poll = src / "task.rs", src / "mod.rs"

    # Task::waker_ref uses Arc::as_ptr for the raw Waker data. Verify the
    # actual Arc inside the matching Tokio dispatch. Never persist its address.
    entry = "let inner = match arc_self.ready_to_run_queue.upgrade() {"
    edit(task, entry, """let rx_id = rxmark::deferred_rpc();
        if rx_id != 0 {
            rxmark::assert_dispatch(rx_id, Arc::as_ptr(arc_self).cast::<()>());
            rxmark::record(rx_id, 25);
        }
        """ + entry)

    # Only the winner tags the queue entry. A duplicate wake cannot claim
    # an earlier insertion, even if it arrived on the same child waker.
    queued = "pub(super) queued: AtomicBool,"
    edit(task, queued, queued + "\n    pub(super) rx_ready: atomic::AtomicU32,")
    init = "queued: AtomicBool::new(true),"
    edit(poll, init, init + "\n            rx_ready: atomic::AtomicU32::new(0),", 2)
    edit(task, """        if !prev {
            inner.enqueue(Arc::as_ptr(arc_self));
            inner.waker.wake();
        }""", """        if !prev {
            if rx_id != 0 {
                arc_self.rx_ready.store(rx_id, Ordering::Release);
                rxmark::record(rx_id, 26);
            }
            inner.enqueue(Arc::as_ptr(arc_self));
            if rx_id != 0 {
                rxmark::record(rx_id, 27);
            }
            inner.waker.wake();
            if rx_id != 0 {
                rxmark::record(rx_id, 29);
            }
        } else if rx_id != 0 {
            rxmark::record(rx_id, 28);
        }""")

    # Consume the tag after dequeue and before clearing queued, so a new
    # producer cannot replace it. Record once the normal drop guard exists.
    # The consumer may be running before enqueue() or wake() returns.
    clear = "let prev = task.queued.swap(false, SeqCst);"
    edit(poll, clear, """let rx_id = task.rx_ready.load(Acquire);
            if rx_id != 0 {
                task.rx_ready.store(0, Relaxed);
            }
            """ + clear)
    guard = "let mut bomb = Bomb { task: Some(task), queue: &mut *self };"
    edit(poll, guard, guard + """
            if rx_id != 0 {
                rxmark::record(rx_id, 31);
            }""")
