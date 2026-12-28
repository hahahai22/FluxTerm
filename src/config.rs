//! Discover explicit Host names only. OpenSSH resolves all options on connect.
use crate::ssh::Endpoint;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

fn words(line: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut escape = false;
    for c in line.chars() {
        if escape {
            word.push(c);
            escape = false;
            continue;
        }
        if c == '\\' {
            escape = true;
            continue;
        }
        if let Some(q) = quote {
            if q == c {
                quote = None
            } else {
                word.push(c)
            };
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            continue;
        }
        if c == '#' && word.is_empty() {
            break;
        }
        if c.is_whitespace() || (items.is_empty() && c == '=') {
            if !word.is_empty() {
                items.push(std::mem::take(&mut word));
            }
        } else {
            word.push(c)
        }
    }
    if !word.is_empty() {
        items.push(word)
    }
    items
}
#[derive(Default)]
pub struct Hosts {
    pub names: Vec<String>,
    pub warning: String,
    seen: HashSet<PathBuf>,
}
impl Hosts {
    pub fn load(home: &Path) -> Self {
        let mut h = Self::default();
        h.read(home, &home.join(".ssh/config"), 0);
        h.names.sort_unstable();
        h.names.dedup();
        h.seen.clear();
        h
    }
    fn read(&mut self, home: &Path, path: &Path, depth: usize) {
        if depth > 16 || self.seen.len() >= 512 {
            self.warning = "部分 Include 超出读取限制".into();
            return;
        }
        if !self
            .seen
            .insert(path.canonicalize().unwrap_or_else(|_| path.into()))
        {
            return;
        }
        if !path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 4 * 1024 * 1024)
        {
            self.warning = if depth == 0 {
                "未找到可读取的 ~/.ssh/config"
            } else {
                "部分 Include 文件无法读取"
            }
            .into();
            return;
        }
        let Ok(data) = fs::read(path) else {
            self.warning = "无法读取 SSH 配置，请检查权限".into();
            return;
        };
        for line in String::from_utf8_lossy(&data).lines() {
            let line = line.trim_start();
            let key = line.split([' ', '\t', '=']).next().unwrap_or("");
            if !(key.eq_ignore_ascii_case("host") || key.eq_ignore_ascii_case("include")) {
                continue;
            }
            for arg in words(line[key.len()..].trim_start().trim_start_matches('=')) {
                if key.eq_ignore_ascii_case("host") {
                    if !arg.contains(['*', '?', '!', '@'])
                        && Endpoint::parse(&arg).is_ok_and(|e| e.name == arg && e.port.is_none())
                    {
                        self.names.push(arg);
                    }
                } else {
                    let p = if let Some(tail) = arg.strip_prefix("~/") {
                        home.join(tail)
                    } else {
                        home.join(".ssh").join(arg)
                    };
                    if let Ok(paths) = glob::glob(&p.to_string_lossy()) {
                        for file in paths.flatten().take(513) {
                            self.read(home, &file, depth + 1);
                            if self.seen.len() >= 512 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_hosts_and_nested_includes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(".ssh");
        fs::create_dir_all(root.join("nodes")).unwrap();
        fs::write(root.join("config"),"Host * !bad gpu-?\nHost = gpu-08 gpu-09 # note\n HostName 10.0.0.1\n Include nodes/*.conf\nInclude ~/extra\n").unwrap();
        fs::write(
            root.join("nodes/x.conf"),
            "hOst=\"gpu-08\" dev\nInclude config\n",
        )
        .unwrap();
        fs::write(
            tmp.path().join("extra"),
            "Host jump\nIdentityFile ~/.ssh/key\n",
        )
        .unwrap();
        let hosts = Hosts::load(tmp.path());
        assert_eq!(hosts.names, ["dev", "gpu-08", "gpu-09", "jump"]);
        assert!(hosts.warning.is_empty());
    }
}
