//! One game at a time: a lock on `<data>/game.lock`.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;

/// The right to run the game on a data folder, held until it is dropped. It is an
/// operating-system lock on the open file, not the file's existence, so a process that crashes
/// or is killed gives it up too. The file itself stays.
#[derive(Debug)]
pub struct GameLock {
    file: File,
}

impl GameLock {
    /// Takes the lock of the data folder `data` (made when missing). `None`: a game is running.
    pub fn take(data: &Path) -> io::Result<Option<GameLock>> {
        std::fs::create_dir_all(data)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(data.join("game.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(GameLock { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }
}

impl Drop for GameLock {
    fn drop(&mut self) {
        // Closing the file frees the lock too, but only once no copy of the handle is left, and a
        // child process being started has one for a moment.
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    const HOLD: &str = "RS3_TEST_HOLD_LOCK";

    /// Not a test by itself: the other process of the test below, which holds the lock until it
    /// is killed.
    #[test]
    fn lock_holder() {
        let Some(data) = std::env::var_os(HOLD) else {
            return;
        };
        let _lock = GameLock::take(Path::new(&data))
            .unwrap()
            .expect("a free lock");
        println!("\nholding");
        loop {
            std::thread::park();
        }
    }

    #[test]
    fn a_second_lock_is_refused_and_a_dead_holder_frees_it() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("not/made/yet");
        let mut holder = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "launcher::lock::tests::lock_holder",
                "--nocapture",
            ])
            .env(HOLD, &data)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(holder.stdout.take().unwrap());
        let held = out.lines().map_while(Result::ok).any(|l| l == "holding");
        let refused = GameLock::take(&data).map(|l| l.is_none());
        holder.kill().unwrap();
        holder.wait().unwrap();
        assert!(held, "the other process took the lock");
        assert!(refused.unwrap(), "refused while the other process holds it");

        let mine = GameLock::take(&data)
            .unwrap()
            .expect("the dead holder's lock is free");
        assert!(data.join("game.lock").is_file());
        assert!(
            GameLock::take(&data).unwrap().is_none(),
            "refused in the same process too"
        );
        drop(mine);
        assert!(
            GameLock::take(&data).unwrap().is_some(),
            "free again once dropped"
        );
    }
}
