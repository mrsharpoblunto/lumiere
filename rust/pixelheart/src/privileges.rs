use std::ffi::CString;

/// Drops root privileges to the given Unix user after privileged hardware/socket init.
pub fn drop_privileges(username: &str) -> Result<(), String> {
    unsafe {
        if libc::geteuid() != 0 {
            return Ok(());
        }

        let c_user = CString::new(username).map_err(|e| format!("invalid username: {}", e))?;
        let pw = libc::getpwnam(c_user.as_ptr());
        if pw.is_null() {
            return Err(format!("user '{}' not found", username));
        }

        let uid = (*pw).pw_uid;
        let gid = (*pw).pw_gid;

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
    }
    Ok(())
}
