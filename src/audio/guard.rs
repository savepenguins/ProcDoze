//! The tray owns the write end. EOF also occurs on a crash or forced termination.
use super::*;
use std::{
    collections::HashSet,
    io::{self, BufRead, Write},
    process::{Child, Command, Stdio},
};
#[derive(Default)]
pub(super) struct Guard(Option<Child>);
impl Guard {
    fn send(&mut self, add: bool, key: &Key) -> io::Result<()> {
        let child = if let Some(c) = self.0.as_mut() {
            c
        } else {
            if !add {
                return Ok(());
            }
            self.0.insert(
                Command::new(std::env::current_exe()?)
                    .arg("--audio-guard")
                    .stdin(Stdio::piped())
                    .spawn()?,
            )
        };
        let mut bytes = serde_json::to_vec(&(add, key))?;
        bytes.push(b'\n');
        child.stdin.as_mut().unwrap().write_all(&bytes)
    }
    pub(super) fn arm(&mut self, key: &Key) -> Result<()> {
        self.send(true, key)
            .map_err(|_| windows::core::Error::from_thread())
    }
    pub(super) fn forget(&mut self, key: &Key) {
        let _ = self.send(false, key);
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            drop(c.stdin.take());
            let _ = c.wait();
        }
    }
}
pub fn run() {
    let mut owned = HashSet::new();
    for line in io::stdin().lock().lines().map_while(|v| v.ok()) {
        let Ok((add, key)) = serde_json::from_str::<(bool, Key)>(&line) else {
            break;
        };
        if add {
            owned.insert(key);
        } else {
            owned.remove(&key);
        }
    }
    if owned.is_empty() {
        return;
    }
    unsafe {
        let _ = com(|| {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            enumerate(&endpoints(&devices, None)?, |k, _, v| {
                if owned.contains(&k) && v.GetMute().is_ok_and(|m| m.as_bool()) {
                    let _ = v.SetMute(false, &CONTEXT);
                }
            });
            Ok(())
        });
    }
}
