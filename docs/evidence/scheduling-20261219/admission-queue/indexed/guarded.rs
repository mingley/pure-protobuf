// Model a blocked poll under the production stream mutex. The connection
// stays saturated. The driver has one thread, so no lock owner can park.
use crate::lock::Mutex;

struct Guarded {
    engine: Mutex<Counts>,
    send: Mutex<()>,
}

impl Default for Guarded {
    fn default() -> Self {
        Self {
            engine: Mutex::new(Counts::default()),
            send: Mutex::new(()),
        }
    }
}

impl Guarded {
    #[cfg(feature = "before")]
    fn park(&self, cx: &Context<'_>, waiter: &mut Option<Arc<atomic_waker::AtomicWaker>>) {
        let mut counts = self.engine.lock().unwrap();
        let send = self.send.lock().unwrap();
        counts.wait_send_capacity(cx, waiter);
        drop(send);
        if !counts.wakes.is_empty() {
            let batch = std::mem::take(&mut counts.wakes);
            drop(counts);
            batch.run();
        }
    }

    #[cfg(not(feature = "before"))]
    fn park(&self, cx: &Context<'_>, waiter: &mut Option<Admission>) {
        let counts = self.engine.lock().unwrap();
        if waiter
            .as_ref()
            .is_some_and(|slot| slot.will_wake(cx.waker()))
        {
            return;
        }
        drop(counts);
        let task = cx.waker().clone();
        let mut counts = self.engine.lock().unwrap();
        let old = counts.wait_send_capacity(task, waiter);
        drop(counts);
        drop(old);
    }

    fn drain(&self) {
        let mut counts = self.engine.lock().unwrap();
        counts.mark_send_capacity_change();
        let batch = std::mem::take(&mut counts.wakes);
        drop(counts);
        batch.run();
    }
}
