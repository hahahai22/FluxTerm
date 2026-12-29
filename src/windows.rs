//! Local Windows sampling uses inbox PowerShell and CIM. SSH hosts still run probe.sh.
use super::monitor::{Container, Snapshot};
use anyhow::{Result, ensure};
use std::time::Duration;
use tokio::process::Command;

pub fn shell() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}
fn hidden() -> Command {
    let mut cmd = Command::new(shell());
    cmd.creation_flags(0x08000000).kill_on_drop(true).args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
    ]);
    cmd
}
pub async fn probe(brief: bool) -> Result<Snapshot> {
    let out = hidden().env("FT_BRIEF", if brief { "1" } else { "0" }).arg(include_str!("windows.ps1")).output().await?;
    ensure!(
        out.status.success(),
        "Windows 采集失败 {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let s = Snapshot::parse(&String::from_utf8_lossy(&out.stdout));
    ensure!(!s.node.is_empty(), "未读取到本机名称");
    Ok(s)
}
pub async fn control(c: &Container, verb: &str) -> Result<()> {
    // Inputs validated by Container::actions. Revalidate the exact ID, name and state.
    let mut cmd = hidden();
    cmd.env("FT_ENGINE", &c.engine)
        .env("FT_ID", &c.id)
        .env("FT_LABEL", &c.name)
        .env("FT_STATE", &c.status)
        .env("FT_VERB", verb);
    cmd.arg(r#"
        $ErrorActionPreference='Stop'
        $exe=(Get-Command "$env:FT_ENGINE.exe" -CommandType Application).Source
        $info=& $exe ps -a --no-trunc --filter "id=$env:FT_ID" --format '{{.ID}}|{{.Names}}|{{.State}}'
        if ($LASTEXITCODE -ne 0 -or $info -isnot [string] -or $info -cne "$env:FT_ID|$env:FT_LABEL|$env:FT_STATE"){throw 'Container changed'}
        & $exe $env:FT_VERB $env:FT_ID
        exit $LASTEXITCODE
    "#);
    let out = tokio::time::timeout(Duration::from_secs(60), cmd.output()).await??;
    ensure!(
        out.status.success(),
        "{} {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}
