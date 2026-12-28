use std::time::Duration;

/// What this thread has worked so far. On a busy machine it also waits for its turn, which says nothing about our code.
pub fn worked() -> Duration {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}
