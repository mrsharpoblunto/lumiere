use std::ffi::{CStr, CString};

/// Drops root privileges to the given Unix user after privileged hardware/socket init.
pub fn drop_privileges(username: &str) -> Result<(), String> {
    unsafe {
        let c_user = CString::new(username).map_err(|e| format!("invalid username: {}", e))?;
        let pw = libc::getpwnam(c_user.as_ptr());
        if pw.is_null() {
            return Err(format!("user '{}' not found", username));
        }

        let uid = (*pw).pw_uid;
        let gid = (*pw).pw_gid;
        let home_dir = if !(*pw).pw_dir.is_null() {
            CStr::from_ptr((*pw).pw_dir).to_str().ok().map(String::from)
        } else {
            None
        };

        let cur_euid = libc::geteuid();
        if cur_euid != 0 {
            if cur_euid == uid {
                return Ok(());
            }
            return Err(format!(
                "cannot drop privileges to '{}' (uid {}): already running as non-root uid {}",
                username, uid, cur_euid
            ));
        }

        if libc::initgroups(c_user.as_ptr(), gid as _) != 0 {
            return Err(format!(
                "initgroups('{}') failed: {}",
                username,
                std::io::Error::last_os_error()
            ));
        }
        if libc::setgid(gid) != 0 {
            return Err(format!(
                "setgid({}) failed: {}",
                gid,
                std::io::Error::last_os_error()
            ));
        }
        if libc::setuid(uid) != 0 {
            return Err(format!(
                "setuid({}) failed: {}",
                uid,
                std::io::Error::last_os_error()
            ));
        }

        if let Some(home) = home_dir {
            std::env::set_var("HOME", home);
        }
        std::env::set_var("USER", username);
        std::env::set_var("LOGNAME", username);
    }
    Ok(())
}
