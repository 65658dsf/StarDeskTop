//! Jobs that own COM, Media Foundation or graphics resources belong to the
//! manager. Disconnect their queues before joining, and join before MFShutdown.
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

#[derive(Default)]
pub struct Shutdown(AtomicBool);

impl Shutdown {
    pub fn requested(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
pub struct Workers {
    closing: Arc<Shutdown>,
    threads: Vec<JoinHandle<()>>,
}

impl Workers {
    pub fn spawn(&mut self, job: impl FnOnce(&Shutdown) + Send + 'static) {
        self.start(thread::Builder::new(), job)
            .expect("无法启动桌面后台任务");
    }

    pub fn start(
        &mut self,
        builder: thread::Builder,
        job: impl FnOnce(&Shutdown) + Send + 'static,
    ) -> std::io::Result<()> {
        self.threads.retain(|thread| !thread.is_finished());
        let closing = self.closing.clone();
        self.threads.push(builder.spawn(move || {
            if !closing.requested() {
                job(&closing);
            }
        })?);
        Ok(())
    }

    pub fn stop(&self) {
        self.closing.0.store(true, Ordering::Relaxed);
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.stop();
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn shuts_down_before_the_runtime_even_when_a_queue_is_full() {
        let (tx, rx) = mpsc::sync_channel(1);
        let (ready, started) = mpsc::channel();
        let (done, joined) = mpsc::channel();
        let mut workers = Workers::default();
        workers.spawn(move |stop| {
            tx.send(()).unwrap();
            ready.send(()).unwrap();
            assert!(tx.send(()).is_err());
            done.send(stop.requested()).unwrap();
        });
        started.recv().unwrap();
        workers.stop();
        drop(rx);
        drop(workers);
        assert_eq!(joined.try_recv(), Ok(true));
    }
}
