//! Process reservations are durable; only an explicitly suspended, currently owned
//! operation releases *execution* capacity. Lost reap proof still blocks admission.
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

pub(crate) struct SlotController {
    pool: Arc<Semaphore>,
    owners: Mutex<BTreeMap<String, Weak<Operation>>>,
}
impl Default for SlotController {
    fn default() -> Self {
        Self {
            pool: Arc::new(Semaphore::new(2)),
            owners: Mutex::default(),
        }
    }
}
pub(crate) struct Operation {
    pool: Arc<Semaphore>,
    held: Mutex<Option<OwnedSemaphorePermit>>,
    pause: watch::Sender<bool>,
}
impl SlotController {
    pub(super) fn reserve(&self) -> Option<OwnedSemaphorePermit> {
        self.pool.clone().try_acquire_owned().ok()
    }
    pub(super) fn bind(&self, id: &str, permit: OwnedSemaphorePermit) -> Arc<Operation> {
        let op = Arc::new(Operation {
            pool: self.pool.clone(),
            held: Mutex::new(Some(permit)),
            pause: watch::channel(false).0,
        });
        let mut map = self.owners.lock().expect("slot map");
        map.retain(|_, op| op.strong_count() != 0);
        map.insert(id.into(), Arc::downgrade(&op));
        op
    }
    pub(crate) fn operation(&self, id: &str) -> Option<Arc<Operation>> {
        self.owners.lock().ok()?.get(id)?.upgrade()
    }
    pub(super) fn paused(&self) -> Vec<String> {
        self.owners
            .lock()
            .expect("slot map")
            .iter()
            .filter_map(|(k, v)| {
                v.upgrade()
                    .filter(|op| *op.pause.borrow())
                    .map(|_| k.clone())
            })
            .collect()
    }
}
impl Operation {
    pub(crate) fn clock(&self) -> watch::Receiver<bool> {
        self.pause.subscribe()
    }
    pub(crate) fn release(&self) {
        let mut held = self.held.lock().expect("slot owner");
        if held.is_some() {
            self.pause.send_replace(true);
            held.take();
        }
    }
    pub(crate) async fn reacquire(&self, mut stop: watch::Receiver<bool>) -> Result<(), String> {
        if self.held.lock().map_err(|_| "slot unavailable")?.is_some() {
            return Ok(());
        }
        let permit = tokio::select! {
            biased;
            _ = stop.wait_for(|stopped|*stopped)=>return Err("Worker stopped".into()),
            p=self.pool.clone().acquire_owned()=>p.map_err(|_|"slot unavailable")?,
        };
        let mut held = self.held.lock().map_err(|_| "slot unavailable")?;
        if *stop.borrow() || stop.has_changed().is_err() {
            return Err("Worker stopped".into());
        }
        if held.is_none() {
            *held = Some(permit);
        }
        self.pause.send_replace(false);
        Ok(())
    }
}
