use anyhow::Result;
use std::fs;

#[derive(Debug, Clone)]
pub struct Builder {
    pub host: String,
    pub user: Option<String>,
    pub ssh_key: Option<String>,
    pub system: Vec<String>,
    pub max_jobs: Option<usize>,
}

impl Builder {
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();

        // Skip comments and empty lines
        if line.is_empty() || line.starts_with('#') {
            return None;
        }

        // Format: [ssh://][user@]host [systems] [ssh-key] [max-jobs] [speed-factor] [features] [mandatory]
        let parts: Vec<&str> = line.split_whitespace().collect();

        if parts.is_empty() {
            return None;
        }

        let mut host_part = parts[0];
        let mut user = None;

        // Strip ssh:// or ssh-ng:// prefix
        if host_part.starts_with("ssh://") {
            host_part = host_part.strip_prefix("ssh://").unwrap();
        } else if host_part.starts_with("ssh-ng://") {
            host_part = host_part.strip_prefix("ssh-ng://").unwrap();
        }

        // Extract user if present
        if let Some((u, h)) = host_part.split_once('@') {
            user = Some(u.to_string());
            host_part = h;
        }

        let host = host_part.to_string();

        // Parse optional fields
        let system = if parts.len() > 1 {
            parts[1].split(',').map(|s| s.to_string()).collect()
        } else {
            vec![]
        };

        let ssh_key = if parts.len() > 2 && parts[2] != "-" {
            Some(parts[2].to_string())
        } else {
            None
        };

        let max_jobs = if parts.len() > 3 {
            parts[3].parse::<usize>().ok()
        } else {
            None
        };

        Some(Builder {
            host,
            user,
            ssh_key,
            system,
            max_jobs,
        })
    }

    pub fn is_local(&self) -> bool {
        self.host == "localhost" || self.host == "127.0.0.1"
    }
}

pub fn get_builders() -> Result<Vec<Builder>> {
    let mut builders = Vec::new();
    let config_contents = read_nix_configs()?;

    // Parse builders from config
    for line in config_contents.lines() {
        let line = line.trim();

        // Look for builders or builders-use-substitutes lines
        if let Some(value) = line.strip_prefix("builders") {
            let value = value.trim_start_matches('=').trim();

            // Handle @file syntax
            if value.starts_with('@') {
                let file_path = value.strip_prefix('@').unwrap();
                if let Ok(content) = fs::read_to_string(file_path) {
                    for builder_line in content.lines() {
                        if let Some(builder) = Builder::parse(builder_line) {
                            builders.push(builder);
                        }
                    }
                }
            } else {
                // Parse inline builder specifications (semicolon separated)
                for builder_spec in value.split(';') {
                    if let Some(builder) = Builder::parse(builder_spec) {
                        builders.push(builder);
                    }
                }
            }
        }
    }

    Ok(builders)
}

fn read_nix_configs() -> Result<String> {
    let mut config = String::new();

    // Read system config
    if let Ok(content) = fs::read_to_string("/etc/nix/nix.conf") {
        config.push_str(&content);
        config.push('\n');
    }

    // Read user config
    if let Some(home) = dirs::home_dir() {
        let user_config = home.join(".config/nix/nix.conf");
        if let Ok(content) = fs::read_to_string(user_config) {
            config.push_str(&content);
            config.push('\n');
        }
    }

    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_builder() {
        let builder = Builder::parse("ssh://user@builder.example.com x86_64-linux /etc/nix/keys/build-key 8 1").unwrap();
        assert_eq!(builder.host, "builder.example.com");
        assert_eq!(builder.user, Some("user".to_string()));
        assert_eq!(builder.system, vec!["x86_64-linux"]);
        assert_eq!(builder.max_jobs, Some(8));
    }

    #[test]
    fn test_parse_simple_builder() {
        let builder = Builder::parse("builder.example.com").unwrap();
        assert_eq!(builder.host, "builder.example.com");
        assert_eq!(builder.user, None);
    }
}
