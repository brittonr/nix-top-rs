use crate::builders::Builder;
use crate::monitor::{BuildInfo, ProcessInfo};
use anyhow::{Context, Result};
use ssh2::Session;
use std::io::Read;
use std::net::TcpStream;
use std::path::Path;

pub fn monitor_remote_builder(builder: &Builder) -> Result<Vec<BuildInfo>> {
    let tcp = TcpStream::connect(format!("{}:22", builder.host))
        .context(format!("Failed to connect to {}", builder.host))?;

    let mut sess = Session::new()?;
    sess.set_tcp_stream(tcp);
    sess.handshake()?;

    // Authenticate
    let username = builder.user.as_deref().unwrap_or("root");

    if let Some(key_path) = &builder.ssh_key {
        sess.userauth_pubkey_file(username, None, Path::new(key_path), None)?;
    } else {
        // Try default SSH keys
        if let Some(home) = dirs::home_dir() {
            let id_ed25519 = home.join(".ssh/id_ed25519");
            let id_rsa = home.join(".ssh/id_rsa");

            if id_ed25519.exists() {
                sess.userauth_pubkey_file(username, None, &id_ed25519, None)?;
            } else if id_rsa.exists() {
                sess.userauth_pubkey_file(username, None, &id_rsa, None)?;
            } else {
                // Try agent
                sess.userauth_agent(username)?;
            }
        } else {
            sess.userauth_agent(username)?;
        }
    }

    if !sess.authenticated() {
        anyhow::bail!("Failed to authenticate to {}", builder.host);
    }

    // Get nixbld users
    let users = get_nixbld_users_remote(&sess)?;

    let mut builds = Vec::new();

    for user in users {
        // Check if user has active processes
        let pids = get_user_pids_remote(&sess, &user)?;

        if !pids.is_empty() {
            // Get process information
            let processes = get_process_info_remote(&sess, &pids)?;

            // Try to find output path
            let output_path = find_output_path_remote(&sess, &user)?;

            builds.push(BuildInfo {
                host: builder.host.clone(),
                user,
                output_path,
                process_count: processes.len(),
                processes,
            });
        }
    }

    Ok(builds)
}

fn exec_command(sess: &Session, cmd: &str) -> Result<String> {
    let mut channel = sess.channel_session()?;
    channel.exec(cmd)?;

    let mut output = String::new();
    channel.read_to_string(&mut output)?;

    channel.wait_close()?;

    Ok(output)
}

fn get_nixbld_users_remote(sess: &Session) -> Result<Vec<String>> {
    // Try getent first
    if let Ok(output) = exec_command(sess, "getent group nixbld") {
        let parts: Vec<&str> = output.trim().split(':').collect();
        if parts.len() >= 4 && !parts[3].is_empty() {
            return Ok(parts[3]
                .split(',')
                .filter(|u| !u.is_empty())
                .map(|u| u.to_string())
                .collect());
        }
    }

    // Fallback: try /etc/group
    if let Ok(output) = exec_command(sess, "grep '^nixbld:' /etc/group") {
        let parts: Vec<&str> = output.trim().split(':').collect();
        if parts.len() >= 4 {
            return Ok(parts[3]
                .split(',')
                .filter(|u| !u.is_empty())
                .map(|u| u.to_string())
                .collect());
        }
    }

    // Last resort: check for nixbld1-32
    let mut users = Vec::new();
    for i in 1..=32 {
        let user = format!("nixbld{}", i);
        if exec_command(sess, &format!("id {}", user)).is_ok() {
            users.push(user);
        }
    }

    Ok(users)
}

fn get_user_pids_remote(sess: &Session, username: &str) -> Result<Vec<u32>> {
    let output = exec_command(sess, &format!("pgrep -u {}", username))?;

    Ok(output
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .collect())
}

fn get_process_info_remote(sess: &Session, pids: &[u32]) -> Result<Vec<ProcessInfo>> {
    if pids.is_empty() {
        return Ok(Vec::new());
    }

    let pid_list = pids
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(",");

    let cmd = format!(
        "ps -p {} -o pid,ppid,etime,pcpu,comm --no-headers 2>/dev/null || true",
        pid_list
    );

    let output = exec_command(sess, &cmd)?;

    let mut processes = Vec::new();

    for line in output.lines() {
        let parts: Vec<&str> = line.trim().split_whitespace().collect();

        if parts.len() >= 5 {
            if let Ok(pid) = parts[0].parse::<u32>() {
                processes.push(ProcessInfo {
                    pid,
                    ppid: parts[1].parse().unwrap_or(0),
                    stime: parts[2].to_string(),
                    time: format!("{}%", parts[3]),
                    command: parts[4..].join(" "),
                });
            }
        }
    }

    Ok(processes)
}

fn find_output_path_remote(sess: &Session, username: &str) -> Result<String> {
    // Find newest build directory for this user
    let cmd = format!(
        r#"find /tmp -maxdepth 1 -type d \( -name 'nix-build-*' -o -name 'nixbld*' \) -user {} -printf '%T@ %p\n' 2>/dev/null | sort -rn | head -1 | cut -d' ' -f2"#,
        username
    );

    if let Ok(dir) = exec_command(sess, &cmd) {
        let dir = dir.trim();

        if !dir.is_empty() {
            // Try to read env-vars
            let env_vars_cmd = format!("cat {}/env-vars 2>/dev/null | grep '^declare -x out=' | head -1", dir);

            if let Ok(output) = exec_command(sess, &env_vars_cmd) {
                if let Some(out_value) = output
                    .trim()
                    .strip_prefix("declare -x out=")
                    .and_then(|s| s.strip_prefix('"'))
                    .and_then(|s| s.strip_suffix('"'))
                {
                    return Ok(out_value.to_string());
                }
            }

            // Fallback: return directory name
            if let Some(name) = Path::new(dir).file_name() {
                return Ok(format!("(building: {})", name.to_string_lossy()));
            }
        }
    }

    Ok("(unknown)".to_string())
}
