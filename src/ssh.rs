//! Validated SSH addresses, and a private, short-lived OpenSSH control socket.
use anyhow::{Result, bail, ensure};
use std::{path::PathBuf, sync::Arc};
#[derive(Debug, PartialEq)]
pub struct Endpoint {
    pub name: String,
    pub port: Option<u16>,
}
impl Endpoint {
    pub fn parse(input: &str) -> Result<Self> {
        let trimmed = input.trim();
        let spec = trimmed.strip_prefix("ssh ").unwrap_or(trimmed).trim();
        let words = spec.split_whitespace().collect::<Vec<_>>();
        let (addr, port) = match words.as_slice() {
            [a] => (*a, None),
            ["-p", p, a] | [a, "-p", p] => (*a, Some(*p)),
            _ => bail!("请输入 SSH 别名、user@host:端口 或 ssh -p 端口 user@host"),
        };
        let addr = addr.strip_prefix("ssh://").unwrap_or(addr);
        let (prefix, h) = match addr.rsplit_once('@') {
            Some((u, h)) => {
                ensure!(!u.is_empty() && !u.contains('@'), "用户名无效");
                (format!("{u}@"), h)
            }
            None => (String::new(), addr),
        };
        let (h, inline) = if let Some(ip) = h.strip_prefix('[') {
            let (ip, r) = ip
                .split_once(']')
                .ok_or_else(|| anyhow::anyhow!("IPv6 地址缺少 ]"))?;
            ensure!(ip.parse::<std::net::Ipv6Addr>().is_ok(), "IPv6 地址无效");
            (
                ip,
                if r.is_empty() {
                    None
                } else {
                    Some(
                        r.strip_prefix(':')
                            .ok_or_else(|| anyhow::anyhow!("端口格式无效"))?,
                    )
                },
            )
        } else if h.matches(':').count() == 1 {
            let (a, b) = h.split_once(':').unwrap();
            (a, Some(b))
        } else {
            if h.contains(':') {
                ensure!(h.parse::<std::net::Ipv6Addr>().is_ok(), "IPv6 地址无效")
            }
            (h, None)
        };
        ensure!(port.is_none() || inline.is_none(), "端口重复");
        let name = format!("{prefix}{h}");
        ensure!(
            !h.is_empty()
                && !h.starts_with('-')
                && !name.starts_with('-')
                && name.len() <= 255
                && name
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || b"._-@:".contains(&x)),
            "SSH 地址无效"
        );
        let port = port
            .or(inline)
            .map(|p| p.parse::<u16>())
            .transpose()
            .map_err(|_| anyhow::anyhow!("端口范围为 1–65535"))?;
        ensure!(port != Some(0), "端口范围为 1–65535");
        Ok(Self { name, port })
    }
    pub fn args(&self) -> Vec<String> {
        let mut a = Vec::new();
        if let Some(p) = self.port {
            a.extend(["-p".into(), p.to_string()])
        }
        a.push(self.name.clone());
        a
    }
}
#[derive(Clone, Debug)]
pub struct Link(Arc<tempfile::TempDir>);
impl Link {
    #[cfg(windows)]
    pub fn new() -> Result<Self> {
        bail!("SSH multiplexing unavailable")
    }
    #[cfg(unix)]
    pub fn new() -> Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::Builder::new().prefix("ft-").tempdir_in("/tmp")?;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
        Ok(Self(Arc::new(dir)))
    }
    pub fn socket(&self) -> PathBuf {
        self.0.path().join("ctl")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        for s in [
            "dev@gpu01:2200",
            "ssh -p 2200 dev@gpu01",
            "ssh dev@gpu01 -p 2200",
            "ssh://dev@gpu01:2200",
        ] {
            assert_eq!(
                Endpoint::parse(s).unwrap().args(),
                ["-p", "2200", "dev@gpu01"]
            )
        }
        assert_eq!(Endpoint::parse("user@[::1]:22").unwrap().name, "user@::1");
        for s in [
            "-oProxyCommand=id",
            "ssh -v lab",
            "lab:0",
            "-p 3 lab:5",
            "lab:99999",
            "user@",
            "a;b",
            "a\nb",
        ] {
            assert!(Endpoint::parse(s).is_err(), "{s}")
        }
    }
}
