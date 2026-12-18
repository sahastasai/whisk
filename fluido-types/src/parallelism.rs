use std::sync::atomic::{AtomicUsize, Ordering};

/// The thread budget for a search phase, including the caller.
pub fn worker_limit(default: usize) -> usize {
    let requested = std::env::var("FLUIDO_JOBS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(default)
        .clamp(1, crate::resource::WORKERS);
    requested.min(std::thread::available_parallelism().map_or(1, usize::from))
}

/// Keep small batches serial. On wider hosts use a larger budget for independent work.
pub fn batch_worker_limit(work_items: usize) -> usize {
    let available = std::thread::available_parallelism().map_or(1, usize::from);
    let default = if work_items < crate::resource::BATCH_PARALLEL_MIN {
        1
    } else if available >= 12 {
        crate::resource::WORKERS
    } else {
        4
    };
    worker_limit(default)
}

/// Slots for threads besides the original caller. Nested work borrows from the same budget.
pub struct WorkerBudget(AtomicUsize);

impl WorkerBudget {
    pub fn new(workers: usize) -> Self {
        Self(AtomicUsize::new(workers.clamp(1, crate::resource::WORKERS) - 1))
    }

    pub fn claim(&self, count: usize) -> WorkerSlots<'_> {
        let mut available = self.0.load(Ordering::Relaxed);
        loop {
            let taken = count.min(available);
            if taken == 0 {
                return WorkerSlots {
                    budget: self,
                    count: 0,
                };
            }
            match self.0.compare_exchange_weak(
                available,
                available - taken,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => {
                    return WorkerSlots {
                        budget: self,
                        count: taken,
                    }
                }
                Err(observed) => available = observed,
            }
        }
    }
}

pub struct WorkerSlots<'a> {
    budget: &'a WorkerBudget,
    count: usize,
}

impl WorkerSlots<'_> {
    pub fn count(&self) -> usize {
        self.count
    }
}

impl Drop for WorkerSlots<'_> {
    fn drop(&mut self) {
        if self.count != 0 {
            self.budget.0.fetch_add(self.count, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_leases_share_one_budget_and_return_slots() {
        let budget = WorkerBudget(AtomicUsize::new(3));
        let outer = budget.claim(1);
        let rendezvous = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            let worker = || {
                let slots = budget.claim(2);
                rendezvous.wait();
                rendezvous.wait();
                slots.count()
            };
            let first = scope.spawn(worker);
            let second = scope.spawn(worker);
            rendezvous.wait();
            let remaining = budget.claim(4).count();
            rendezvous.wait();
            assert_eq!(remaining, 0);
            assert_eq!(first.join().unwrap() + second.join().unwrap(), 2);
        });
        assert_eq!(budget.claim(8).count(), 2);
        drop(outer);
        assert_eq!(budget.claim(8).count(), 3);
    }
}
