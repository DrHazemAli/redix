use std::{
    sync::mpsc::{SyncSender, sync_channel},
    thread,
};
type Job<S> = Box<dyn FnOnce(&mut S) + Send>;
pub struct Worker<S>(SyncSender<Job<S>>);
impl<S: Send + 'static> Worker<S> {
    pub fn start(id: usize, init: impl FnOnce() -> S + Send + 'static) -> Self {
        let (tx, rx) = sync_channel::<Job<S>>(128);
        thread::Builder::new()
            .name(format!("shard-{id}"))
            .spawn(move || {
                #[cfg(target_os = "linux")]
                if let Some(core) = core_affinity::get_core_ids().and_then(|v| v.get(id).copied()) {
                    assert!(core_affinity::set_for_current(core));
                }
                let mut s = init();
                for job in rx {
                    job(&mut s)
                }
            })
            .expect("owner thread");
        Self(tx)
    }
    pub fn call<T: Send + 'static>(&self, job: impl FnOnce(&mut S) -> T + Send + 'static) -> T {
        let (tx, rx) = sync_channel(1);
        self.0
            .send(Box::new(move |s| {
                let _ = tx.send(job(s));
            }))
            .expect("owner stopped");
        rx.recv().expect("lost owner")
    }
    /// Private mailbox held until drop. Acquire only in canonical owner order.
    pub fn reserve(&self) -> Self {
        let (tx, rx) = sync_channel::<Job<S>>(1);
        let (ready, grant) = sync_channel(1);
        self.0
            .send(Box::new(move |s| {
                if ready.send(()).is_ok() {
                    for job in rx {
                        job(s)
                    }
                }
            }))
            .expect("owner stopped");
        grant.recv().expect("lost owner");
        Self(tx)
    }
}
