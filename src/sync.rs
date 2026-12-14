use std::panic::Location;
use std::sync::{Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

// Use these instead of `.expect()` in everything a detour can reach. A panic can't unwind out of an
// `extern "C"` / `extern "system"` function, so it would take the whole game down.
// Recovering also clears the poison, so other users of the lock work again and this only logs once.

pub trait MutexExt<T> {
    fn lock_or_recover(&self) -> MutexGuard<'_, T>;
}

impl<T> MutexExt<T> for Mutex<T> {
    #[track_caller]
    fn lock_or_recover(&self) -> MutexGuard<'_, T> {
        let loc = Location::caller();
        self.lock().unwrap_or_else(|err| {
            self.clear_poison();
            recover(err, loc)
        })
    }
}

pub trait RwLockExt<T> {
    fn read_or_recover(&self) -> RwLockReadGuard<'_, T>;
    fn write_or_recover(&self) -> RwLockWriteGuard<'_, T>;
}

impl<T> RwLockExt<T> for RwLock<T> {
    #[track_caller]
    fn read_or_recover(&self) -> RwLockReadGuard<'_, T> {
        let loc = Location::caller();
        self.read().unwrap_or_else(|err| {
            self.clear_poison();
            recover(err, loc)
        })
    }

    #[track_caller]
    fn write_or_recover(&self) -> RwLockWriteGuard<'_, T> {
        let loc = Location::caller();
        self.write().unwrap_or_else(|err| {
            self.clear_poison();
            recover(err, loc)
        })
    }
}

fn recover<G>(err: PoisonError<G>, loc: &Location) -> G {
    tracing::error!("Recovered a poisoned lock at {}:{}", loc.file(), loc.line());
    err.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poison(f: impl FnOnce() + std::panic::UnwindSafe) {
        assert!(std::panic::catch_unwind(f).is_err());
    }

    #[test]
    fn recovers_poisoned_locks() {
        let mutex = Mutex::new(1);
        poison(|| { let _guard = mutex.lock(); panic!("poison"); });
        assert!(mutex.is_poisoned());
        assert_eq!(*mutex.lock_or_recover(), 1);
        assert!(mutex.lock().is_ok());

        let rw_lock = RwLock::new(1);
        poison(|| { let _guard = rw_lock.write(); panic!("poison"); });
        assert!(rw_lock.is_poisoned());
        assert_eq!(*rw_lock.read_or_recover(), 1);
        *rw_lock.write_or_recover() = 2;
        assert_eq!(*rw_lock.read().unwrap(), 2);
    }
}
