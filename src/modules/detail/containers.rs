use std::collections::HashMap;

pub fn collect() -> Option<(String, HashMap<String, String>)> {
    let mut container = String::new();
    // Marker-file stats shared with bootmgr via the utils snapshot.
    if let Some(marker) = crate::utils::container_marker() {
        container = marker.to_string();
    } else if let Some(cgroup) = crate::utils::read_to_string("/proc/1/cgroup") {
        if cgroup.contains("docker") {
            container = "Docker".to_string();
        } else if cgroup.contains("libpod") || cgroup.contains("podman") {
            container = "Podman".to_string();
        } else if cgroup.contains("lxc") {
            container = "LXC".to_string();
        } else if cgroup.contains("kubepods") {
            container = "Kubernetes".to_string();
        }
    } else if let Some(env) = crate::utils::env_bytes(c"container") {
        container = String::from_utf8_lossy(env).into_owned();
        if container.is_empty() {
            return None;
        }
    }
    if container.is_empty() {
        return None;
    }
    let mut vars = HashMap::with_capacity(2);
    vars.insert("name".into(), container.clone());
    vars.insert("container".into(), container.clone());
    Some((container, vars))
}
