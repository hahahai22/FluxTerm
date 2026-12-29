//! Typed SSH integration is opt-out. An OSC is only a hint to repeat
//! discovery, never the source of an address, command, or socket path.
pub(crate) const HOOK: &str = include_str!("hop.sh");

pub(crate) fn scope(host: &str, container: bool) -> anyhow::Result<Option<String>> {
    if !cfg!(unix) || container || std::env::var_os("FLUXTERM_NO_SHELL_INTEGRATION").is_some() {
        return Ok(None);
    }
    if host == "local" {
        let shell = std::env::var_os("SHELL").unwrap_or_default();
        if !matches!(std::path::Path::new(&shell).file_name().and_then(|s| s.to_str()), Some("bash" | "zsh")) {
            return Ok(None);
        }
    }
    let tmp = tempfile::Builder::new().prefix("").rand_bytes(20).tempdir_in("/tmp")?;
    let key = tmp.path().file_name().unwrap().to_string_lossy().into_owned();
    anyhow::ensure!(key.bytes().all(|b| b.is_ascii_alphanumeric()), "invalid shell scope");
    Ok(Some(key))
}

#[derive(Default)]
pub(crate) struct Marker(usize);
const SIGNAL: &[u8] = b"\x1b]777;fluxterm-route\x07";
impl Marker {
    pub(crate) fn update(&mut self, bytes: &[u8]) -> bool {
        if self.0 == 0 && !bytes.contains(&0x1b) {
            return false;
        }
        let mut found = false;
        for &b in bytes {
            if b == SIGNAL[self.0] {
                self.0 += 1;
                if self.0 == SIGNAL.len() {
                    self.0 = 0;
                    found = true;
                }
            } else {
                self.0 = usize::from(b == 0x1b);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_markers_are_incremental() {
        assert!(!HOOK.contains('\''));
        for i in 0..SIGNAL.len() {
            let mut m = Marker::default();
            assert!(!m.update(b"ssh gpu-01\r\nexit\r\n\x1b[0m"));
            assert!(!m.update(&SIGNAL[..i]));
            assert!(m.update(&SIGNAL[i..]));
        }
    }
}
