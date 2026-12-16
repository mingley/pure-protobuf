"""Follow an exhausted run_handler select through Tokio 1.53.1's defer queue."""


def instrument(tokio, edit, append):
    """Apply after RX-10j instrument() to the private copy used for capture."""
    coop = tokio / "src/task/coop"
    queue = tokio / "src/runtime/scheduler/defer.rs"
    marks = tokio.parent / "rxmark/marks.rs"

    # Arm only the first budget check of this particular run_handler select.
    # Ordinary poll_proceed failures (including no-op wakers) never arm a tag.
    edit(coop / "rx14.rs", "        add(12, 1);",
         "        add(12, 1);\n        rxmark::arm_defer();")
    edit(coop / "mod.rs", "            register_waker(cx);\n\n            Poll::Pending", """
            let id = rxmark::begin_defer(cx.waker());
            register_waker(cx);
            rxmark::end_defer(id);

            Poll::Pending""")

    # Keep the original LIFO ordering, last-element will_wake check, and one
    # clone per insertion. The ID travels with that slot, never with a thread.
    edit(queue, "deferred: RefCell<Vec<Waker>>", "deferred: RefCell<Vec<(Waker, u32)>>")
    sig = "pub(crate) fn defer(&self, waker: &Waker) {"
    edit(queue, sig, sig + "\n        let id = rxmark::defer_id(waker);")
    edit(queue, """if let Some(last) = deferred.last() {
            if last.will_wake(waker) {""", """if let Some((last, owner)) = deferred.last_mut() {
            if last.will_wake(waker) {
                if id != 0 {
                    assert_eq!(*owner, 0, "ambiguous deferred child");
                    *owner = id;
                    rxmark::record(id, 21);
                }""")
    edit(queue, "deferred.push(waker.clone());", """deferred.push((waker.clone(), id));
        if id != 0 {
            // futures-util's ArcWake clone preserves the Task allocation.
            assert_eq!(deferred.last().unwrap().0.data(), waker.data());
            rxmark::record(id, 20);
        }""")
    edit(queue, """while let Some(waker) = self.deferred.borrow_mut().pop() {
            waker.wake();""", """while let Some((waker, id)) = self.deferred.borrow_mut().pop() {
            if id == 0 {
                waker.wake();
            } else {
                rxmark::dispatch_deferred(id, waker);
            }""")
    # taskdump is off in this workload. It cannot consume a tagged wake.
    edit(queue, "std::mem::take(&mut *deferred)", """std::mem::take(&mut *deferred).into_iter()
            .map(|(waker, id)| { assert_eq!(id, 0); waker }).collect()""")
    append(marks, """
thread_local! {
    static ARMED_RPC: Cell<u32> = const { Cell::new(0) };
    static REGISTERING_RPC: Cell<u32> = const { Cell::new(0) };
    static DISPATCH: Cell<Option<(u32, *const (), bool)>> = const { Cell::new(None) };
}

pub fn arm_defer() {
    assert_eq!(ARMED_RPC.replace(current_rpc()), 0);
}

pub fn begin_defer(waker: &std::task::Waker) -> u32 {
    let id = ARMED_RPC.take();
    if id == 0 {
        // The fields encode one deferral. Reject an exhausted repoll of
        // the same select before the handler starts instead of conflating it.
        if let Some(active) = START.get() {
            let r = row(active.0).unwrap();
            assert!(r[18].load(Relaxed) == 0 || r[10].load(Relaxed) != 0,
                    "repeated pre-handler deferral");
        }
        return 0;
    }
    assert_eq!(id, current_rpc());
    assert_child(id, waker);
    record(id, 18);
    assert_eq!(REGISTERING_RPC.replace(id), 0);
    id
}

pub fn defer_id(waker: &std::task::Waker) -> u32 {
    let id = REGISTERING_RPC.take();
    if id != 0 {
        assert_child(id, waker);
        record(id, 19);
    }
    id
}

pub fn end_defer(id: u32) {
    if id != 0 {
        assert_eq!(REGISTERING_RPC.get(), 0, "registration bypassed Tokio Defer");
        record(id, 24);
    }
}

// Restrict attribution to the synchronous wake of the tagged slot. The
// child callback must match its Arc and may enter only once, even if the
// resulting notification invokes other callbacks on this same thread.
pub fn deferred_rpc() -> u32 {
    DISPATCH.get().map_or(0, |(id, _, _)| id)
}

pub fn assert_dispatch(id: u32, task: *const ()) {
    assert_eq!(DISPATCH.get(), Some((id, task, false)), "unrelated or nested child wake");
    DISPATCH.set(Some((id, task, true)));
}

pub fn dispatch_deferred(id: u32, waker: std::task::Waker) {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) { DISPATCH.set(None); }
    }
    assert!(DISPATCH.get().is_none());
    DISPATCH.set(Some((id, waker.data(), false)));
    let _clear = Clear;
    record(id, 22);
    waker.wake();
    record(id, 23);
    assert!(DISPATCH.get().unwrap().2, "missing child wake");
}
""")
