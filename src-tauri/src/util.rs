//! Running fixed system tools safely: absolute paths only (no PATH lookup),
//! no shell, a hard timeout and a cap on how much output is read.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT: usize = 2 * 1024 * 1024;

pub fn run(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    if !program.starts_with('/') {
        return None;
    }
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env("LC_ALL", "C")
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // Read on a helper thread so a chatty child can't block us past the timeout.
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(MAX_OUTPUT as u64).read_to_end(&mut buf);
        buf
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let buf = reader.join().ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Home directory of the current user, from the password database rather
/// than $HOME (which any parent process could have changed).
pub fn home_dir() -> Option<std::path::PathBuf> {
    // SAFETY: getpwuid_r with a properly sized buffer; we copy the result out.
    unsafe {
        let mut pwd: libc::passwd = std::mem::zeroed();
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        let mut buf = vec![0 as libc::c_char; 4096];
        let rc = libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr(),
            buf.len(),
            &mut result,
        );
        if rc != 0 || result.is_null() || pwd.pw_dir.is_null() {
            return None;
        }
        let dir = std::ffi::CStr::from_ptr(pwd.pw_dir).to_str().ok()?;
        let path = std::path::PathBuf::from(dir);
        path.is_absolute().then_some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_and_times_out() {
        assert_eq!(
            run("/bin/echo", &["hi"], Duration::from_secs(2)).as_deref(),
            Some("hi\n")
        );
        assert!(run("/bin/sleep", &["5"], Duration::from_millis(200)).is_none());
    }

    #[test]
    fn home_is_absolute() {
        assert!(home_dir().is_some_and(|h| h.is_absolute()));
    }
}
