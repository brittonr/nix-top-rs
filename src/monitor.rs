use anyhow::Result;
use crossbeam_channel::Sender;
use rayon::prelude::*;
use std::fs;
use std::path::Path;
use std::process::Command;
use sysinfo::System;

use crate::builders;
use crate::remote;

#[derive(Debug, Clone)]
pub struct BuildInfo {
    pub host: String,
    pub user: String,
    pub output_path: String,
    pub process_count: usize,
    pub processes: Vec<ProcessInfo>,
}

#[derive(Debug, Clone)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub stime: String,
    pub time: String,
    pub command: String,
}

pub fn get_builds() -> Result<Vec<BuildInfo>> {
    let mut builds = Vec::new();
    let nixbld_users = get_nixbld_users()?;

    let mut system = System::new_all();
    system.refresh_all();

    for user in nixbld_users {
        let user_processes = get_user_processes(&system, &user);

        if !user_processes.is_empty() {
            let output_path = find_output_path(&user).unwrap_or_else(|| "(unknown)".to_string());

            builds.push(BuildInfo {
                host: "localhost".to_string(),
                user: user.clone(),
                output_path,
                process_count: user_processes.len(),
                processes: user_processes,
            });
        }
    }

    Ok(builds)
}

/// Get builds from both local machine and remote builders
pub fn get_all_builds() -> Result<Vec<BuildInfo>> {
    get_all_builds_with_status(None)
}

/// Get builds with optional status sender for UI updates
pub fn get_all_builds_with_status(status_tx: Option<Sender<(String, String)>>) -> Result<Vec<BuildInfo>> {
    let mut all_builds = Vec::new();

    // Get local builds
    match get_builds() {
        Ok(mut builds) => all_builds.append(&mut builds),
        Err(e) => {
            if let Some(ref tx) = status_tx {
                let _ = tx.send(("localhost".to_string(), format!("error: {}", e)));
            }
        }
    }

    // Get configured remote builders
    match builders::get_builders() {
        Ok(remote_builders) => {
            let tx = status_tx.clone();

            // Monitor each remote builder in parallel
            let remote_builds: Vec<Vec<BuildInfo>> = remote_builders
                .par_iter()
                .filter(|b| !b.is_local())
                .filter_map(|builder| {
                    // Send connecting status
                    if let Some(ref sender) = tx {
                        let _ = sender.send((builder.host.clone(), "connecting...".to_string()));
                    }

                    match remote::monitor_remote_builder(builder) {
                        Ok(mut builds) => {
                            // Send success status
                            if let Some(ref sender) = tx {
                                let _ = sender.send((builder.host.clone(), format!("connected, {} builds", builds.len())));
                            }

                            // Update hostname for remote builds
                            for build in &mut builds {
                                build.host = builder.host.clone();
                            }
                            Some(builds)
                        }
                        Err(e) => {
                            // Send error status
                            if let Some(ref sender) = tx {
                                let _ = sender.send((builder.host.clone(), format!("failed: {}", e)));
                            }
                            None
                        }
                    }
                })
                .collect();

            // Flatten remote builds into main list
            for mut builds in remote_builds {
                all_builds.append(&mut builds);
            }
        }
        Err(_e) => {
            // Silently ignore if no builders configured
        }
    }

    Ok(all_builds)
}

fn get_nixbld_users() -> Result<Vec<String>> {
    // Read /etc/group to find nixbld group members
    let group_content = fs::read_to_string("/etc/group")?;

    for line in group_content.lines() {
        if line.starts_with("nixbld:") {
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() >= 4 {
                let users: Vec<String> = parts[3]
                    .split(',')
                    .filter(|u| !u.is_empty())
                    .map(|u| u.to_string())
                    .collect();
                return Ok(users);
            }
        }
    }

    Ok(Vec::new())
}

fn get_user_processes(system: &System, username: &str) -> Vec<ProcessInfo> {
    let mut processes = Vec::new();

    // Get all processes and filter by username
    // This is simpler than trying to convert UIDs
    let output = Command::new("pgrep")
        .arg("-u")
        .arg(username)
        .arg("-l")
        .output();

    if let Ok(output) = output {
        if output.status.success() {
            let pids_str = String::from_utf8_lossy(&output.stdout);
            for line in pids_str.lines() {
                if let Some(pid_str) = line.split_whitespace().next() {
                    if let Ok(pid_num) = pid_str.parse::<u32>() {
                        let pid = sysinfo::Pid::from(pid_num as usize);
                        if let Some(process) = system.process(pid) {
                            let parent_pid = process.parent()
                                .map(|p| p.as_u32())
                                .unwrap_or(0);

                            let stime = format_time(process.start_time());
                            let time = format_cpu_time(process.cpu_usage());

                            processes.push(ProcessInfo {
                                pid: pid.as_u32(),
                                ppid: parent_pid,
                                stime,
                                time,
                                command: process.name().to_string_lossy().to_string(),
                            });
                        }
                    }
                }
            }
        }
    }

    processes
}

fn find_output_path(username: &str) -> Option<String> {
    // Look for build directories in /tmp owned by this user
    let tmp_dir = Path::new("/tmp");

    if let Ok(entries) = fs::read_dir(tmp_dir) {
        let mut newest_dir = None;
        let mut newest_time = 0u64;

        for entry in entries.flatten() {
            if let Ok(metadata) = entry.metadata() {
                if metadata.is_dir() {
                    // Check if owned by user (simplified - using stat command)
                    let path = entry.path();
                    if is_owned_by_user(&path, username) {
                        if let Ok(modified) = metadata.modified() {
                            if let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH) {
                                let secs = duration.as_secs();
                                if secs > newest_time {
                                    newest_time = secs;
                                    newest_dir = Some(path);
                                }
                            }
                        }
                    }
                }
            }
        }

        // If we found a build directory, look for env-vars file
        if let Some(dir) = newest_dir {
            let env_vars_path = dir.join("env-vars");
            if env_vars_path.exists() {
                if let Ok(content) = fs::read_to_string(&env_vars_path) {
                    for line in content.lines() {
                        if line.starts_with("declare -x out=") {
                            let out_value = line
                                .strip_prefix("declare -x out=")
                                .and_then(|s| s.strip_prefix('"'))
                                .and_then(|s| s.strip_suffix('"'));

                            if let Some(out) = out_value {
                                return Some(out.to_string());
                            }
                        }
                    }
                }
                // If we couldn't parse env-vars, return the directory path
                return Some(dir.display().to_string());
            }
        }
    }

    None
}

fn is_owned_by_user(path: &Path, username: &str) -> bool {
    // Use stat command to check ownership
    let output = Command::new("stat")
        .arg("-c")
        .arg("%U")
        .arg(path)
        .output();

    if let Ok(output) = output {
        if output.status.success() {
            let owner = String::from_utf8_lossy(&output.stdout).trim().to_string();
            return owner == username;
        }
    }

    false
}

fn format_time(timestamp: u64) -> String {
    // Convert timestamp to time string
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();

    let elapsed = now.saturating_sub(timestamp);

    if elapsed < 60 {
        format!("{}s", elapsed)
    } else if elapsed < 3600 {
        format!("{}m", elapsed / 60)
    } else if elapsed < 86400 {
        format!("{}h", elapsed / 3600)
    } else {
        format!("{}d", elapsed / 86400)
    }
}

fn format_cpu_time(cpu_usage: f32) -> String {
    // Simple CPU time format
    format!("{:.1}%", cpu_usage)
}
