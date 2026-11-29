//! A few persistent helper threads for the fast search pass (decision 65): the providers of one
//! keystroke run side by side on the fast cores instead of one after another. Threads are made
//! once at start (flat memory, no thread creation per keystroke) and sleep when idle.

use crossbeam_channel::{unbounded, Sender};

type Job = Box<dyn FnOnce() + Send + 'static>;

pub struct Pool {
    tx: Sender<Job>,
    threads: usize,
}

impl Pool {
    /// `threads` helpers (0 = None). `init` runs first on every helper (COM, QoS).
    pub fn new(threads: usize, init: Option<fn()>) -> Option<Pool> {
        if threads == 0 {
            return None;
        }
        let (tx, rx) = unbounded::<Job>();
        let mut made = 0;
        for i in 0..threads {
            let rx = rx.clone();
            let ok = std::thread::Builder::new()
                .name(format!("glare-search-{}", i + 1))
                .stack_size(512 * 1024)
                .spawn(move || {
                    if let Some(f) = init {
                        f();
                    }
                    for job in rx {
                        // a job is already guarded per provider; this only keeps the helper alive
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    }
                })
                .is_ok();
            if ok {
                made += 1;
            }
        }
        (made > 0).then_some(Pool { tx, threads: made })
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Runs every job and returns their results in the same order. The calling thread does the
    /// first job itself, the helpers the rest.
    pub fn map<T: Send + 'static>(&self, jobs: Vec<Box<dyn FnOnce() -> T + Send + 'static>>) -> Vec<T> {
        let n = jobs.len();
        let (rtx, rrx) = unbounded::<(usize, T)>();
        let mut it = jobs.into_iter().enumerate();
        let first = it.next();
        for (i, j) in it {
            let rtx = rtx.clone();
            let _ = self.tx.send(Box::new(move || {
                let r = j();
                let _ = rtx.send((i, r));
            }));
        }
        drop(rtx);
        let mut out: Vec<Option<T>> = (0..n).map(|_| None).collect();
        if let Some((i, j)) = first {
            out[i] = Some(j());
        }
        // ends early only if a job panicked (its sender is gone): that job just has no result
        for (i, r) in rrx.iter() {
            out[i] = Some(r);
        }
        out.into_iter().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_and_survives_a_panic() {
        let p = Pool::new(3, None).unwrap();
        let jobs: Vec<Box<dyn FnOnce() -> usize + Send>> = (0..8usize)
            .map(|i| {
                Box::new(move || {
                    std::thread::sleep(std::time::Duration::from_millis((8 - i as u64) * 2));
                    i
                }) as Box<dyn FnOnce() -> usize + Send>
            })
            .collect();
        assert_eq!(p.map(jobs), (0..8).collect::<Vec<_>>());
        let jobs: Vec<Box<dyn FnOnce() -> usize + Send>> = vec![Box::new(|| 1), Box::new(|| panic!("boom")), Box::new(|| 3)];
        assert_eq!(p.map(jobs), vec![1, 3]);
        // still works afterwards
        let jobs: Vec<Box<dyn FnOnce() -> usize + Send>> = vec![Box::new(|| 7), Box::new(|| 8)];
        assert_eq!(p.map(jobs), vec![7, 8]);
    }
}
