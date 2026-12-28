use fluxterm::{Session, monitor};
use std::{thread, time::Duration};
#[test]
#[ignore = "run via tests/ssh.sh on Linux with loopback sshd"]
fn transport() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let home = std::path::PathBuf::from(std::env::var_os("FT_CONFIG_HOME").unwrap());
    let hosts = fluxterm::config::Hosts::load(&home);
    assert_eq!(hosts.names, ["lab"]);
    let alias = &hosts.names[0];
    let snap = rt.block_on(monitor::sample(alias)).unwrap();
    assert!(snap.capacity.contains("GiB"));
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let mut pane = Session::open(alias, tx).unwrap();
    let link = pane.link.clone().unwrap();
    for _ in 0..100 {
        if link.socket().exists() {
            break;
        }
        thread::sleep(Duration::from_millis(40))
    }
    assert!(
        link.socket().exists(),
        "{}",
        pane.lines()
            .iter()
            .flatten()
            .map(|c| c.0)
            .collect::<String>()
    );
    // Force the second channel to use the established authenticated connection.
    std::fs::rename(
        std::env::var("FT_TEST_KEY").unwrap(),
        std::env::var("FT_HIDDEN_KEY").unwrap(),
    )
    .unwrap();
    let remote = rt
        .block_on(monitor::sample_via(alias, Some(&link)))
        .unwrap();
    assert_eq!(remote.node, snap.node);
    pane.send("echo flux-$((9*7))\rexit\r");
    let mut screen = String::new();
    for _ in 0..300 {
        thread::sleep(Duration::from_millis(20));
        if rx.try_recv().is_ok() {
            pane.poll();
            screen = pane.lines().iter().flatten().map(|cell| cell.0).collect();
            if screen.contains("flux-63") {
                return;
            }
        }
    }
    panic!("missing remote output {screen}");
}
