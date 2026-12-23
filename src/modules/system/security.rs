use std::collections::HashMap;
use std::path::Path;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    if Path::new("/sys/fs/selinux").exists() {
        Some(("SELinux".into(), HashMap::new()))
    } else if Path::new("/sys/kernel/security/apparmor").exists() {
        Some(("AppArmor".into(), HashMap::new()))
    } else {
        Some(("None".into(), HashMap::new()))
    }
}
